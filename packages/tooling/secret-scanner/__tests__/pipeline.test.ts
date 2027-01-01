import { mkdtemp, rm, writeFile } from "node:fs/promises";
import type { IncomingMessage, Server, ServerResponse } from "node:http";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { tmpdir } from "node:os";
import { resolve } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { maskSecret } from "../src/mask";
import { createSuppressionContext, postProcessDetailed, resetPipelineWarningsForTests } from "../src/pipeline";
import type { PreparedScan, RuleMeta } from "../src/prepare-scan";
import type { Finding, ScanOptions } from "../src/types";

const sampleFinding = (overrides: Partial<Finding> = {}): Finding => {
    return {
        alternateMatches: [],
        confidence: "low",
        description: "",
        endColumn: 1,
        endLine: 1,
        entropy: 0,
        file: "src/app.ts",
        match: "secret-value",
        ruleId: "sample-rule",
        secret: "secret-value",
        startColumn: 1,
        startLine: 10,
        tags: [],
        ...overrides,
    };
};

const preparedScan = (ruleMeta: Map<string, RuleMeta> = new Map(), include?: string[], exclude?: string[]): PreparedScan => {
    return {
        companionOnly: new Set(),
        config: {},
        excludeIds: exclude,
        includeIds: include,
        nativeOptions: {},
        overrideCompanions: new Set(),
        ruleMeta,
    };
};

/** Run the pipeline over active findings only and return what it reports. */
const postProcess = async (findings: Finding[], prepared: PreparedScan, options: ScanOptions | undefined): Promise<Finding[]> => {
    const context = await createSuppressionContext(options, [process.cwd()]);
    const result = await postProcessDetailed({ findings, suppressed: [] }, prepared, options, context);

    return result.findings;
};

let tmp: string;

beforeEach(async () => {
    tmp = await mkdtemp(resolve(tmpdir(), "secret-scanner-pipeline-test-"));
});

afterEach(async () => {
    await rm(tmp, { force: true, recursive: true });
});

describe("postProcess — rule filter", () => {
    it("keeps only findings whose ruleId is in `includeIds`", async () => {
        expect.assertions(1);

        const findings = [sampleFinding({ ruleId: "aws-access-token" }), sampleFinding({ ruleId: "github-pat" }), sampleFinding({ ruleId: "sample-rule" })];
        const prepared = preparedScan(new Map(), ["aws-access-token", "sample-rule"]);
        const out = await postProcess(findings, prepared, undefined);

        expect(out.map((f) => f.ruleId)).toStrictEqual(["aws-access-token", "sample-rule"]);
    });

    it("drops findings whose ruleId is in `excludeIds`", async () => {
        expect.assertions(1);

        const findings = [sampleFinding({ ruleId: "noisy-rule" }), sampleFinding({ ruleId: "aws-access-token" })];
        const prepared = preparedScan(new Map(), undefined, ["noisy-rule"]);
        const out = await postProcess(findings, prepared, undefined);

        expect(out.map((f) => f.ruleId)).toStrictEqual(["aws-access-token"]);
    });

    it("passes every finding through when neither include nor exclude is set", async () => {
        expect.assertions(1);

        const findings = [sampleFinding({ ruleId: "a" }), sampleFinding({ ruleId: "b" })];

        await expect(postProcess(findings, preparedScan(), { redact: false })).resolves.toStrictEqual(findings);
    });
});

describe("postProcess — checksum filter", () => {
    // A real Kingfisher-style checksum spec: match is `zpka_<body>_<checksum>`,
    // expected checksum = crc32_hex(body). The ZUPLO example from the YAML.
    const ZUPLO_RULE_META: RuleMeta = {
        checksum: {
            actual: { requires_capture: "checksum", template: "{{ CHECKSUM | downcase }}" },
            expected: "{{ BODY | crc32_hex }}",
        },
        pattern: "(?xi)\n\\b\n(\n  zpka_(?P<body>[a-z0-9]{32})_(?P<checksum>[0-9a-f]{8})\n)\n",
    };

    it("keeps findings whose embedded checksum matches", async () => {
        expect.assertions(1);

        const findings = [
            sampleFinding({
                match: "zpka_3e6c4f7d39954ca29353b7ab88589b64_de26cd55",
                ruleId: "kingfisher.zuplo.1",
            }),
        ];
        const prepared = preparedScan(new Map([["kingfisher.zuplo.1", ZUPLO_RULE_META]]));
        const out = await postProcess(findings, prepared, undefined);

        expect(out).toHaveLength(1);
    });

    it("drops findings whose embedded checksum is wrong", async () => {
        expect.assertions(1);

        const findings = [
            sampleFinding({
                match: "zpka_3e6c4f7d39954ca29353b7ab88589b64_deadbeef",
                ruleId: "kingfisher.zuplo.1",
            }),
        ];
        const prepared = preparedScan(new Map([["kingfisher.zuplo.1", ZUPLO_RULE_META]]));
        const out = await postProcess(findings, prepared, undefined);

        expect(out).toHaveLength(0);
    });

    it("keeps findings when the checksum verdict is undefined (can't evaluate)", async () => {
        expect.assertions(1);

        // Pattern has no `body` / `checksum` named captures → template render
        // fails → verdict is undefined → conservative keep.
        const meta: RuleMeta = {
            ...ZUPLO_RULE_META,
            pattern: String.raw`(?xi)\b(zpka_[a-z0-9]{40})\b`,
        };
        const findings = [sampleFinding({ match: `zpka_${"a".repeat(40)}`, ruleId: "kingfisher.zuplo.1" })];
        const prepared = preparedScan(new Map([["kingfisher.zuplo.1", meta]]));
        const out = await postProcess(findings, prepared, undefined);

        expect(out).toHaveLength(1);
    });
});

describe("postProcess — validation", () => {
    const options = (config: NonNullable<ScanOptions["config"]>): ScanOptions => {
        return { config };
    };

    it("marks findings with no rule meta as validation:skipped when validate=true", async () => {
        expect.assertions(1);

        const findings = [sampleFinding({ ruleId: "no-meta" })];
        const out = await postProcess(findings, preparedScan(), options({ validate: true }));

        expect(out[0]?.validation).toBe("skipped");
    });

    it("skips validation and leaves `validation` untouched when validate=false", async () => {
        expect.assertions(1);

        const findings = [sampleFinding({ ruleId: "any" })];
        const out = await postProcess(findings, preparedScan(), undefined);

        // validate=false path — the finding passes through without a validation field.
        expect(out[0]?.validation).toBeUndefined();
    });

    it("marks dependent-rule findings as skipped when the dependency is absent in the same file", async () => {
        expect.assertions(1);

        const meta = new Map<string, RuleMeta>([
            [
                "kingfisher.aws.2",
                {
                    dependsOnRule: [{ rule_id: "kingfisher.aws.1", variable: "AKID" }],
                    validation: { content: { request: { url: "http://127.0.0.1:9/never" } }, type: "Http" },
                },
            ],
        ]);
        const findings = [sampleFinding({ ruleId: "kingfisher.aws.2" })];
        const out = await postProcess(findings, preparedScan(meta), options({ validate: true }));

        expect(out[0]?.validation).toBe("skipped");
    });
});

describe("postProcess — onlyVerified", () => {
    const options = (config: NonNullable<ScanOptions["config"]>): ScanOptions => {
        return { config };
    };

    it("filters to findings where validation === 'verified'", async () => {
        expect.assertions(1);

        // Simulate that validation already ran: we seed findings with pre-set
        // `validation` fields and turn off `validate` (so the pipeline doesn't
        // rewrite them). onlyVerified still applies.
        const findings = [
            sampleFinding({ ruleId: "a", validation: "verified" }),
            sampleFinding({ ruleId: "b", validation: "rejected" }),
            sampleFinding({ ruleId: "c", validation: "skipped" }),
        ];
        const out = await postProcess(findings, preparedScan(), options({ onlyVerified: true }));

        expect(out.map((f) => f.ruleId)).toStrictEqual(["a"]);
    });

    it("warns once and drops everything when `validate:false` and no findings have a pre-populated `validation`", async () => {
        expect.assertions(3);

        resetPipelineWarningsForTests();

        const consoleError = vi.spyOn(console, "error").mockImplementation(() => undefined);
        // Simulate the footgun: user enabled onlyVerified but left validate off,
        // and the pipeline input hasn't been through any validator — so every
        // `finding.validation` is undefined.
        const findings = [sampleFinding({ ruleId: "a" }), sampleFinding({ ruleId: "b" })];

        const out1 = await postProcess(findings, preparedScan(), { config: { onlyVerified: true } });

        expect(out1).toHaveLength(0);
        expect(consoleError).toHaveBeenCalledTimes(1);

        // Subsequent calls in the same process must not duplicate the warning.
        await postProcess(findings, preparedScan(), { config: { onlyVerified: true } });

        expect(consoleError).toHaveBeenCalledTimes(1);

        consoleError.mockRestore();
    });

    it("does not filter when onlyVerified is false/undefined", async () => {
        expect.assertions(1);

        const findings = [sampleFinding({ ruleId: "a", validation: "rejected" }), sampleFinding({ ruleId: "b", validation: "verified" })];
        const out = await postProcess(findings, preparedScan(), undefined);

        expect(out).toHaveLength(2);
    });
});

describe("postProcess — heuristic filters", () => {
    it("drops findings in lock files by default", async () => {
        expect.assertions(1);

        const findings = [
            sampleFinding({ file: "packages/foo/yarn.lock", ruleId: "generic-api-key" }),
            sampleFinding({ file: "src/app.ts", ruleId: "generic-api-key" }),
        ];
        const out = await postProcess(findings, preparedScan(), undefined);

        expect(out.map((f) => f.file)).toStrictEqual(["src/app.ts"]);
    });

    it("drops findings whose secret looks like a UUID by default", async () => {
        expect.assertions(1);

        const findings = [
            sampleFinding({ ruleId: "a", secret: "123e4567-e89b-12d3-a456-426614174000" }),
            sampleFinding({ ruleId: "b", secret: "AKIAIOSFODNN7EXAMPLE" }),
        ];
        const out = await postProcess(findings, preparedScan(), undefined);

        expect(out.map((f) => f.ruleId)).toStrictEqual(["b"]);
    });

    it("drops sequential-string and non-alphanumeric secrets by default", async () => {
        expect.assertions(1);

        const findings = [
            sampleFinding({ ruleId: "seq", secret: "abcdefgh" }),
            sampleFinding({ ruleId: "mask", secret: "******" }),
            sampleFinding({ ruleId: "real", secret: "ghp_abcdef1234567890" }),
        ];
        const out = await postProcess(findings, preparedScan(), undefined);

        expect(out.map((f) => f.ruleId)).toStrictEqual(["real"]);
    });

    it("honours `heuristics.<name>: false` to disable individual heuristics", async () => {
        expect.assertions(1);

        const findings = [
            sampleFinding({ ruleId: "uuid", secret: "123e4567-e89b-12d3-a456-426614174000" }),
            sampleFinding({ ruleId: "real", secret: "ghp_abcdef1234567890" }),
        ];
        const out = await postProcess(findings, preparedScan(), {
            config: { heuristics: { potentialUuid: false } },
        });

        expect(out.map((f) => f.ruleId)).toStrictEqual(["uuid", "real"]);
    });

    it("retains lock-file findings when `heuristics.lockFile: false`", async () => {
        expect.assertions(1);

        const findings = [sampleFinding({ file: "packages/foo/yarn.lock", ruleId: "a" }), sampleFinding({ file: "pnpm-lock.yaml", ruleId: "b" })];
        const out = await postProcess(findings, preparedScan(), {
            config: { heuristics: { lockFile: false } },
        });

        expect(out.map((f) => f.ruleId)).toStrictEqual(["a", "b"]);
    });

    it("skips the heuristic stage entirely when every heuristic is disabled", async () => {
        expect.assertions(1);

        // With all four heuristics off, the early `return findings` fires and even
        // a UUID / lock-file / sequential / masked secret passes through untouched.
        const findings = [
            sampleFinding({ file: "yarn.lock", ruleId: "lock" }),
            sampleFinding({ ruleId: "uuid", secret: "123e4567-e89b-12d3-a456-426614174000" }),
            sampleFinding({ ruleId: "seq", secret: "abcdefgh" }),
            sampleFinding({ ruleId: "mask", secret: "******" }),
        ];
        const out = await postProcess(findings, preparedScan(), {
            config: {
                heuristics: { lockFile: false, notAlphanumericString: false, potentialUuid: false, sequentialString: false },
            },
        });

        expect(out.map((f) => f.ruleId)).toStrictEqual(["lock", "uuid", "seq", "mask"]);
    });

    it("drops a non-alphanumeric (masked) secret via the notAlphanumericString heuristic", async () => {
        expect.assertions(1);

        // Mixed symbols (not a single repeated char) slip past the sequential
        // heuristic but get dropped by notAlphanumericString.
        const findings = [sampleFinding({ ruleId: "mask", secret: "!@#$%^&*" }), sampleFinding({ ruleId: "real", secret: "ghp_abcdef1234567890" })];
        const out = await postProcess(findings, preparedScan(), undefined);

        expect(out.map((f) => f.ruleId)).toStrictEqual(["real"]);
    });
});

describe("postProcess — validation with resolved dependencies", () => {
    let server: Server;
    let url: string;
    let received: { akid?: string }[];

    beforeEach(async () => {
        received = [];
        server = createServer((request: IncomingMessage, response: ServerResponse) => {
            const akid = Array.isArray(request.headers["x-akid"]) ? request.headers["x-akid"][0] : request.headers["x-akid"];

            received.push({ akid });
            response.writeHead(200, { "Content-Type": "application/json" });
            response.end('{"ok":true}');
        });

        await new Promise<void>((_resolve) => {
            server.listen(0, "127.0.0.1", _resolve);
        });

        const address = server.address() as AddressInfo;

        url = `http://127.0.0.1:${String(address.port)}`;
    });

    afterEach(async () => {
        await new Promise<void>((_resolve) => {
            server.close(() => {
                _resolve();
            });
        });
    });

    it("injects the dependency's secret as a template variable and validates", async () => {
        expect.assertions(2);

        const meta = new Map<string, RuleMeta>([
            [
                "kingfisher.aws.2",
                {
                    dependsOnRule: [{ ruleId: "kingfisher.aws.1", variable: "AKID" }],
                    validation: {
                        content: { request: { headers: { "X-Akid": "{{ AKID }}" }, response_matcher: [{ status: [200], type: "StatusMatch" }], url } },
                        type: "Http",
                    },
                },
            ],
        ]);

        // Both findings live in the same file so the dep resolver can pair them.
        const findings = [
            sampleFinding({ file: "creds.env", ruleId: "kingfisher.aws.1", secret: "AKIAIOSFODNN7EXAMPLE" }),
            sampleFinding({ file: "creds.env", ruleId: "kingfisher.aws.2", secret: "wJalrXUtnFEMIK7MDENGbPxRfiCYEXAMPLEKEY" }),
        ];
        const out = await postProcess(findings, preparedScan(meta), { config: { validate: true } });

        const aws2 = out.find((f) => f.ruleId === "kingfisher.aws.2");

        expect(aws2?.validation).toBe("verified");
        // The dependency's secret landed in the outgoing request header.
        expect(received.some((r) => r.akid === "AKIAIOSFODNN7EXAMPLE")).toBe(true);
    });
});

describe("postProcess — companion rules", () => {
    let server: Server;
    let url: string;

    beforeEach(async () => {
        server = createServer((_request: IncomingMessage, response: ServerResponse) => {
            response.writeHead(200, { "Content-Type": "application/json" });
            response.end('{"ok":true}');
        });

        await new Promise<void>((_resolve) => {
            server.listen(0, "127.0.0.1", _resolve);
        });

        url = `http://127.0.0.1:${String((server.address() as AddressInfo).port)}`;
    });

    afterEach(async () => {
        await new Promise<void>((_resolve) => {
            server.close(() => {
                _resolve();
            });
        });
    });

    const meta = (): Map<string, RuleMeta> =>
        new Map<string, RuleMeta>([
            [
                "key.rule",
                {
                    dependsOnRule: [{ ruleId: "host.rule", variable: "HOST" }],
                    validation: { content: { request: { response_matcher: [{ status: [200], type: "StatusMatch" }], url } }, type: "Http" },
                },
            ],
        ]);
    const findings = (): Finding[] => [
        sampleFinding({ file: "env/.env", ruleId: "host.rule", secret: "myres.openai.azure.com" }),
        sampleFinding({ file: "env/.env", ruleId: "key.rule", secret: "7f3a9c1e5b2d48a6c0e9d1f47b83a25c" }),
    ];

    it("validates a rule through its companion and reports only the rule", async () => {
        expect.assertions(2);

        const out = await postProcess(findings(), { ...preparedScan(meta()), companionOnly: new Set(["host.rule"]) }, { config: { validate: true } });

        expect(out.map((f) => f.ruleId)).toStrictEqual(["key.rule"]);
        expect(out[0]?.validation).toBe("verified");
    });

    it("reports a dependency nobody marked as a companion, as before", async () => {
        expect.assertions(1);

        const out = await postProcess(findings(), preparedScan(meta()), { config: { validate: true } });

        expect(out.map((f) => f.ruleId)).toStrictEqual(["host.rule", "key.rule"]);
    });
});

describe("postProcess — validation host allowlist + cancellation", () => {
    let server: Server;
    let url: string;
    let host: string;

    beforeEach(async () => {
        server = createServer((_request: IncomingMessage, response: ServerResponse) => {
            response.writeHead(200, { "Content-Type": "application/json" });
            response.end('{"ok":true}');
        });

        await new Promise<void>((_resolve) => {
            server.listen(0, "127.0.0.1", _resolve);
        });

        const address = server.address() as AddressInfo;

        url = `http://127.0.0.1:${String(address.port)}/v`;
        host = `127.0.0.1:${String(address.port)}`;
    });

    afterEach(async () => {
        await new Promise<void>((_resolve) => {
            server.close(() => {
                _resolve();
            });
        });
    });

    const httpMeta = (): Map<string, RuleMeta> =>
        new Map<string, RuleMeta>([
            [
                "rule.http",
                {
                    validation: { content: { request: { response_matcher: [{ status: [200], type: "StatusMatch" }], url } }, type: "Http" },
                },
            ],
        ]);

    it("suppresses a commit-allowlisted finding before it reaches the validator", async () => {
        expect.assertions(3);

        let requests = 0;

        server.on("request", () => {
            requests += 1;
        });

        const options: ScanOptions = { config: { validate: true }, redact: false, reportSuppressed: true };
        const context = await createSuppressionContext(options, [process.cwd()]);
        const finding = { ...sampleFinding({ ruleId: "rule.http" }), commit: { sha: "abc" } };
        const result = await postProcessDetailed({ findings: [finding], suppressed: [] }, preparedScan(httpMeta()), options, {
            ...context,
            isCommitAllowlisted: (candidate) => candidate.commit?.sha === "abc",
        });

        expect(result.findings).toStrictEqual([]);
        expect(result.suppressed).toStrictEqual([{ ...finding, suppressedBy: "allowlist" }]);
        expect(requests).toBe(0);
    });

    it("skips findings whose validator host is not in `validateAllowedHosts`", async () => {
        expect.assertions(1);

        const findings = [sampleFinding({ ruleId: "rule.http" })];
        const out = await postProcess(findings, preparedScan(httpMeta()), {
            config: { validate: true, validateAllowedHosts: ["api.github.com"] },
        });

        expect(out[0]?.validation).toBe("skipped");
    });

    it("verifies when the validator host is allowlisted", async () => {
        expect.assertions(1);

        const findings = [sampleFinding({ ruleId: "rule.http" })];
        const out = await postProcess(findings, preparedScan(httpMeta()), {
            config: { validate: true, validateAllowedHosts: [host] },
        });

        expect(out[0]?.validation).toBe("verified");
    });

    it("propagates an already-aborted signal so the validator errors out", async () => {
        expect.assertions(1);

        const controller = new AbortController();

        controller.abort();

        const findings = [sampleFinding({ ruleId: "rule.http" })];
        const out = await postProcess(findings, preparedScan(httpMeta()), {
            config: { validate: true },
            signal: controller.signal,
        });

        expect(out[0]?.validation).toBe("error");
    });

    it("validates the real secret when redact=true and masks only the emitted finding", async () => {
        expect.assertions(4);

        const requested: string[] = [];

        server.on("request", (request) => {
            requested.push(request.url ?? "");
        });

        const secret = "ghp_REALSECRET123456";
        const meta = new Map<string, RuleMeta>([
            [
                "rule.http",
                {
                    validation: {
                        content: { request: { response_matcher: [{ status: [200], type: "StatusMatch" }], url: `${url}/{{TOKEN}}` } },
                        type: "Http",
                    },
                },
            ],
        ]);

        const out = await postProcess([sampleFinding({ ruleId: "rule.http", secret })], preparedScan(meta), {
            config: { validate: true, validateAllowedHosts: [host] },
            redact: true,
        });

        expect(out).toHaveLength(1);
        expect(out[0]?.validation).toBe("verified");
        expect(requested).toStrictEqual([`/v/${secret}`]);
        expect(out[0]?.secret).toBe(maskSecret(secret));
    });
});

describe("postProcess — redact interactions", () => {
    it("applies content-shape heuristics to real secrets when redact=true", async () => {
        expect.assertions(2);

        const noisy = sampleFinding({ ruleId: "short-secret", secret: "******" });
        const real = sampleFinding({ ruleId: "real-secret", secret: "ghp_abcdef1234567890" });

        const out = await postProcess([noisy, real], preparedScan(), { redact: true });

        expect(out.map((f) => f.ruleId)).toStrictEqual(["real-secret"]);
        expect(out[0]?.secret).toBe(maskSecret(real.secret));
    });

    it("applies the checksum filter to real matches when redact=true", async () => {
        expect.assertions(1);

        const meta: RuleMeta = {
            checksum: {
                actual: { requires_capture: "checksum", template: "{{ CHECKSUM | downcase }}" },
                expected: "{{ BODY | crc32_hex }}",
            },
            pattern: "(?xi)\n\\b\n(\n  zpka_(?P<body>[a-z0-9]{32})_(?P<checksum>[0-9a-f]{8})\n)\n",
        };
        const valid = sampleFinding({ match: "zpka_3e6c4f7d39954ca29353b7ab88589b64_de26cd55", ruleId: "kingfisher.zuplo.1" });
        const invalid = sampleFinding({ match: "zpka_3e6c4f7d39954ca29353b7ab88589b64_deadbeef", ruleId: "kingfisher.zuplo.1" });

        const out = await postProcess([valid, invalid], preparedScan(new Map([["kingfisher.zuplo.1", meta]])), { redact: true });

        expect(out.map((f) => f.match)).toStrictEqual([maskSecret(valid.match)]);
    });
});

describe("postProcess — inline baseline suppression", () => {
    it("suppresses via an inline Finding[] baseline (no file IO)", async () => {
        expect.assertions(1);

        const suppressed = sampleFinding({ ruleId: "known-leak", secret: "old-value" });
        const fresh = sampleFinding({ ruleId: "fresh-leak" });
        const out = await postProcess([suppressed, fresh], preparedScan(), { baseline: [suppressed] });

        expect(out.map((f) => f.ruleId)).toStrictEqual(["fresh-leak"]);
    });
});

describe("postProcess — suppressions", () => {
    it("drops findings whose content-hash or legacy fingerprint is in the baseline", async () => {
        expect.assertions(1);

        const suppressed = sampleFinding({ ruleId: "known-leak", secret: "old-value" });
        const fresh = sampleFinding({ ruleId: "fresh-leak" });
        const baselinePath = resolve(tmp, "baseline.json");

        await writeFile(baselinePath, JSON.stringify([suppressed]));

        const out = await postProcess([suppressed, fresh], preparedScan(), { baseline: baselinePath });

        expect(out.map((f) => f.ruleId)).toStrictEqual(["fresh-leak"]);
    });

    it("accepts baseline entries that recorded the whole match as the secret", async () => {
        expect.assertions(1);

        // Written before secret-group parity: the secret was the whole match.
        const old = sampleFinding({ match: `token = "abc123"`, ruleId: "moved", secret: `token = "abc123"`, startLine: 1 });
        const current = { ...old, secret: "abc123", startLine: 7 };
        const out = await postProcess([current], preparedScan(), { baseline: [old] });

        expect(out).toStrictEqual([]);
    });
});
