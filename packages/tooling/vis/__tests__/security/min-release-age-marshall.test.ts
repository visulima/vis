import { mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { VisConfig } from "../../src/config/types";
import { resolveFirstSeen } from "../../src/security/first-seen-default";
import { presentMarshallFindings } from "../../src/security/marshalls/decision-prompt";
import { runMinReleaseAgeMarshall } from "../../src/security/marshalls/min-release-age";
import type { MarshallPipelineConfig } from "../../src/security/marshalls/pipeline";
import { runMarshallPipeline } from "../../src/security/marshalls/pipeline";

let homeOverride: string;

vi.mock(import("node:os"), async (importOriginal) => {
    const actual = await importOriginal();

    return { ...actual, homedir: () => homeOverride };
});

const { clearPackumentCache } = await import("../../src/security/marshalls/packument");

/** Only the release-age marshall runs: every other marshall of the pipeline is turned off. */
const ONLY_RELEASE_AGE: MarshallPipelineConfig = {
    archivedRepo: { enabled: false },
    author: { enabled: false },
    deprecation: { enabled: false },
    downloads: { enabled: false },
    expiredDomains: { enabled: false },
    metadata: { enabled: false },
    newBin: { enabled: false },
    packageAge: { enabled: false },
    provenance: { enabled: false },
    s1ngularity: { enabled: false },
};

const minutesAgo = (minutes: number): string => new Date(Date.now() - minutes * 60_000).toISOString();

const stubRegistry = (name: string, time: Record<string, string>): ReturnType<typeof vi.fn> => {
    const handler = vi.fn(async () => {
        return {
            json: async () => {
                return { name, time, versions: Object.fromEntries(Object.keys(time).map((version) => [version, { version }])) };
            },
            ok: true,
            status: 200,
        };
    });

    vi.stubGlobal("fetch", handler);

    return handler;
};

const NON_INTERACTIVE = { isCi: true, isTty: false, output: { isTTY: false, write: () => {} } } as const;

describe("minimum release age at `vis add`", () => {
    let workspaceRoot: string;

    beforeEach(() => {
        homeOverride = mkdtempSync(join(tmpdir(), "vis-minage-home-"));
        workspaceRoot = mkdtempSync(join(tmpdir(), "vis-minage-ws-"));
    });

    afterEach(() => {
        clearPackumentCache();
        vi.unstubAllGlobals();
        vi.unstubAllEnvs();
        rmSync(homeOverride, { force: true, recursive: true });
        rmSync(workspaceRoot, { force: true, recursive: true });
    });

    const run = async (config: VisConfig | undefined, version = "1.0.0") =>
        runMarshallPipeline([{ name: "demo", version }], { config: ONLY_RELEASE_AGE, minReleaseAge: resolveFirstSeen(config), workspaceRoot });

    it("refuses a version younger than 24 h when the config sets nothing, and names the setting, the value, the default and the opt-out", async () => {
        expect.assertions(8);

        stubRegistry("demo", { "1.0.0": minutesAgo(30) });

        const findings = await run({});
        const [finding] = findings.all();

        expect(findings.size()).toBe(1);
        expect(finding?.marshall).toBe("minReleaseAge");
        expect(finding?.severity).toBe("error");
        expect(finding?.message).toContain("1.0.0 was published 30 min ago, below the 1440 min minimum release age");
        expect(finding?.message).toContain("security.policies.firstSeen.minutes = 1440, the default");
        expect(finding?.suggestedAction).toContain("security.policies.firstSeen.minutes");
        expect(finding?.suggestedAction).toContain("0 turns the check off");
        expect(finding?.suggestedAction).toContain("MARSHALL_DISABLE_MIN_RELEASE_AGE=1");
    });

    it("stops the add: an error finding aborts without a terminal", async () => {
        expect.assertions(1);

        stubRegistry("demo", { "1.0.0": minutesAgo(30) });

        const findings = await run(undefined);

        await expect(presentMarshallFindings(findings, NON_INTERACTIVE)).resolves.toBe(false);
    });

    it("allows the same version when the cooldown is set to 0", async () => {
        expect.assertions(2);

        stubRegistry("demo", { "1.0.0": minutesAgo(30) });

        const findings = await run({ security: { policies: { firstSeen: { minutes: 0 } } } });

        expect(findings.isEmpty()).toBe(true);
        await expect(presentMarshallFindings(findings, NON_INTERACTIVE)).resolves.toBe(true);
    });

    it("allows the same version for one run with MARSHALL_DISABLE_MIN_RELEASE_AGE", async () => {
        expect.assertions(1);

        vi.stubEnv("MARSHALL_DISABLE_MIN_RELEASE_AGE", "1");
        stubRegistry("demo", { "1.0.0": minutesAgo(30) });

        const findings = await run({});

        expect(findings.isEmpty()).toBe(true);
    });

    it("allows a version older than 24 h", async () => {
        expect.assertions(1);

        stubRegistry("demo", { "1.0.0": minutesAgo(25 * 60) });

        const findings = await run({});

        expect(findings.isEmpty()).toBe(true);
    });

    it("takes a cooldown the user wrote as written and does not call it the default", async () => {
        expect.assertions(3);

        stubRegistry("demo", { "1.0.0": minutesAgo(30 * 60) });

        const findings = await run({ security: { policies: { firstSeen: { minutes: 2880 } } } });
        const [finding] = findings.all();

        expect(finding?.message).toContain("below the 2880 min minimum release age (security.policies.firstSeen.minutes = 2880).");
        expect(finding?.message).not.toContain("default");
        expect(finding?.suggestedAction).not.toContain("0 turns the check off");
    });

    it("skips a package matched by firstSeen.exclude", async () => {
        expect.assertions(2);

        stubRegistry("demo", { "1.0.0": minutesAgo(30) });

        const excluded = await run({ security: { policies: { firstSeen: { exclude: ["demo"] } } } });
        const other = await run({ security: { policies: { firstSeen: { exclude: ["other"] } } } });

        expect(excluded.isEmpty()).toBe(true);
        expect(other.size()).toBe(1);
    });

    it("runs nowhere when the caller passes no cooldown (`vis update` gates the age itself)", async () => {
        expect.assertions(2);

        const handler = stubRegistry("demo", { "1.0.0": minutesAgo(30) });
        const findings = await runMarshallPipeline([{ name: "demo", version: "1.0.0" }], { config: ONLY_RELEASE_AGE, workspaceRoot });

        expect(findings.isEmpty()).toBe(true);
        expect(handler).not.toHaveBeenCalled();
    });

    it("ignores a version the registry has no publish time for", async () => {
        expect.assertions(1);

        stubRegistry("demo", { "2.0.0": minutesAgo(30) });

        const findings = await run({}, "1.0.0");

        expect(findings.isEmpty()).toBe(true);
    });
});

describe(runMinReleaseAgeMarshall, () => {
    beforeEach(() => {
        homeOverride = mkdtempSync(join(tmpdir(), "vis-minage-unit-home-"));
    });

    afterEach(() => {
        clearPackumentCache();
        vi.unstubAllGlobals();
        rmSync(homeOverride, { force: true, recursive: true });
    });

    it("measures the age against an injected clock and floors it to whole minutes", async () => {
        expect.assertions(2);

        const now = Date.parse("2026-01-01T12:00:00.000Z");

        stubRegistry("demo", { "1.0.0": "2026-01-01T11:30:30.000Z" });

        const [finding] = await runMinReleaseAgeMarshall([{ name: "demo", version: "1.0.0" }], { minutes: 60, now: () => now });

        expect(finding?.ageMinutes).toBe(29);
        // Exactly at the limit is old enough.
        await expect(runMinReleaseAgeMarshall([{ name: "demo", version: "1.0.0" }], { minutes: 29.5, now: () => now })).resolves.toStrictEqual([]);
    });

    it("does nothing for a cooldown of 0 or less, without asking the registry", async () => {
        expect.assertions(3);

        const handler = stubRegistry("demo", { "1.0.0": new Date().toISOString() });

        await expect(runMinReleaseAgeMarshall([{ name: "demo", version: "1.0.0" }], { minutes: 0 })).resolves.toStrictEqual([]);
        await expect(runMinReleaseAgeMarshall([{ name: "demo", version: "1.0.0" }], { minutes: -5 })).resolves.toStrictEqual([]);
        expect(handler).not.toHaveBeenCalled();
    });
});
