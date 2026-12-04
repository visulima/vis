/**
 * Supply-chain hardening posture for `vis doctor`.
 *
 * Renders a static "Supply Chain" section that surfaces the current
 * values of `security.policies.firstSeen`, `security.policies.publisherChange`,
 * `security.blockExoticSubdeps`, and `security.policies.installScripts` from the
 * resolved vis config. Unlike the live "Security" section (vulns,
 * Socket alerts), this is config-only and runs in microseconds — it
 * exists to make the hardening knobs *visible* so users discover them
 * before they need them, rather than only seeing warnings when a
 * setting is misconfigured.
 *
 * Severity mapping:
 *   ok    — setting is configured to a hardened value
 *   warn  — setting is unset or set to a permissive value
 *   error — setting is dangerously misconfigured (rare; e.g.
 *           installScripts.strict on with empty installScripts.allow)
 */

import type { VisConfig } from "../../config/workspace";
import { resolveFirstSeen } from "../../security/first-seen-default";
import { applyAubeParanoidOverrides, readAubeSecurityPosture } from "../../util/aube-config";
import { findPatchIssues, readPatchedDependencies } from "../../util/patched-dependencies";
import { scanMigrationLeftovers } from "../migrate/verify";
import type { SectionStatus, SupplyChainFinding, SupplyChainPosture } from "./sections";

/**
 * Roll a list of findings into a single section status. `error`
 * dominates `warn`, `warn` dominates `ok`. Empty findings list returns
 * `ok` so a doctor run with no security config block doesn't claim
 * findings it didn't compute.
 */
const rollUpStatus = (findings: ReadonlyArray<SupplyChainFinding>): SectionStatus => {
    if (findings.some((f) => f.severity === "error")) {
        return "error";
    }

    if (findings.some((f) => f.severity === "warn")) {
        return "warn";
    }

    return "ok";
};

export interface SupplyChainContext {
    /** Optional — when provided, enables PM-native patch validation. */
    packageManager?: string;
    /** Optional — when provided, enables PM-native patch validation. */
    workspaceRoot?: string;
}

export const buildSupplyChainPosture = (config: VisConfig | undefined, context: SupplyChainContext = {}): SupplyChainPosture => {
    const findings: SupplyChainFinding[] = [];
    // `loadVisConfig` always merges the secure defaults, so `security` is only
    // absent for a config that never went through it; the built-in defaults
    // below still apply in that case.
    const security = config?.security ?? {};
    const firstSeen = resolveFirstSeen(config);
    const publisherChange = security.policies?.publisherChange;
    const installScripts = security.policies?.installScripts;

    // firstSeen — block packages published in the last N minutes. Unset resolves to
    // the 24 h default, which `vis add`, `vis update`, `vis install` and `vis security verify-lockfile` enforce.
    if (firstSeen.minutes === 0) {
        findings.push({
            detail: "New versions can be installed immediately after publishing. Remove the setting to restore the 24 h default, or set a non-zero cooldown.",
            label: "policies.firstSeen.minutes is explicitly 0 (cooldown off)",
            severity: "warn",
        });
    } else if (firstSeen.source === "default") {
        findings.push({
            detail: "Active by default. Opt out with security.policies.firstSeen.minutes: 0, or change the window by setting another number of minutes.",
            label: `policies.firstSeen.minutes: ${String(firstSeen.minutes)} minutes (default)`,
            severity: "ok",
        });
    } else {
        findings.push({
            label: `policies.firstSeen.minutes: ${String(firstSeen.minutes)} minutes`,
            severity: "ok",
        });
    }

    // publisherChange — block when a package's trust level decreases (e.g.
    // OIDC-published → token-published). `no-downgrade` is the built-in default,
    // so an unset mode is on, not a warning.
    if (publisherChange?.mode === "off") {
        findings.push({
            detail: "Packages whose trust level has decreased will not be blocked by `vis security verify-lockfile` or `vis audit`. Remove the setting (or set 'no-downgrade') to restore the default.",
            label: "policies.publisherChange.mode: off",
            severity: "warn",
        });
    } else {
        findings.push({
            detail: "On unless set to 'off' (it is the built-in default). Opt out of the lockfile check with security.policies.publisherChange.mode: 'off'; `vis add` also runs the provenance check, which security.marshalls.provenance.enabled: false turns off.",
            label: "policies.publisherChange.mode: no-downgrade",
            severity: "ok",
        });
    }

    // blockExoticSubdeps — disallow git/tarball URLs in transitive deps.
    if (security.blockExoticSubdeps === undefined || !security.blockExoticSubdeps) {
        findings.push({
            detail: "Transitive dependencies can pull code from git repos or tarball URLs. Set to true to block.",
            label: `blockExoticSubdeps: ${String(security.blockExoticSubdeps ?? false)}`,
            severity: "warn",
        });
    } else {
        findings.push({
            label: "blockExoticSubdeps: true",
            severity: "ok",
        });
    }

    // policies.installScripts.allow — explicit allowlist of packages
    // permitted to run lifecycle scripts. Vis blocks scripts by default;
    // `allow` is the inverse opt-in.
    const allowBuildsCount = installScripts?.allow ? Object.keys(installScripts.allow).length : 0;

    if (allowBuildsCount === 0) {
        findings.push({
            detail: "Lifecycle scripts are blocked by default. List trusted packages here to opt them back in (e.g. esbuild, @prisma/client).",
            label: "policies.installScripts.allow: not configured",
            severity: "warn",
        });
    } else {
        findings.push({
            label: `policies.installScripts.allow: ${String(allowBuildsCount)} ${allowBuildsCount === 1 ? "entry" : "entries"}`,
            severity: "ok",
        });
    }

    // policies.installScripts.strict + empty allow is an active misconfiguration.
    if (installScripts?.strict && allowBuildsCount === 0) {
        findings.push({
            detail: "All dependencies with build scripts will be blocked. Run 'vis approve-builds' to populate the allow list.",
            label: "policies.installScripts.strict is on but allow is empty",
            severity: "error",
        });
    }

    // Leftover migration tool references — when `vis migrate <tool>` was
    // run incompletely, scripts/hooks/configs may still mention the old
    // tool. Surface as `warn` so reviewers can re-run the verify step.
    if (context.workspaceRoot) {
        const leftovers = scanMigrationLeftovers(context.workspaceRoot);

        if (leftovers.length > 0) {
            const toolList = [...new Set(leftovers.map((issue) => issue.tool))].sort((a, b) => a.localeCompare(b)).join(", ");

            findings.push({
                detail: "Run `vis migrate verify` for the full list, then re-run `vis migrate <tool>` to clean up.",
                label: `${String(leftovers.length)} leftover ${leftovers.length === 1 ? "reference" : "references"} to ${toolList}`,
                severity: "warn",
            });
        }
    }

    // Aube security posture — aube has its own knobs (paranoid, trustPolicy,
    // jailBuilds, strictDepBuilds, blockExoticSubdeps, minimumReleaseAge,
    // allowBuilds) that overlap with vis's `security.policies.*`. When aube
    // is the installer, surface aube's effective state next to the vis
    // policies so users see one coherent picture instead of two unrelated
    // sets of toggles. Aube's defaults are *already* hardened
    // (blockExoticSubdeps: true, trustPolicy: no-downgrade,
    // minimumReleaseAge: 1440), so most findings are `ok` — the section
    // becomes a positive confirmation rather than a wall of warnings.
    if (context.workspaceRoot && context.packageManager === "aube") {
        const rawPosture = readAubeSecurityPosture(context.workspaceRoot);
        const posture = applyAubeParanoidOverrides(rawPosture);
        const sourceSuffix = posture.source ? ` (from ${posture.source})` : "";

        if (posture.paranoid === true) {
            findings.push({
                detail: "Forces jailBuilds, trustPolicy=no-downgrade, minimumReleaseAgeStrict, strictStoreIntegrity, and strictDepBuilds on.",
                label: `aube paranoid: true${sourceSuffix}`,
                severity: "ok",
            });
        }

        // trustPolicy — default is "no-downgrade"; only flag the explicit `off`.
        if (posture.trustPolicy === "off") {
            findings.push({
                detail: "Trust downgrades between releases will not be blocked. Set trustPolicy: no-downgrade in aube-workspace.yaml.",
                label: `aube trustPolicy: off${sourceSuffix}`,
                severity: "warn",
            });
        }

        // blockExoticSubdeps — default true; flag only when explicitly disabled.
        if (posture.blockExoticSubdeps === false) {
            findings.push({
                detail: "Transitive deps from git+, file:, and tarball URLs will not be blocked. Re-enable with blockExoticSubdeps: true.",
                label: `aube blockExoticSubdeps: false${sourceSuffix}`,
                severity: "warn",
            });
        }

        // minimumReleaseAge — default 1440 (24h). Flag explicit 0 (disabled).
        if (posture.minimumReleaseAge === 0) {
            findings.push({
                detail: "Newly published versions are not held in a cooling window. Restore with minimumReleaseAge: 1440 (24h) or higher.",
                label: `aube minimumReleaseAge: 0${sourceSuffix}`,
                severity: "warn",
            });
        }

        // jailBuilds — default false today, planned true in v2. `ok` when on.
        if (posture.jailBuilds === true) {
            findings.push({
                label: `aube jailBuilds: true${sourceSuffix}`,
                severity: "ok",
            });
        }

        // strictDepBuilds — default false. `ok` when on.
        if (posture.strictDepBuilds === true) {
            findings.push({
                label: `aube strictDepBuilds: true${sourceSuffix}`,
                severity: "ok",
            });
        }

        // allowBuilds count — informational. Aube blocks lifecycle scripts
        // by default and `allowBuilds` is the opt-in. An empty list isn't
        // a warning here (vis already surfaces installScripts.allow above);
        // surface only the count when it's non-zero.
        if (posture.allowBuildsCount > 0) {
            findings.push({
                label: `aube allowBuilds: ${String(posture.allowBuildsCount)} ${posture.allowBuildsCount === 1 ? "entry" : "entries"}${sourceSuffix}`,
                severity: "ok",
            });
        }
    }

    // patchedDependencies — pnpm/bun ship a patch system whose entries
    // reference `.patch` files relative to the manifest. A missing file
    // makes `install` fail; we surface it as `error` so the next install
    // doesn't blow up unannounced. Skipped silently for npm/yarn.
    if (context.workspaceRoot && context.packageManager) {
        const patchEntries = readPatchedDependencies(context.workspaceRoot, context.packageManager);

        if (patchEntries.length > 0) {
            const issues = findPatchIssues(patchEntries);

            if (issues.length === 0) {
                findings.push({
                    label: `patchedDependencies: ${String(patchEntries.length)} ${patchEntries.length === 1 ? "entry" : "entries"} resolved`,
                    severity: "ok",
                });
            } else {
                for (const issue of issues) {
                    findings.push({
                        detail: `Referenced from ${context.packageManager === "pnpm" ? "pnpm-workspace.yaml" : "package.json"} but the file is not present at ${issue.entry.patchFile}.`,
                        label: `patchedDependencies: missing patch file for ${issue.entry.name}@${issue.entry.version}`,
                        severity: "error",
                    });
                }
            }
        }
    }

    return { findings, status: rollUpStatus(findings) };
};
