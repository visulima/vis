import { mkdirSync, writeFileSync } from "node:fs";

import { join } from "@visulima/path";
import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { buildSupplyChainPosture } from "../../../src/commands/doctor/supply-chain";
import type { VisConfig } from "../../../src/config/workspace";
import { cleanupTemporaryDirectory, createTemporaryDirectory } from "../../test-helpers";

const baseSecurity: VisConfig = {
    security: {
        blockExoticSubdeps: true,
        policies: {
            firstSeen: { minutes: 1440 },
            installScripts: { allow: { esbuild: true } },
            publisherChange: { mode: "no-downgrade" },
        },
    },
};

describe(buildSupplyChainPosture, () => {
    let workspaceRoot: string;

    beforeEach(() => {
        workspaceRoot = createTemporaryDirectory("vis-supply-chain-");
    });

    afterEach(() => {
        cleanupTemporaryDirectory(workspaceRoot);
    });

    describe("release-age and trust defaults", () => {
        const find = (config: VisConfig | undefined, text: string) => buildSupplyChainPosture(config).findings.find((finding) => finding.label.includes(text));

        it("reports the 24 h cooldown as active by default, with the opt-out, instead of warning that nothing is set", () => {
            expect.assertions(4);

            const finding = find({ security: {} }, "policies.firstSeen.minutes");

            expect(finding?.label).toBe("policies.firstSeen.minutes: 1440 minutes (default)");
            expect(finding?.severity).toBe("ok");
            expect(finding?.detail).toContain("Active by default");
            expect(finding?.detail).toContain("security.policies.firstSeen.minutes: 0");
        });

        it("reports the trust policy as on when nothing sets it, and how to opt out", () => {
            expect.assertions(4);

            const finding = find({ security: {} }, "policies.publisherChange.mode");

            expect(finding?.label).toBe("policies.publisherChange.mode: no-downgrade");
            expect(finding?.severity).toBe("ok");
            expect(finding?.detail).toContain("security.policies.publisherChange.mode: 'off'");
            expect(finding?.detail).toContain("security.marshalls.provenance.enabled: false");
        });

        it("does the same for a config that has no security block at all", () => {
            expect.assertions(3);

            const result = buildSupplyChainPosture(undefined);

            expect(result.findings.some((finding) => finding.label.startsWith("No security config"))).toBe(false);
            expect(find(undefined, "policies.firstSeen.minutes")?.severity).toBe("ok");
            expect(find(undefined, "policies.publisherChange.mode")?.severity).toBe("ok");
        });

        it("still warns on an explicit opt-out", () => {
            expect.assertions(4);

            const config: VisConfig = { security: { policies: { firstSeen: { minutes: 0 }, publisherChange: { mode: "off" } } } };

            expect(find(config, "policies.firstSeen.minutes")?.severity).toBe("warn");
            expect(find(config, "policies.firstSeen.minutes")?.label).toContain("explicitly 0");
            expect(find(config, "policies.publisherChange.mode")?.severity).toBe("warn");
            expect(find(config, "policies.publisherChange.mode")?.label).toBe("policies.publisherChange.mode: off");
        });

        it("shows a written cooldown without calling it the default", () => {
            expect.assertions(2);

            const finding = find({ security: { policies: { firstSeen: { minutes: 2880 } } } }, "policies.firstSeen.minutes");

            expect(finding?.label).toBe("policies.firstSeen.minutes: 2880 minutes");
            expect(finding?.severity).toBe("ok");
        });
    });

    it("emits an error finding when a referenced patch file is missing", () => {
        expect.assertions(3);

        // Two entries — only one patch file exists on disk. The other
        // entry must surface as an `error` finding.
        writeFileSync(
            join(workspaceRoot, "package.json"),
            JSON.stringify(
                {
                    name: "root",
                    patchedDependencies: {
                        "ghost@2.0.0": "patches/missing.patch",
                        "lodash@4.17.21": "patches/lodash.patch",
                    },
                },
                undefined,
                2,
            ),
        );
        mkdirSync(join(workspaceRoot, "patches"), { recursive: true });
        writeFileSync(join(workspaceRoot, "patches", "lodash.patch"), "diff --git a/x b/x\n");

        const result = buildSupplyChainPosture(baseSecurity, { packageManager: "bun", workspaceRoot });

        const patchFinding = result.findings.find((finding) => finding.label.includes("missing patch file"));

        expect(patchFinding).toBeDefined();
        expect(patchFinding?.severity).toBe("error");
        // Section status must escalate to `error` because of the patch.
        expect(result.status).toBe("error");
    });

    it("emits an ok finding summarising entry count when every patch file resolves", () => {
        expect.assertions(2);

        writeFileSync(
            join(workspaceRoot, "package.json"),
            JSON.stringify({ name: "root", patchedDependencies: { "lodash@4.17.21": "patches/lodash.patch" } }, undefined, 2),
        );
        mkdirSync(join(workspaceRoot, "patches"), { recursive: true });
        writeFileSync(join(workspaceRoot, "patches", "lodash.patch"), "diff --git a/x b/x\n");

        const result = buildSupplyChainPosture(baseSecurity, { packageManager: "bun", workspaceRoot });

        const patchFinding = result.findings.find((finding) => finding.label.includes("patchedDependencies"));

        expect(patchFinding).toMatchObject({
            label: "patchedDependencies: 1 entry resolved",
            severity: "ok",
        });
        expect(result.status).toBe("ok");
    });

    it("does not emit any patch finding when no patches are configured", () => {
        expect.assertions(1);

        writeFileSync(join(workspaceRoot, "package.json"), JSON.stringify({ name: "root" }, undefined, 2));

        const result = buildSupplyChainPosture(baseSecurity, { packageManager: "bun", workspaceRoot });

        expect(result.findings.some((finding) => finding.label.includes("patchedDependencies"))).toBe(false);
    });

    it("does not emit any patch finding when context is omitted (legacy callers)", () => {
        expect.assertions(1);

        // Some downstream callers (tests, JSON output snapshots) pass
        // only the config. Patch validation must be opt-in via context
        // — silent no-op when workspaceRoot is missing.
        const result = buildSupplyChainPosture(baseSecurity);

        expect(result.findings.some((finding) => finding.label.includes("patchedDependencies"))).toBe(false);
    });

    it("emits a warn finding when leftover syncpack references are detected", () => {
        expect.assertions(3);

        writeFileSync(
            join(workspaceRoot, "package.json"),
            JSON.stringify({ devDependencies: { syncpack: "^12.0.0" }, name: "root", scripts: { check: "syncpack lint" } }, undefined, 2),
        );

        const result = buildSupplyChainPosture(baseSecurity, { packageManager: "bun", workspaceRoot });

        const leftover = result.findings.find((f) => f.label.includes("leftover"));

        expect(leftover).toBeDefined();
        expect(leftover?.severity).toBe("warn");
        expect(leftover?.label).toContain("syncpack");
    });

    it("does not emit a leftover finding for a clean workspace", () => {
        expect.assertions(1);

        writeFileSync(join(workspaceRoot, "package.json"), JSON.stringify({ name: "root" }, undefined, 2));

        const result = buildSupplyChainPosture(baseSecurity, { packageManager: "bun", workspaceRoot });

        expect(result.findings.some((f) => f.label.includes("leftover"))).toBe(false);
    });

    it("emits an ok finding when aube paranoid is enabled", () => {
        expect.assertions(3);

        writeFileSync(join(workspaceRoot, "package.json"), JSON.stringify({ name: "root" }, undefined, 2));
        writeFileSync(join(workspaceRoot, "aube-workspace.yaml"), "paranoid: true\n");

        const result = buildSupplyChainPosture(baseSecurity, { packageManager: "aube", workspaceRoot });

        const paranoid = result.findings.find((f) => f.label.includes("aube paranoid"));

        expect(paranoid).toBeDefined();
        expect(paranoid?.severity).toBe("ok");
        expect(paranoid?.label).toContain("aube-workspace.yaml");
    });

    it("emits warn findings when aube hardening knobs are explicitly relaxed", () => {
        expect.assertions(3);

        writeFileSync(join(workspaceRoot, "package.json"), JSON.stringify({ name: "root" }, undefined, 2));
        writeFileSync(join(workspaceRoot, "aube-workspace.yaml"), "trustPolicy: off\nblockExoticSubdeps: false\nminimumReleaseAge: 0\n");

        const result = buildSupplyChainPosture(baseSecurity, { packageManager: "aube", workspaceRoot });

        expect(result.findings.some((f) => f.label.includes("aube trustPolicy: off") && f.severity === "warn")).toBe(true);
        expect(result.findings.some((f) => f.label.includes("aube blockExoticSubdeps: false") && f.severity === "warn")).toBe(true);
        expect(result.findings.some((f) => f.label.includes("aube minimumReleaseAge: 0") && f.severity === "warn")).toBe(true);
    });

    it("skips aube findings when the package manager is not aube", () => {
        expect.assertions(1);

        writeFileSync(join(workspaceRoot, "package.json"), JSON.stringify({ name: "root" }, undefined, 2));
        writeFileSync(join(workspaceRoot, "aube-workspace.yaml"), "paranoid: true\n");

        const result = buildSupplyChainPosture(baseSecurity, { packageManager: "pnpm", workspaceRoot });

        expect(result.findings.some((f) => f.label.startsWith("aube "))).toBe(false);
    });
});
