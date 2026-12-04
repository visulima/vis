import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const pailMock = { error: vi.fn(), info: vi.fn(), notice: vi.fn(), success: vi.fn(), warn: vi.fn() };

vi.mock(import("../../../src/io/logger"), () => {
    return { pail: pailMock };
});

vi.mock(import("../../../src/security/typosquats"), () => {
    return { scanDepsForTyposquats: vi.fn(async () => true) };
});

const detectPmMock = vi.fn(() => {
    return { name: "npm", version: "11.0.0" };
});
const runInstallCapturedMock = vi.fn(async () => {
    return { code: 0, output: "" };
});

vi.mock(import("../../../src/pm/pm-runner"), () => {
    return {
        detectLockfileDrift: vi.fn(() => undefined),
        detectPm: detectPmMock,
        resolveInstaller: vi.fn(() => {
            return { name: "npm", version: "11.0.0" };
        }),
        runInstallCaptured: runInstallCapturedMock,
    };
});

const lockfileFingerprintMock = vi.fn((): string | undefined => "before");
const verifyInstallLockfileMock = vi.fn(async () => {
    return { blocked: [], checked: 0, failed: [], policies: ["firstSeen", "publisherChange"] };
});

vi.mock(import("../../../src/security/install-verification"), async (importOriginal) => {
    const actual = await importOriginal();

    return {
        ...actual,
        lockfileFingerprint: lockfileFingerprintMock,
        verifyInstallLockfile: verifyInstallLockfileMock,
    };
});

const installModulePromise = import("../../../src/commands/install/handler");

const BLOCKED = {
    blocked: [{ packageName: "pkg", policy: "firstSeen", reason: "pkg@1.0.0 was published 5 min ago.", severity: "block", version: "1.0.0" }],
    checked: 1,
    failed: [],
    policies: ["firstSeen"],
};

const buildToolbox = (options: Record<string, unknown> = {}) => {
    return {
        argument: [],
        logger: { error: vi.fn(), info: vi.fn(), log: vi.fn(), warn: vi.fn() },
        options: { frozenLockfile: true, ...options },
        visConfig: { security: { policies: { firstSeen: { minutes: 1440 } } } },
        workspaceRoot: "/work",
    };
};

describe("vis install lockfile check", () => {
    beforeEach(() => {
        for (const mock of Object.values(pailMock)) {
            mock.mockClear();
        }

        runInstallCapturedMock.mockClear();
        verifyInstallLockfileMock.mockClear();
        lockfileFingerprintMock.mockReset();
        lockfileFingerprintMock.mockReturnValue("before");
        verifyInstallLockfileMock.mockResolvedValue({ blocked: [], checked: 0, failed: [], policies: ["firstSeen", "publisherChange"] });
    });

    afterEach(() => {
        process.exitCode = undefined;
    });

    it("refuses a rejected lockfile before the package manager runs", async () => {
        expect.assertions(5);

        verifyInstallLockfileMock.mockResolvedValueOnce(BLOCKED as never);

        const { default: install } = await installModulePromise;

        await install(buildToolbox() as never);

        expect(runInstallCapturedMock).not.toHaveBeenCalled();
        expect(process.exitCode).toBe(1);
        expect(verifyInstallLockfileMock).toHaveBeenCalledTimes(1);
        expect(pailMock.error.mock.calls[0]?.[0]).toContain("Nothing was installed.");
        expect(pailMock.error.mock.calls[0]?.[0]).toContain("[firstSeen] pkg@1.0.0 was published 5 min ago.");
    });

    it("runs the manager when the lockfile passes, and checks again only if the install changed the lockfile", async () => {
        expect.assertions(3);

        const { default: install } = await installModulePromise;

        await install(buildToolbox() as never);

        // The lockfile is the same before and after: one check.
        expect(runInstallCapturedMock).toHaveBeenCalledTimes(1);
        expect(verifyInstallLockfileMock).toHaveBeenCalledTimes(1);

        lockfileFingerprintMock.mockReturnValueOnce("before").mockReturnValue("after");
        verifyInstallLockfileMock.mockClear();

        await install(buildToolbox() as never);

        expect(verifyInstallLockfileMock).toHaveBeenCalledTimes(2);
    });

    it("checks a lockfile the install created, and fails the run when it is rejected", async () => {
        expect.assertions(4);

        lockfileFingerprintMock.mockReturnValueOnce(undefined).mockReturnValue("created");
        verifyInstallLockfileMock.mockResolvedValueOnce(BLOCKED as never);

        const { default: install } = await installModulePromise;

        await install(buildToolbox() as never);

        // No lockfile before: nothing to refuse up front, so the manager runs and the new lockfile is checked afterwards.
        expect(runInstallCapturedMock).toHaveBeenCalledTimes(1);
        expect(verifyInstallLockfileMock).toHaveBeenCalledTimes(1);
        expect(process.exitCode).toBe(1);
        expect(pailMock.error.mock.calls[0]?.[0]).toContain("already in node_modules");
    });

    it("passes --offline on, so the check can skip itself", async () => {
        expect.assertions(1);

        const { default: install } = await installModulePromise;

        await install(buildToolbox({ offline: true }) as never);

        expect(verifyInstallLockfileMock).toHaveBeenCalledWith(expect.objectContaining({ offline: true, packageManager: "npm" }));
    });

    it("does not check a lockfile after an install that failed", async () => {
        expect.assertions(2);

        runInstallCapturedMock.mockResolvedValueOnce({ code: 2, output: "" });
        lockfileFingerprintMock.mockReturnValueOnce("before").mockReturnValue("after");

        const { default: install } = await installModulePromise;

        await install(buildToolbox() as never);

        expect(verifyInstallLockfileMock).toHaveBeenCalledTimes(1);
        expect(process.exitCode).toBe(2);
    });

    it("warns when a policy could not run and still installs", async () => {
        expect.assertions(3);

        verifyInstallLockfileMock.mockResolvedValueOnce({ blocked: [], checked: 4, failed: [{ policy: "firstSeen", reason: "policy.firstSeen failed: Registry returned 503 for pkg" }], policies: ["firstSeen"] } as never);

        const { default: install } = await installModulePromise;

        await install(buildToolbox() as never);

        expect(runInstallCapturedMock).toHaveBeenCalledTimes(1);
        expect(pailMock.warn.mock.calls[0]?.[0]).toContain("Registry returned 503 for pkg");
        expect(pailMock.success).not.toHaveBeenCalled();
    });
});
