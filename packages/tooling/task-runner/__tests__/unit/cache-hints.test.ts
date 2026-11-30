import { describe, expect, it } from "vitest";

import { applyAccessHints, collectHints, emptyHints, mergeEnvPatterns, summarizeHints } from "../../src/cache-hints";
import type { FileAccess } from "../../src/file-access-tracker";
import { FingerprintManager } from "../../src/fingerprint";

const CWD = "/workspace/pkg";

describe(collectHints, () => {
    it("returns an empty aggregate for empty input", () => {
        expect.assertions(1);

        expect(collectHints("", CWD)).toStrictEqual(emptyHints());
    });

    it("parses each op into the matching bucket and resolves paths against cwd", () => {
        expect.assertions(1);

        const ndjson = [
            JSON.stringify({ op: "ignoreInput", path: "node_modules/.cache/eslint" }),
            JSON.stringify({ op: "ignoreOutput", path: "/abs/scratch" }),
            JSON.stringify({ name: "API_URL", op: "trackEnv" }),
            JSON.stringify({ op: "trackEnvPattern", pattern: "VITE_*" }),
            JSON.stringify({ op: "disableCache" }),
        ].join("\n");

        expect(collectHints(ndjson, CWD)).toStrictEqual({
            cacheDisabled: true,
            ignoredInputs: ["/workspace/pkg/node_modules/.cache/eslint"],
            ignoredOutputs: ["/abs/scratch"],
            trackedEnv: ["API_URL"],
            trackedEnvPatterns: ["VITE_*"],
        });
    });

    it("tolerates blank lines, malformed JSON, and unknown ops", () => {
        expect.assertions(1);

        const ndjson = ["", "   ", "not json", JSON.stringify({ op: "futureOp", x: 1 }), JSON.stringify({ op: "disableCache" })].join("\n");

        expect(collectHints(ndjson, CWD)).toStrictEqual({ ...emptyHints(), cacheDisabled: true });
    });

    it("ignores path/name/pattern entries with missing or non-string fields", () => {
        expect.assertions(1);

        const ndjson = [
            JSON.stringify({ op: "ignoreInput" }),
            JSON.stringify({ op: "ignoreInput", path: "" }),
            JSON.stringify({ name: 42, op: "trackEnv" }),
        ].join("\n");

        expect(collectHints(ndjson, CWD)).toStrictEqual(emptyHints());
    });
});

describe(applyAccessHints, () => {
    const accesses: FileAccess[] = [
        { path: "/workspace/pkg/src/index.ts", type: "read" },
        { path: "/workspace/pkg/node_modules/.cache/eslint/result", type: "read" },
        { path: "/workspace/pkg/dist/out.js", type: "write" },
        { path: "/workspace/pkg/tmp/scratch.tmp", type: "write" },
    ];

    it("returns the same array when there is nothing to ignore", () => {
        expect.assertions(1);

        expect(applyAccessHints(accesses, emptyHints())).toBe(accesses);
    });

    it("drops reads under ignoredInputs and writes under ignoredOutputs", () => {
        expect.assertions(1);

        const hints = collectHints(
            [JSON.stringify({ op: "ignoreInput", path: "node_modules/.cache/eslint" }), JSON.stringify({ op: "ignoreOutput", path: "tmp" })].join("\n"),
            CWD,
        );

        expect(applyAccessHints(accesses, hints)).toStrictEqual([
            { path: "/workspace/pkg/src/index.ts", type: "read" },
            { path: "/workspace/pkg/dist/out.js", type: "write" },
        ]);
    });

    it("ignoreInput does not drop a write to the same root (and vice versa)", () => {
        expect.assertions(1);

        // A path appearing as both a read input and a write output: only
        // the matching access-type is dropped by each hint.
        const mixed: FileAccess[] = [
            { path: "/workspace/pkg/cache/x", type: "read" },
            { path: "/workspace/pkg/cache/x", type: "write" },
        ];

        const hints = collectHints(JSON.stringify({ op: "ignoreInput", path: "cache" }), CWD);

        expect(applyAccessHints(mixed, hints)).toStrictEqual([{ path: "/workspace/pkg/cache/x", type: "write" }]);
    });
});

describe(mergeEnvPatterns, () => {
    it("returns the base array unchanged when nothing was tracked", () => {
        expect.assertions(1);

        const base = ["RUNNER_*"];

        expect(mergeEnvPatterns(base, emptyHints(), {})).toBe(base);
    });

    it("appends tracked names and patterns onto the base", () => {
        expect.assertions(1);

        const hints = { ...emptyHints(), trackedEnv: ["API_URL"], trackedEnvPatterns: ["VITE_*"] };

        expect(mergeEnvPatterns(["RUNNER_*"], hints, { VITE_A: "1", VITE_B: "2" })).toStrictEqual(["RUNNER_*", "API_URL", "VITE_A", "VITE_B"]);
    });

    it("ignores a match-all pattern instead of pulling the whole environment into the key", () => {
        expect.assertions(1);

        const hints = { ...emptyHints(), trackedEnvPatterns: ["*", "**", "VITE_*"] };

        expect(mergeEnvPatterns(["RUNNER_*"], hints, { HOME: "/h", VITE_A: "1" })).toStrictEqual(["RUNNER_*", "VITE_A"]);
    });

    it("keeps shell bookkeeping variables out of pattern matches", () => {
        expect.assertions(1);

        const hints = { ...emptyHints(), trackedEnvPatterns: ["*D", "*PWD", "SHL*", "_*", "VITE_*"] };
        const env = { _: "/usr/bin/node", OLDPWD: "/a", PWD: "/b", SHLVL: "2", VITE_A: "1", WORLD: "x" };

        expect(mergeEnvPatterns([], hints, env)).toStrictEqual(["WORLD", "VITE_A"]);
    });

    it("still tracks a bookkeeping variable the task asked for by name", () => {
        expect.assertions(1);

        const hints = { ...emptyHints(), trackedEnv: ["PWD"], trackedEnvPatterns: ["P*"] };

        expect(mergeEnvPatterns([], hints, { PATH: "/bin", PWD: "/b" })).toStrictEqual(["PWD", "PATH"]);
    });

    it("tracks a bookkeeping variable named exactly through getEnvs, but not through a wildcard", () => {
        expect.assertions(2);

        const env = { OLDPWD: "/a", PWD: "/b" };

        expect(mergeEnvPatterns([], { ...emptyHints(), trackedEnvPatterns: ["PWD"] }, env)).toStrictEqual(["PWD"]);
        expect(mergeEnvPatterns([], { ...emptyHints(), trackedEnvPatterns: ["*PWD"] }, env)).toStrictEqual([]);
    });

    it("lets the user's untracked list exclude both tracked patterns and explicit names", async () => {
        expect.assertions(3);

        const env = { API_URL: "u", VITE_A: "1", VITE_SECRET: "s" };
        const hints = { ...emptyHints(), trackedEnv: ["API_URL"], trackedEnvPatterns: ["VITE_*"] };
        const patterns = mergeEnvPatterns([], hints, env);
        const fingerprint = await new FingerprintManager("/workspace").createFingerprint([], "app:build", {}, env, patterns, ["VITE_SECRET", "API_URL"]);

        expect(fingerprint.envHashes.VITE_A).toBeDefined();
        expect(fingerprint.envHashes.VITE_SECRET).toBeUndefined();
        expect(fingerprint.envHashes.API_URL).toBeUndefined();
    });

    it("tracks an explicit name that is unset so its absence hashes", () => {
        expect.assertions(1);

        expect(mergeEnvPatterns([], { ...emptyHints(), trackedEnv: ["API_URL"] }, {})).toStrictEqual(["API_URL"]);
    });
});

describe(summarizeHints, () => {
    it("returns undefined when only disableCache (or nothing) was emitted", () => {
        expect.assertions(2);

        expect(summarizeHints(emptyHints())).toBeUndefined();
        // disableCache alone is behavioural, not provenance — it surfaces via
        // TaskResult.cacheDisabledByTask, so summarizeHints stays undefined.
        expect(summarizeHints({ ...emptyHints(), cacheDisabled: true })).toBeUndefined();
    });

    it("projects the four hint buckets, dropping the cacheDisabled flag", () => {
        expect.assertions(1);

        const hints = {
            cacheDisabled: true,
            ignoredInputs: ["/w/.cache"],
            ignoredOutputs: ["/w/tmp"],
            trackedEnv: ["API_URL"],
            trackedEnvPatterns: ["VITE_*"],
        };

        expect(summarizeHints(hints)).toStrictEqual({
            ignoredInputs: ["/w/.cache"],
            ignoredOutputs: ["/w/tmp"],
            trackedEnv: ["API_URL"],
            trackedEnvPatterns: ["VITE_*"],
        });
    });
});
