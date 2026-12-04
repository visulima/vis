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

        const [finding] = await runMinReleaseAgeMarshall([{ name: "demo", spec: "1.0.0" }], { minutes: 60, now: () => now });

        expect(finding).toMatchObject({ ageMinutes: 29, kind: "too-new" });
        // Exactly at the limit is old enough.
        await expect(runMinReleaseAgeMarshall([{ name: "demo", spec: "1.0.0" }], { minutes: 29.5, now: () => now })).resolves.toStrictEqual([]);
    });

    it("does nothing for a cooldown of 0 or less, without asking the registry", async () => {
        expect.assertions(3);

        const handler = stubRegistry("demo", { "1.0.0": new Date().toISOString() });

        await expect(runMinReleaseAgeMarshall([{ name: "demo", spec: "1.0.0" }], { minutes: 0 })).resolves.toStrictEqual([]);
        await expect(runMinReleaseAgeMarshall([{ name: "demo", spec: "1.0.0" }], { minutes: -5 })).resolves.toStrictEqual([]);
        expect(handler).not.toHaveBeenCalled();
    });
});

describe("which version the release age is checked against", () => {
    let workspaceRoot: string;

    beforeEach(() => {
        homeOverride = mkdtempSync(join(tmpdir(), "vis-minage-spec-home-"));
        workspaceRoot = mkdtempSync(join(tmpdir(), "vis-minage-spec-ws-"));
    });

    afterEach(() => {
        clearPackumentCache();
        vi.unstubAllGlobals();
        rmSync(homeOverride, { force: true, recursive: true });
        rmSync(workspaceRoot, { force: true, recursive: true });
    });

    /** Old 1.0.0, then fresh 1.2.9 and 1.9.9 (the newest, `latest` and `next`), a fresh prerelease, and an old 2.0.0 that `latest` does not point at. */
    const stubFreshNewest = (): void => {
        const fetchStub = vi.fn(async () => {
            return {
                json: async () => {
                    return {
                        "dist-tags": { latest: "1.9.9", next: "1.9.9" },
                        name: "demo",
                        time: {
                            "1.0.0": minutesAgo(100 * 24 * 60),
                            "1.2.0": minutesAgo(50 * 24 * 60),
                            "1.2.9": minutesAgo(60),
                            "1.9.9": minutesAgo(60),
                            "2.0.0-beta.1": minutesAgo(30),
                        },
                        versions: Object.fromEntries(["1.0.0", "1.2.0", "1.2.9", "1.9.9", "2.0.0-beta.1"].map((version) => [version, { version }])),
                    };
                },
                ok: true,
                status: 200,
            };
        });

        vi.stubGlobal("fetch", fetchStub);
    };

    const check = async (spec: string | undefined) =>
        runMarshallPipeline([], {
            config: ONLY_RELEASE_AGE,
            minReleaseAge: resolveFirstSeen({}),
            minReleaseAgeTargets: [{ name: "demo", spec }],
            workspaceRoot,
        });

    it.each([
        ["^1", "1.9.9"],
        ["~1.2", "1.2.9"],
        [">=1 <3", "1.9.9"],
        ["1", "1.9.9"],
        ["next", "1.9.9"],
        ["1.9.9", "1.9.9"],
        [undefined, "1.9.9"],
        ["latest", "1.9.9"],
    ])("refuses %s because it resolves to the fresh %s", async (spec, version) => {
        expect.assertions(3);

        stubFreshNewest();

        const findings = await check(spec);
        const [finding] = findings.all();

        expect(findings.size()).toBe(1);
        expect(finding?.severity).toBe("error");
        expect(finding?.message).toContain(`${version} was published`);
    });

    it("does not look at the lower bound of a range or at a prerelease", async () => {
        expect.assertions(2);

        stubFreshNewest();

        // `^1.0.0` coerces to 1.0.0, which is old; the manager would install 1.9.9.
        const range = await check("^1.0.0");
        const pinnedOld = await check("1.0.0");

        expect(range.all()[0]?.message).toContain("1.9.9 was published");
        expect(pinnedOld.isEmpty()).toBe(true);
    });

    it("exempts the resolved version when the exclude list names it as name@version", async () => {
        expect.assertions(2);

        stubFreshNewest();

        const findings = await runMarshallPipeline([], {
            config: ONLY_RELEASE_AGE,
            minReleaseAge: resolveFirstSeen({ security: { policies: { firstSeen: { exclude: ["demo@1.9.9"] } } } }),
            minReleaseAgeTargets: [{ name: "demo", spec: "^1" }],
            workspaceRoot,
        });
        const other = await runMarshallPipeline([], {
            config: ONLY_RELEASE_AGE,
            minReleaseAge: resolveFirstSeen({ security: { policies: { firstSeen: { exclude: ["demo@1.2.9"] } } } }),
            minReleaseAgeTargets: [{ name: "demo", spec: "^1" }],
            workspaceRoot,
        });

        expect(findings.isEmpty()).toBe(true);
        expect(other.size()).toBe(1);
    });

    it.each(["nope", "^9"])("warns instead of skipping the check when %s names no version", async (spec) => {
        expect.assertions(5);

        stubFreshNewest();

        const findings = await check(spec);
        const [finding] = findings.all();

        expect(findings.size()).toBe(1);
        expect(finding?.severity).toBe("warning");
        expect(finding?.message).toContain(`Could not verify the release age of demo@${spec}`);
        expect(finding?.message).toContain("security.policies.firstSeen.minutes = 1440, the default");
        expect(finding?.suggestedAction).toContain("MARSHALL_DISABLE_MIN_RELEASE_AGE=1");
    });

    it("takes an exact pin as typed: the manager fails on a missing version itself", async () => {
        expect.assertions(1);

        stubFreshNewest();

        const findings = await check("9.9.9-x.y");

        expect(findings.isEmpty()).toBe(true);
    });
});

describe("a registry failure during the release-age check", () => {
    beforeEach(() => {
        homeOverride = mkdtempSync(join(tmpdir(), "vis-minage-outage-home-"));
    });

    afterEach(() => {
        clearPackumentCache();
        vi.unstubAllGlobals();
        rmSync(homeOverride, { force: true, recursive: true });
    });

    const check = async (options: { offline?: boolean } = {}) =>
        runMarshallPipeline([{ name: "demo", version: "1.0.0" }], { config: ONLY_RELEASE_AGE, minReleaseAge: resolveFirstSeen({}), ...options });

    it("warns, naming the package, the setting and the opt-out, on a 5xx", async () => {
        expect.assertions(6);

        vi.stubGlobal(
            "fetch",
            vi.fn(async () => {
                return { json: async () => { return {}; }, ok: false, status: 503 };
            }),
        );

        const findings = await check();
        const [finding] = findings.all();

        expect(findings.size()).toBe(1);
        expect(finding?.marshall).toBe("minReleaseAge");
        expect(finding?.severity).toBe("warning");
        expect(finding?.message).toContain("Could not verify the release age of demo@1.0.0: Registry returned 503 for demo");
        expect(finding?.message).toContain("security.policies.firstSeen.minutes = 1440, the default");
        expect(finding?.suggestedAction).toContain("MARSHALL_DISABLE_MIN_RELEASE_AGE=1");
    });

    it("warns on a timeout", async () => {
        expect.assertions(3);

        vi.stubGlobal(
            "fetch",
            vi.fn(async () => {
                throw Object.assign(new Error("The operation was aborted due to timeout"), { name: "TimeoutError" });
            }),
        );

        const findings = await check();

        expect(findings.size()).toBe(1);
        expect(findings.all()[0]?.severity).toBe("warning");
        expect(findings.all()[0]?.message).toContain("aborted due to timeout");
    });

    it("does not block the add: a warning proceeds without a terminal", async () => {
        expect.assertions(1);

        vi.stubGlobal(
            "fetch",
            vi.fn(async () => {
                return { json: async () => { return {}; }, ok: false, status: 502 };
            }),
        );

        const findings = await check();

        await expect(presentMarshallFindings(findings, NON_INTERACTIVE)).resolves.toBe(true);
    });

    it("stays quiet when the registry says it does not know the package", async () => {
        expect.assertions(1);

        vi.stubGlobal(
            "fetch",
            vi.fn(async () => {
                return { json: async () => { return {}; }, ok: false, status: 404 };
            }),
        );

        const findings = await check();

        expect(findings.isEmpty()).toBe(true);
    });

    it("is skipped, not warned, when the run is offline and the cache has nothing", async () => {
        expect.assertions(2);

        const handler = vi.fn(async () => {
            throw new Error("unreachable");
        });

        vi.stubGlobal("fetch", handler);

        const findings = await check({ offline: true });

        expect(findings.isEmpty()).toBe(true);
        expect(handler).not.toHaveBeenCalled();
    });

    it("is skipped, not warned, when the marshall is disabled for the run", async () => {
        expect.assertions(2);

        vi.stubEnv("MARSHALL_DISABLE_MIN_RELEASE_AGE", "1");

        const handler = vi.fn(async () => {
            throw new Error("unreachable");
        });

        vi.stubGlobal("fetch", handler);

        const findings = await check();

        expect(findings.isEmpty()).toBe(true);
        expect(handler).not.toHaveBeenCalled();
    });
});
