/**
 * Lockfile check that `vis install` runs around the package manager.
 *
 * Only pnpm re-reads a locked version's publish date against its own cooldown
 * on every install, and none of the managers blocks a provenance downgrade by
 * default. npm, yarn, bun and aube install whatever an existing lockfile
 * names, so a version published minutes ago, or one that lost the provenance
 * an earlier release carried, reaches `node_modules` even when the resolution
 * step would have refused it. This module evaluates the two lockfile policies
 * (`firstSeen` and `publisherChange`, the ones `vis security verify-lockfile`
 * runs) over the locked closure.
 *
 * Two things keep it cheap enough to run on every install:
 *
 * - entries that already passed under the same policy settings, in the same
 *   workspace and registry configuration, are recorded in
 *   `~/.vis/cache/lockfile-verified/&lt;policy key>.json`, so a repeat run (or a
 *   lockfile that gained a few entries) only asks the registry about the new
 *   ones. A pass stays valid: a version only gets older, and the versions
 *   published before it do not change;
 * - a package without a packument in the registry (a private or non-registry
 *   source) is not a finding, as in `vis security verify-lockfile`, and is not
 *   put on record either, so it is asked again on the next run.
 *
 * Skipped, without a message, when `--offline` is set, when a policy is turned
 * off (`firstSeen.minutes: 0`, `publisherChange.mode: "off"`), or for one run
 * by `MARSHALL_DISABLE_MIN_RELEASE_AGE` (the cooldown) and
 * `MARSHALL_DISABLE_PROVENANCE` (the trust policy).
 */

import { createHash } from "node:crypto";
import { writeFileSync } from "node:fs";

import { ensureDirSync, isAccessibleSync, readFileSync, readJsonSync } from "@visulima/fs";
import { join } from "@visulima/path";

import type { PolicyName, VisConfig } from "../config/types";
import { getVisCacheDir } from "../util/vis-paths";
import { lockedPackages, resolveLockfile } from "./dependency-scan";
import { resolveFirstSeen } from "./first-seen-default";
import { DEFAULT_MARSHALL_CONCURRENCY, mapWithConcurrency } from "./marshalls/concurrency";
import type { Packument } from "./marshalls/packument";
import { getPackument } from "./marshalls/packument";
import { isMarshallDisabled } from "./marshalls/registry";
import type { PolicyDecision } from "./policies";
import { evaluatePolicies } from "./policies";

export interface InstallVerificationOptions {
    offline: boolean;
    /** The manager that wrote the lockfile (the lockfile decides which file is read). */
    packageManager: string;
    visConfig: VisConfig;
    workspaceRoot: string;
}

export interface InstallVerificationResult {
    /** Locked versions a policy rejects and no accepted risk covers. */
    blocked: PolicyDecision[];

    /** Entries that were asked about the registry this run (the rest were already on record). */
    checked: number;

    /** Policies that could not run (a registry failure), with the reason. Their entries are not on record. */
    failed: { policy: string; reason: string }[];

    /** Policies that ran. Empty when the check was skipped. */
    policies: PolicyName[];
}

const SKIPPED: InstallVerificationResult = { blocked: [], checked: 0, failed: [], policies: [] };

/** `ignoreAfter` of the built-in `publisherChange` default (`SECURITY_DEFAULTS` in `src/config/config.ts`), in minutes. */
const DEFAULT_TRUST_IGNORE_AFTER = 43_200;

/**
 * A loaded config already carries the `publisherChange` default. Outside a
 * workspace root no config is loaded at all, so an unset mode is filled in the
 * same way: `no-downgrade` is on unless the config says `off`.
 */
const withTrustDefault = (config: VisConfig): VisConfig => {
    const publisherChange = config.security?.policies?.publisherChange;

    if (publisherChange?.mode !== undefined) {
        return config;
    }

    return {
        ...config,
        security: { ...config.security, policies: { ...config.security?.policies, publisherChange: { ignoreAfter: DEFAULT_TRUST_IGNORE_AFTER, ...publisherChange, mode: "no-downgrade" } } },
    };
};

const enabledPolicies = (config: VisConfig, workspaceRoot: string, packageManager: string): PolicyName[] => {
    const policies: PolicyName[] = [];

    if (!isMarshallDisabled("minReleaseAge") && resolveFirstSeen(config, { packageManager, workspaceRoot }).minutes > 0) {
        policies.push("firstSeen");
    }

    if (!isMarshallDisabled("provenance") && config.security?.policies?.publisherChange?.mode === "no-downgrade") {
        policies.push("publisherChange");
    }

    return policies;
};

/**
 * What a pass depends on: the policies that ran, every setting they read, and where the answers came from. The
 * workspace and its `.npmrc` (registry, scopes) are part of it, so a record made against one registry never
 * excuses an entry in a project that reads another.
 */
const policyKey = (policies: PolicyName[], config: VisConfig, workspaceRoot: string, packageManager: string): string => {
    const { exclude, minutes } = resolveFirstSeen(config, { packageManager, workspaceRoot });
    const { exclude: trustExclude, ignoreAfter } = config.security?.policies?.publisherChange ?? {};
    const npmrcPath = join(workspaceRoot, ".npmrc");
    const npmrc = isAccessibleSync(npmrcPath) ? createHash("sha256").update(readFileSync(npmrcPath)).digest("hex") : undefined;

    return createHash("sha256")
        .update(JSON.stringify({ exclude, ignoreAfter, minutes, npmrc, policies, trustExclude, workspaceRoot }))
        .digest("hex")
        .slice(0, 24);
};

const ledgerPath = (key: string): string => join(getVisCacheDir(), "lockfile-verified", `${key}.json`);

const readLedger = (key: string): Set<string> => {
    const path = ledgerPath(key);

    if (!isAccessibleSync(path)) {
        return new Set();
    }

    try {
        const { entries } = (readJsonSync(path) as unknown as { entries?: unknown });

        return new Set(Array.isArray(entries) ? entries.filter((entry): entry is string => typeof entry === "string") : []);
    } catch {
        return new Set();
    }
};

const writeLedger = (key: string, entries: Set<string>): void => {
    try {
        ensureDirSync(join(getVisCacheDir(), "lockfile-verified"));
        writeFileSync(ledgerPath(key), JSON.stringify({ entries: [...entries].toSorted() }), "utf8");
    } catch {
        // A cache that cannot be written only costs the next run a lookup.
    }
};

/** Whether the packument holds what the policies read for `version`: its entry and a publish time. */
const isJudged = (packument: Packument | undefined, version: string): boolean =>
    packument?.versions[version] !== undefined && Number.isFinite(Date.parse(packument.time?.[version] ?? ""));

/** The lockfile's content hash, or `undefined` when there is no lockfile vis reads. */
export const lockfileFingerprint = (workspaceRoot: string, packageManager: string): string | undefined => {
    const lockInfo = resolveLockfile(workspaceRoot, packageManager);

    if (!lockInfo) {
        return undefined;
    }

    const path = join(workspaceRoot, lockInfo.file);

    if (!isAccessibleSync(path)) {
        return undefined;
    }

    try {
        return createHash("sha256").update(readFileSync(path)).digest("hex");
    } catch {
        return undefined;
    }
};

const OPT_OUT: Partial<Record<PolicyName, string>> = {
    firstSeen: "security.policies.firstSeen.minutes (0 turns the cooldown off), security.policies.firstSeen.exclude for one package, or MARSHALL_DISABLE_MIN_RELEASE_AGE=1 for one run",
    publisherChange: "security.policies.publisherChange.mode: \"off\", security.policies.publisherChange.exclude for one package, or MARSHALL_DISABLE_PROVENANCE=1 for one run",
};

/** The lines `vis install` prints when the lockfile is rejected: the headline, one line per version, and the settings that change it. */
export const formatInstallVerificationFailure = (result: InstallVerificationResult, when: "after" | "before"): string[] => {
    const blockedPolicies = [...new Set(result.blocked.map((decision) => decision.policy))];
    const next = when === "before" ? "Nothing was installed." : "The packages are already in node_modules.";

    return [
        `✗ Lockfile failed supply-chain policy check (${String(result.blocked.length)} of ${String(result.checked)} entries checked). ${next}`,
        ...result.blocked.map((decision) => `  [${decision.policy}] ${decision.reason}`),
        ...blockedPolicies.map((policy) => `  To change the ${policy} check set ${OPT_OUT[policy] ?? policy}.`),
        "  Inspect recent changes to the lockfile before trusting it, or run `vis security verify-lockfile` to see the same check on its own.",
    ];
};

export const verifyInstallLockfile = async (options: InstallVerificationOptions): Promise<InstallVerificationResult> => {
    const { offline, packageManager, workspaceRoot } = options;
    const visConfig = withTrustDefault(options.visConfig);

    if (offline) {
        return SKIPPED;
    }

    const policies = enabledPolicies(visConfig, workspaceRoot, packageManager);

    if (policies.length === 0 || lockfileFingerprint(workspaceRoot, packageManager) === undefined) {
        return SKIPPED;
    }

    const key = policyKey(policies, visConfig, workspaceRoot, packageManager);
    const verified = readLedger(key);
    const pending = lockedPackages(workspaceRoot, packageManager, { includeDev: true }).filter((entry) => !verified.has(`${entry.name}@${entry.version}`));

    if (pending.length === 0) {
        return { ...SKIPPED, policies };
    }

    const decisions = await evaluatePolicies({ offline: false, packageManager, packages: pending, workspaceRoot }, "install", {
        enabledPolicies: new Set(policies),
        visConfig,
    });
    const failed = decisions.filter((decision) => decision.severity === "info" && decision.packageName === "*").map((decision) => {
        return { policy: decision.policy, reason: decision.reason };
    });

    // Only a run in which every policy answered says anything about the entries it did not flag, and only for an
    // entry whose packument names the locked version with a publish time: a package the registry does not know, or a
    // cached packument that predates the version, gives both policies nothing to judge and is asked again next time.
    if (failed.length === 0) {
        const flagged = new Set(decisions.map((decision) => `${decision.packageName}@${decision.version}`));
        const unflagged = pending.filter((entry) => !flagged.has(`${entry.name}@${entry.version}`));
        const confirmed = await mapWithConcurrency(unflagged, DEFAULT_MARSHALL_CONCURRENCY, async (entry) => {
            const packument = await getPackument(entry.name, { offline: true, workspaceRoot });

            return isJudged(packument, entry.version) ? `${entry.name}@${entry.version}` : undefined;
        });

        writeLedger(key, new Set([...verified, ...confirmed.filter((id): id is string => id !== undefined)]));
    }

    return {
        blocked: decisions.filter((decision) => decision.severity === "block" && decision.acceptedRisk === undefined),
        checked: pending.length,
        failed,
        policies,
    };
};
