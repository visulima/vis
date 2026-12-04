import { existsSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { formatInstallVerificationFailure, lockfileFingerprint, verifyInstallLockfile } from "../../src/security/install-verification";
import { clearPackumentCache } from "../../src/security/marshalls/packument";

let homeOverride: string;
let root: string;

vi.mock(import("node:os"), async (importOriginal) => {
    const actual = await importOriginal();

    return {
        ...actual,
        homedir: () => homeOverride,
    };
});

const HOUR_MS = 60 * 60 * 1000;
const ago = (hours: number): string => new Date(Date.now() - hours * HOUR_MS).toISOString();
const SIGNED = { dist: { attestations: { provenance: { predicateType: "x" } } } };

interface Fixture {
    time: Record<string, string>;
    versions: Record<string, Record<string, unknown>>;
}

const FIXTURES: Record<string, Fixture> = {
    // 1.1.0 was published two hours ago.
    fresh: { time: { "1.0.0": ago(500), "1.1.0": ago(2) }, versions: { "1.0.0": {}, "1.1.0": {} } },
    mature: { time: { "1.0.0": ago(500) }, versions: { "1.0.0": {} } },
    // 1.1.0 is old enough for the cooldown but dropped the provenance 1.0.0 carried.
    unsigned: { time: { "1.0.0": ago(400), "1.1.0": ago(300) }, versions: { "1.0.0": SIGNED, "1.1.0": {} } },
};

const stubRegistry = (): ReturnType<typeof vi.fn> => {
    const handler = vi.fn(async (url: string | URL) => {
        const name = decodeURIComponent(String(url).split("/").pop() ?? "");
        const fixture = FIXTURES[name];

        if (name === "broken") {
            return { json: async () => { return {}; }, ok: false, status: 503 };
        }

        if (fixture === undefined) {
            return { json: async () => { return {}; }, ok: false, status: 404 };
        }

        return { json: async () => { return { name, time: fixture.time, versions: fixture.versions }; }, ok: true, status: 200 };
    });

    vi.stubGlobal("fetch", handler);

    return handler;
};

const writeNpmLock = (entries: Record<string, string>): void => {
    const packages: Record<string, unknown> = { "": { name: "app", version: "1.0.0" } };

    for (const [name, version] of Object.entries(entries)) {
        packages[`node_modules/${name}`] = { integrity: "sha512-x", resolved: `https://registry.npmjs.org/${name}/-/${name}-${version}.tgz`, version };
    }

    writeFileSync(join(root, "package-lock.json"), JSON.stringify({ lockfileVersion: 3, name: "app", packages, requires: true, version: "1.0.0" }));
};

const verify = (overrides: Parameters<typeof verifyInstallLockfile>[0] extends infer O ? Partial<O> : never = {}) =>
    verifyInstallLockfile({ offline: false, packageManager: "npm", visConfig: {}, workspaceRoot: root, ...overrides });

describe(verifyInstallLockfile, () => {
    beforeEach(() => {
        homeOverride = mkdtempSync(join(tmpdir(), "vis-install-verify-home-"));
        root = mkdtempSync(join(tmpdir(), "vis-install-verify-root-"));
        mkdirSync(join(homeOverride, ".vis"), { recursive: true });
        clearPackumentCache();
        delete process.env.MARSHALL_DISABLE_MIN_RELEASE_AGE;
        delete process.env.MARSHALL_DISABLE_PROVENANCE;
        delete process.env.MARSHALL_DISABLE_ALL;
    });

    afterEach(() => {
        vi.unstubAllGlobals();
        delete process.env.MARSHALL_DISABLE_MIN_RELEASE_AGE;
        delete process.env.MARSHALL_DISABLE_PROVENANCE;
        delete process.env.MARSHALL_DISABLE_ALL;

        for (const path of [homeOverride, root]) {
            if (existsSync(path)) {
                rmSync(path, { force: true, recursive: true });
            }
        }
    });

    it("blocks a locked version younger than the default 24 h cooldown", async () => {
        expect.assertions(4);

        stubRegistry();
        writeNpmLock({ fresh: "1.1.0", mature: "1.0.0" });

        const result = await verify();

        expect(result.policies).toContain("firstSeen");
        expect(result.checked).toBe(2);
        expect(result.blocked.map((decision) => `${decision.policy}:${decision.packageName}@${decision.version}`)).toStrictEqual(["firstSeen:fresh@1.1.0"]);
        expect(result.failed).toStrictEqual([]);
    });

    it("blocks a locked version that dropped the provenance an earlier release carried, with the trust policy on by default", async () => {
        expect.assertions(2);

        stubRegistry();
        writeNpmLock({ unsigned: "1.1.0" });

        // The default only looks at downgrades younger than `ignoreAfter` (30 days); widen it past the fixture's age.
        const result = await verify({ visConfig: { security: { policies: { publisherChange: { ignoreAfter: 1_000_000, mode: "no-downgrade" } } } } });

        expect(result.blocked.map((decision) => decision.policy)).toStrictEqual(["publisherChange"]);
        expect(result.blocked[0]?.reason).toContain("dropped the provenance attestation");
    });

    it("runs the trust policy with its default when the config sets no mode", async () => {
        expect.assertions(1);

        stubRegistry();
        writeNpmLock({ mature: "1.0.0" });

        const run1 = await verify();

        expect(run1.policies).toStrictEqual(["firstSeen", "publisherChange"]);
    });

    it.each([
        { label: "--offline", overrides: { offline: true } },
        { label: "firstSeen.minutes: 0 together with publisherChange.mode: off", overrides: { visConfig: { security: { policies: { firstSeen: { minutes: 0 }, publisherChange: { mode: "off" } } } } } },
    ] as const)("skips the check for $label without asking the registry", async ({ overrides }) => {
        expect.assertions(3);

        const fetchMock = stubRegistry();

        writeNpmLock({ fresh: "1.1.0" });

        const result = await verify(overrides);

        expect(result.policies).toStrictEqual([]);
        expect(result.blocked).toStrictEqual([]);
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it("keeps the cooldown check off for firstSeen.minutes: 0 and the trust check on", async () => {
        expect.assertions(2);

        stubRegistry();
        writeNpmLock({ fresh: "1.1.0" });

        const result = await verify({ visConfig: { security: { policies: { firstSeen: { minutes: 0 } } } } });

        expect(result.policies).toStrictEqual(["publisherChange"]);
        expect(result.blocked).toStrictEqual([]);
    });

    it("drops only the cooldown for MARSHALL_DISABLE_MIN_RELEASE_AGE and only the trust policy for MARSHALL_DISABLE_PROVENANCE", async () => {
        expect.assertions(2);

        stubRegistry();
        writeNpmLock({ fresh: "1.1.0" });

        process.env.MARSHALL_DISABLE_MIN_RELEASE_AGE = "1";

        const run2 = await verify();

        expect(run2.policies).toStrictEqual(["publisherChange"]);

        process.env.MARSHALL_DISABLE_PROVENANCE = "1";

        const run3 = await verify();

        expect(run3.policies).toStrictEqual([]);
    });

    it("skips when there is no lockfile to read", async () => {
        expect.assertions(2);

        const fetchMock = stubRegistry();

        await expect(verify()).resolves.toMatchObject({ checked: 0, policies: [] });
        expect(fetchMock).not.toHaveBeenCalled();
    });

    it("asks the registry only about entries that are not on record yet", async () => {
        expect.assertions(4);

        const fetchMock = stubRegistry();

        writeNpmLock({ mature: "1.0.0" });

        const run4 = await verify();

        expect(run4.checked).toBe(1);
        expect(fetchMock).toHaveBeenCalledTimes(1);

        // The same lockfile again costs nothing; one more entry costs one request.
        const run5 = await verify();

        expect(run5.checked).toBe(0);

        writeNpmLock({ mature: "1.0.0", unsigned: "1.1.0" });
        fetchMock.mockClear();
        clearPackumentCache();

        await verify();

        expect(fetchMock.mock.calls.map(([url]) => String(url).split("/").pop())).toStrictEqual(["unsigned"]);
    });

    it("does not put a rejected entry on record", async () => {
        expect.assertions(2);

        stubRegistry();
        writeNpmLock({ fresh: "1.1.0" });

        const run6 = await verify();

        expect(run6.blocked).toHaveLength(1);

        const run7 = await verify();

        expect(run7.blocked).toHaveLength(1);
    });

    it("reports a policy that could not run and records nothing", async () => {
        expect.assertions(3);

        stubRegistry();
        FIXTURES.broken = FIXTURES.mature as Fixture;
        writeNpmLock({ broken: "1.0.0", mature: "1.0.0" });

        const result = await verify();

        expect(result.failed.map((entry) => entry.policy)).toContain("firstSeen");
        expect(result.blocked).toStrictEqual([]);

        writeNpmLock({ mature: "1.0.0" });

        // The failed run left no record, so the clean lockfile is looked up again.
        const run8 = await verify();

        expect(run8.checked).toBe(1);

        delete FIXTURES.broken;
    });

    it("does not treat a package the registry does not know as a finding, and asks about it again", async () => {
        expect.assertions(3);

        const fetchMock = stubRegistry();

        writeNpmLock({ "internal-only": "1.0.0" });

        const first = await verify();

        expect(first.blocked).toStrictEqual([]);

        fetchMock.mockClear();
        clearPackumentCache();

        // Nothing judged it, so it is not on record.
        const second = await verify();

        expect(second.checked).toBe(1);
        expect(fetchMock.mock.calls.length).toBeGreaterThan(0);
    });

    it("does not let a record made in one workspace, or under another registry, excuse an entry in a different one", async () => {
        expect.assertions(3);

        stubRegistry();
        writeNpmLock({ mature: "1.0.0" });

        const first = await verify();
        const again = await verify();

        expect(first.checked).toBe(1);
        expect(again.checked).toBe(0);

        // The same lockfile behind another registry configuration is looked up again.
        writeFileSync(join(root, ".npmrc"), "registry=https://registry.example.test/\n");

        const other = await verify();

        expect(other.checked).toBe(1);
    });

    it("does not record an entry whose locked version the packument does not name", async () => {
        expect.assertions(2);

        stubRegistry();
        // `mature` knows 1.0.0 only: a lockfile that names 1.1.0 is newer than what the registry answer holds.
        writeNpmLock({ mature: "1.1.0" });

        const first = await verify();
        const second = await verify();

        expect(first.checked).toBe(1);
        expect(second.checked).toBe(1);
    });
});

describe(lockfileFingerprint, () => {
    beforeEach(() => {
        root = mkdtempSync(join(tmpdir(), "vis-install-fingerprint-"));
    });

    afterEach(() => {
        rmSync(root, { force: true, recursive: true });
    });

    it("is undefined without a lockfile and changes with its content", () => {
        expect.assertions(3);

        expect(lockfileFingerprint(root, "npm")).toBeUndefined();

        writeNpmLock({ mature: "1.0.0" });

        const first = lockfileFingerprint(root, "npm");

        writeNpmLock({ mature: "1.0.1" });

        expect(first).toMatch(/^[\da-f]{64}$/);
        expect(lockfileFingerprint(root, "npm")).not.toBe(first);
    });
});

describe(formatInstallVerificationFailure, () => {
    const result = {
        blocked: [{ packageName: "x", policy: "firstSeen" as const, reason: "x@1.0.0 was published 5 min ago.", severity: "block" as const, version: "1.0.0" }],
        checked: 3,
        failed: [],
        policies: ["firstSeen" as const],
    };

    it("says nothing was installed before the install, and that the packages are in node_modules after it", () => {
        expect.assertions(3);

        const [before, ...rest] = formatInstallVerificationFailure(result, "before");

        expect(before).toContain("Nothing was installed.");
        expect(formatInstallVerificationFailure(result, "after")[0]).toContain("already in node_modules");
        expect(rest.join("\n")).toContain("MARSHALL_DISABLE_MIN_RELEASE_AGE=1");
    });
});
