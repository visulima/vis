import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { PolicyInput } from "../../../src/security/policies";
import { evaluatePolicies } from "../../../src/security/policies";
import { evaluateFirstSeenPolicy } from "../../../src/security/policies/first-seen";

let homeOverride: string;

vi.mock(import("node:os"), async (importOriginal) => {
    const actual = await importOriginal();

    return { ...actual, homedir: () => homeOverride };
});

const { clearPackumentCache } = await import("../../../src/security/marshalls/packument");

const stubFetch = (body: unknown): ReturnType<typeof vi.fn> => {
    const handler = vi.fn(async () => {
        return {
            json: async () => body,
            ok: true,
            status: 200,
        };
    });

    vi.stubGlobal("fetch", handler);

    return handler;
};

const packument = (name: string, time: Record<string, string>): Record<string, unknown> => {
    return {
        name,
        time,
        versions: Object.fromEntries(Object.keys(time).map((v) => [v, { version: v }])),
    };
};

const buildInput = (workspaceRoot: string): PolicyInput => {
    return {
        offline: false,
        packageManager: "npm",
        packages: [{ isDev: false, name: "evil", version: "1.0.0" }],
        workspaceRoot,
    };
};

describe(evaluateFirstSeenPolicy, () => {
    let workspaceRoot: string;

    beforeEach(() => {
        homeOverride = mkdtempSync(join(tmpdir(), "vis-firstseen-home-"));
        workspaceRoot = mkdtempSync(join(tmpdir(), "vis-firstseen-ws-"));
    });

    afterEach(() => {
        clearPackumentCache();
        vi.unstubAllGlobals();
        vi.restoreAllMocks();
        rmSync(homeOverride, { force: true, recursive: true });
        rmSync(workspaceRoot, { force: true, recursive: true });
    });

    it("emits nothing when firstSeen.minutes is explicitly 0", async () => {
        expect.assertions(2);

        const handler = stubFetch(packument("evil", { "1.0.0": new Date(Date.now() - 60_000).toISOString() }));

        await expect(evaluateFirstSeenPolicy(buildInput(workspaceRoot), { security: { policies: { firstSeen: { minutes: 0 } } } })).resolves.toStrictEqual([]);
        expect(handler).not.toHaveBeenCalled();
    });

    it("applies the 24 h default when firstSeen.minutes is unset, and says it is the default", async () => {
        expect.assertions(4);

        stubFetch(packument("evil", { "1.0.0": new Date(Date.now() - 30 * 60_000).toISOString() }));

        const decisions = await evaluateFirstSeenPolicy(buildInput(workspaceRoot), {});

        expect(decisions).toHaveLength(1);
        expect(decisions[0]?.data).toMatchObject({ minimumMinutes: 1440 });
        expect(decisions[0]?.reason).toContain("below the 1440 min firstSeen cooldown (the default; set security.policies.firstSeen.minutes to change it, 0 turns it off).");
        expect(decisions[0]?.severity).toBe("block");
    });

    it("applies the default to a firstSeen block that only lists excludes", async () => {
        expect.assertions(2);

        stubFetch(packument("evil", { "1.0.0": new Date(Date.now() - 30 * 60_000).toISOString() }));

        await expect(evaluateFirstSeenPolicy(buildInput(workspaceRoot), { security: { policies: { firstSeen: { exclude: ["other"] } } } })).resolves.toHaveLength(1);
        await expect(evaluateFirstSeenPolicy(buildInput(workspaceRoot), { security: { policies: { firstSeen: { exclude: ["evil"] } } } })).resolves.toStrictEqual([]);
    });

    describe("with a pnpm exclusion list", () => {
        const pnpmInput = (): PolicyInput => {
            return { ...buildInput(workspaceRoot), packageManager: "pnpm" };
        };
        const freshEvil = (): void => {
            stubFetch(packument("evil", { "1.0.0": new Date(Date.now() - 30 * 60_000).toISOString() }));
        };

        it("exempts a recently published locked version that pnpm's minimumReleaseAgeExclude names", async () => {
            expect.assertions(1);

            writeFileSync(join(workspaceRoot, "pnpm-workspace.yaml"), "minimumReleaseAgeExclude:\n  - evil\n");
            freshEvil();

            await expect(evaluateFirstSeenPolicy(pnpmInput(), {})).resolves.toStrictEqual([]);
        });

        it("still blocks when firstSeen.exclude is set explicitly, even to an empty list", async () => {
            expect.assertions(2);

            writeFileSync(join(workspaceRoot, "pnpm-workspace.yaml"), "minimumReleaseAgeExclude:\n  - evil\n");
            freshEvil();

            await expect(evaluateFirstSeenPolicy(pnpmInput(), { security: { policies: { firstSeen: { exclude: [] } } } })).resolves.toHaveLength(1);
            await expect(evaluateFirstSeenPolicy(pnpmInput(), { security: { policies: { firstSeen: { exclude: ["other"] } } } })).resolves.toHaveLength(1);
        });

        it("lets `vis audit` pass a pnpm-exempt fresh locked version and fail the same version when pnpm exempts nothing", async () => {
            expect.assertions(2);

            freshEvil();

            const audit = async () => {
                const decisions = await evaluatePolicies(pnpmInput(), "audit", { visConfig: {} });

                return decisions.filter((decision) => decision.policy === "firstSeen" && decision.severity === "block");
            };

            await expect(audit()).resolves.toHaveLength(1);

            writeFileSync(join(workspaceRoot, "pnpm-workspace.yaml"), "minimumReleaseAgeExclude:\n  - evil\n");
            clearPackumentCache();

            await expect(audit()).resolves.toStrictEqual([]);
        });

        it("blocks when pnpm's list does not name the package", async () => {
            expect.assertions(1);

            writeFileSync(join(workspaceRoot, "pnpm-workspace.yaml"), "minimumReleaseAgeExclude:\n  - other\n");
            freshEvil();

            await expect(evaluateFirstSeenPolicy(pnpmInput(), {})).resolves.toHaveLength(1);
        });
    });

    it("does not call a cooldown the user wrote the default", async () => {
        expect.assertions(2);

        stubFetch(packument("evil", { "1.0.0": new Date(Date.now() - 30 * 60_000).toISOString() }));

        const decisions = await evaluateFirstSeenPolicy(buildInput(workspaceRoot), { security: { policies: { firstSeen: { minutes: 2880 } } } });

        expect(decisions[0]?.reason).toContain("below the 2880 min firstSeen cooldown.");
        expect(decisions[0]?.reason).not.toContain("default");
    });

    it("blocks a version published inside the cooldown window", async () => {
        expect.assertions(3);

        const publishedAt = new Date(Date.now() - 30 * 60_000).toISOString(); // 30 min ago

        stubFetch(packument("evil", { "1.0.0": publishedAt }));

        const decisions = await evaluateFirstSeenPolicy(buildInput(workspaceRoot), {
            security: { policies: { firstSeen: { minutes: 1440 } } },
        });

        expect(decisions).toHaveLength(1);
        expect(decisions[0]?.severity).toBe("block");
        expect(decisions[0]?.policy).toBe("firstSeen");
    });

    it("allows a version older than the cooldown window", async () => {
        expect.assertions(1);

        const publishedAt = new Date(Date.now() - 5 * 24 * 60 * 60_000).toISOString(); // 5 days ago

        stubFetch(packument("evil", { "1.0.0": publishedAt }));

        const decisions = await evaluateFirstSeenPolicy(buildInput(workspaceRoot), {
            security: { policies: { firstSeen: { minutes: 1440 } } },
        });

        expect(decisions).toStrictEqual([]);
    });

    it("honors an exclude glob", async () => {
        expect.assertions(1);

        const publishedAt = new Date(Date.now() - 1000).toISOString();

        stubFetch(packument("evil", { "1.0.0": publishedAt }));

        const decisions = await evaluateFirstSeenPolicy(buildInput(workspaceRoot), {
            security: { policies: { firstSeen: { exclude: ["ev*"], minutes: 1440 } } },
        });

        expect(decisions).toStrictEqual([]);
    });
});
