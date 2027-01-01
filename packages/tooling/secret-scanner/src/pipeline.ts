/* eslint-disable no-secrets/no-secrets -- Overview comment references the internal stage names verbatim; no actual secrets. */
// Post-scan pipeline: runs after the native detector returns raw findings.
//
//   0. `dropShadowedGenericFindings` — generic-api-key yields to any overlapping finding.
//   1. `applyRuleFilters`     — `rules.include` / `rules.exclude`, folded through per-file `overrides`.
//   2. `applyChecksumFilter`  — drops findings whose CRC-style checksum fails.
//   3. `applyValidation`      — populates `finding.validation` via HTTP / transport validators.
//   4. `applyOnlyVerified`    — keeps only `"verified"` when `config.onlyVerified`.
//   5. `applySuppressions`    — baseline and `.gitleaksignore` suppression.
//
// Findings the native layer already suppressed (allowlist / inline pragma,
// only returned under `reportSuppressed`) go through the same filters but skip
// validation, and come back in `suppressed` instead of `findings`.
//
// Each stage is pure + testable in isolation; `postProcessDetailed` is the orchestrator.
/* eslint-enable no-secrets/no-secrets */

import { resolveBaselineSet } from "./baseline";
import { checkChecksum } from "./checksum";
import { baselineKeys } from "./fingerprint";
import { GitleaksIgnore } from "./gitleaks-ignore";
import { isLockFile, isNotAlphanumericString, isPotentialUuid, isSequentialString } from "./heuristics";
import { overrideMatchPath } from "./ignore-matcher";
import { maskFinding } from "./mask";
import type { PreparedScan, RuleMeta } from "./prepare-scan";
import type { ProfileAccumulator } from "./profile";
import type { Finding, ScanOptions, SuppressedFinding, SuppressionReason } from "./types";
import { PerHostLimiter, validateFinding } from "./validator";

const VALIDATOR_CONCURRENCY = 8;

/**
 * Drop findings the heuristic false-positive suite flags (detect-secrets
 * parity). Each heuristic is individually toggleable via
 * `config.heuristics.*`; all default to `true`. Runs *before* checksum /
 * validation so the cheap filters short-circuit the expensive stages.
 *
 * Heuristics:
 * - `lockFile` — skip findings in Cargo.lock / yarn.lock / …
 * - `sequentialString` — skip `abcdefgh`, `12345678`, `AAAAAAAA`
 * - `potentialUuid` — skip standard UUID-shaped secrets
 * - `notAlphanumericString` — skip `*****` / `------` / `//////`
 */
const applyHeuristicFilters = <F extends Finding>(findings: F[], options: ScanOptions | undefined): F[] => {
    const heuristics = options?.config?.heuristics;
    const skipLockFile = heuristics?.lockFile !== false;
    // The content-shape heuristics judge `finding.secret`.
    const skipSequential = heuristics?.sequentialString !== false;
    const skipUuid = heuristics?.potentialUuid !== false;
    const skipNonAlnum = heuristics?.notAlphanumericString !== false;

    if (!skipLockFile && !skipSequential && !skipUuid && !skipNonAlnum) {
        return findings;
    }

    return findings.filter((finding) => {
        // Exposure-tagged rules are about file/path leakage, not the shape of
        // a captured secret. Heuristics designed to filter content-shape FPs
        // would silently drop legitimate exposure findings — e.g. the
        // `lockFile` heuristic would suppress `exposed-lockfile-in-build-output`
        // because `package-lock.json` is in the lock-file basename set.
        const isExposureFinding = finding.tags.includes("exposure");

        if (!isExposureFinding && skipLockFile && isLockFile(finding.file)) {
            return false;
        }

        if (skipSequential && isSequentialString(finding.secret)) {
            return false;
        }

        if (skipUuid && isPotentialUuid(finding.secret)) {
            return false;
        }

        if (skipNonAlnum && isNotAlphanumericString(finding.secret)) {
            return false;
        }

        return true;
    });
};

const GENERIC_RULE_ID = "generic-api-key";

const comparePosition = (lineA: number, columnA: number, lineB: number, columnB: number): number => lineA - lineB || columnA - columnB;

const overlaps = (a: Finding, b: Finding): boolean =>
    comparePosition(a.startLine, a.startColumn, b.endLine, b.endColumn) < 0 && comparePosition(b.startLine, b.startColumn, a.endLine, a.endColumn) < 0;

/**
 * Drop the `generic-api-key` findings among `findings` that one of `shadowers`
 * (any non-generic finding) overlaps.
 */
const dropShadowedBy = <F extends Finding>(findings: F[], shadowers: ReadonlyArray<Finding>): F[] => {
    const othersByFile = new Map<string, Finding[]>();

    for (const finding of shadowers) {
        if (finding.ruleId !== GENERIC_RULE_ID) {
            othersByFile.set(finding.file, [...(othersByFile.get(finding.file) ?? []), finding]);
        }
    }

    if (othersByFile.size === 0) {
        return findings;
    }

    // A satisfied composite generic finding (`requiredFindings`) stays: its dependency
    // often overlaps it by design.
    const isShadowed = (finding: Finding): boolean =>
        finding.requiredFindings === undefined && (othersByFile.get(finding.file) ?? []).some((other) => overlaps(finding, other));

    return findings.filter((finding) => finding.ruleId !== GENERIC_RULE_ID || !isShadowed(finding));
};

type RulePredicate = (ruleId: string) => boolean;

/** Predicate for an include/exclude pair, or `undefined` when both are empty (nothing to filter). */
const ruleFilter = (includeIds: string[] | undefined, excludeIds: string[] | undefined): RulePredicate | undefined => {
    const include = includeIds && includeIds.length > 0 ? new Set(includeIds) : undefined;
    const exclude = excludeIds && excludeIds.length > 0 ? new Set(excludeIds) : undefined;

    if (!include && !exclude) {
        return undefined;
    }

    return (ruleId) => (include === undefined || include.has(ruleId)) && !exclude?.has(ruleId);
};

/** What applies to one file: its rule predicate and the opt-in rules a matching override turned on. */
interface FileRules {
    enabled: Set<string>;
    keep: RulePredicate | undefined;
}

/**
 * Fold the global `rules` filter through every override matching `file`, in
 * listed order. An override's `include` replaces the effective allowlist (and
 * clears earlier exclusions, so it can re-enable a globally excluded rule);
 * `exclude` adds to the denylist.
 */
const rulesForFile = (prepared: PreparedScan, finding: Finding, bases: ReadonlyArray<string>, root: string): FileRules => {
    const path = overrideMatchPath(finding.file, bases, root, finding.root);
    const enabled = new Set<string>();
    let include = prepared.includeIds;
    let exclude = prepared.excludeIds;

    for (const override of prepared.overrides ?? []) {
        if (!override.matcher.ignores(path)) {
            continue;
        }

        for (const id of override.enables) {
            enabled.add(id);
        }

        if (override.includeIds !== undefined) {
            include = override.includeIds;
            exclude = [];
        }

        if (override.excludeIds !== undefined) {
            exclude = [...(exclude ?? []), ...override.excludeIds];
        }
    }

    return { enabled, keep: ruleFilter(include, exclude) };
};

/**
 * The single rule-filter stage: global `rules.include` / `rules.exclude`, then
 * the per-file `overrides`. `deferred` names override-only rules whose per-file gate a later pass applies. The native scan compiles opt-in rules once for the
 * whole scan, so findings of a rule that only overrides enabled are dropped in
 * files that no enabling override matches.
 */
const NO_RULES: ReadonlySet<string> = new Set();

const applyRuleFilters = <F extends Finding>(
    findings: F[],
    prepared: PreparedScan,
    options: ScanOptions | undefined,
    bases: ReadonlyArray<string>,
    deferred: ReadonlySet<string> = NO_RULES,
): F[] => {
    if (prepared.overrides === undefined || prepared.overrides.length === 0) {
        const keep = ruleFilter(prepared.includeIds, prepared.excludeIds);

        return keep === undefined ? findings : findings.filter((finding) => keep(finding.ruleId));
    }

    const root = options?.overridesRoot ?? process.cwd();
    const perFile = new Map<string, FileRules>();

    return findings.filter((finding) => {
        const key = `${finding.root ?? ""}\0${finding.file}`;
        let rules = perFile.get(key);

        if (rules === undefined) {
            rules = rulesForFile(prepared, finding, bases, root);
            perFile.set(key, rules);
        }

        if (prepared.overrideOnlyOptIn.has(finding.ruleId) && !rules.enabled.has(finding.ruleId) && !deferred.has(finding.ruleId)) {
            return false;
        }

        return rules.keep?.(finding.ruleId) ?? true;
    });
};

/**
 * Drop findings whose embedded checksum doesn't match the expected template.
 * Runs before the HTTP validator so findings that fail the detection-time
 * precision gate never hit the network. A `null` verdict from `checkChecksum`
 * means we couldn't evaluate the template — those findings stay (conservative),
 * mirroring Kingfisher's `skip_if_missing: true` default.
 */
const applyChecksumFilter = <F extends Finding>(findings: F[], ruleMeta: Map<string, RuleMeta>): F[] => {
    if (ruleMeta.size === 0) {
        return findings;
    }

    return findings.filter((finding) => {
        const meta = ruleMeta.get(finding.ruleId);

        if (!meta?.checksum || !meta.pattern) {
            return true;
        }

        const verdict = checkChecksum(finding.match, meta.pattern, meta.checksum);

        return verdict !== false;
    });
};

interface ValidationContext {
    allowedHosts?: ReadonlySet<string>;
    findingsByFileAndRule: Map<string, Finding>;
    perHostLimiter: PerHostLimiter;
    ruleMeta: Map<string, RuleMeta>;
    signal?: AbortSignal;
}

/**
 * Resolve one finding's validation status. Split out so the worker-pool
 * pattern in `applyValidation` stays flat and cancellation-friendly.
 */
const resolveOneValidation = async (finding: Finding, context: ValidationContext): Promise<Finding> => {
    const { allowedHosts, findingsByFileAndRule, perHostLimiter, ruleMeta, signal } = context;
    const meta = ruleMeta.get(finding.ruleId);
    const validationBlock = meta?.validation;

    if (validationBlock === undefined) {
        return { ...finding, validation: "skipped" as const };
    }

    const extras: Record<string, string> = {};

    for (const dep of meta?.dependsOnRule ?? []) {
        const depFinding = findingsByFileAndRule.get(`${finding.file}\0${dep.ruleId}`);

        if (!depFinding) {
            // Required dependency absent — Kingfisher treats this as a
            // non-validatable case; we skip rather than fire a half-formed
            // request.
            return { ...finding, validation: "skipped" as const };
        }

        extras[dep.variable] = depFinding.secret;
    }

    const status = await validateFinding(validationBlock, finding.secret, { allowedHosts, extraVariables: extras, perHostLimiter, signal });

    return { ...finding, validation: status };
};

/**
 * Populate `finding.validation` for every finding whose rule has an HTTP
 * (or registered transport) validation block. Bounded concurrency keeps
 * well-intentioned scans from tripping rate limits on a single provider.
 *
 * Runs after `applyRuleFilters` (so excluded rules never hit the network) and
 * before `applySuppressions` (so suppressed findings are still validated —
 * baseline is a user-facing filter, not something the validator consults).
 */
const applyValidation = async (findings: Finding[], options: ScanOptions | undefined, ruleMeta: Map<string, RuleMeta>): Promise<Finding[]> => {
    if (options?.config?.validate !== true || findings.length === 0) {
        return findings;
    }

    // Pre-partition: findings whose rule has no validation block can never be
    // verified, so mark them `"skipped"` here and keep them out of the worker
    // pool entirely. In the common case (most rules ship no validator) this
    // avoids both the pool round-trip and the per-finding clone for the
    // majority. `validatable` keeps original indices so the result order is
    // preserved.
    const results: Finding[] = Array.from({ length: findings.length });
    const validatableIndices: number[] = [];

    for (const [index, finding] of findings.entries()) {
        if (ruleMeta.get(finding.ruleId)?.validation === undefined) {
            results[index] = { ...finding, validation: "skipped" as const };
        } else {
            validatableIndices.push(index);
        }
    }

    if (validatableIndices.length === 0) {
        return results;
    }

    // Index findings by `(file, ruleId)` so we can resolve `depends_on_rule`
    // against other findings in the *same file* without N² scans. Kingfisher's
    // dep semantics are "any match of rule X in this file" → pick the first
    // (findings are already sorted by file+offset upstream).
    const findingsByFileAndRule = new Map<string, Finding>();

    for (const finding of findings) {
        const key = `${finding.file}\0${finding.ruleId}`;

        if (!findingsByFileAndRule.has(key)) {
            findingsByFileAndRule.set(key, finding);
        }
    }

    const allowedHostsList = options?.config?.validateAllowedHosts;
    const context: ValidationContext = {
        allowedHosts: allowedHostsList === undefined ? undefined : new Set(allowedHostsList.map((host) => host.toLowerCase())),
        findingsByFileAndRule,
        perHostLimiter: new PerHostLimiter(),
        ruleMeta,
        signal: options?.signal,
    };
    let cursor = 0;

    // Worker-pool pattern. Spawning `VALIDATOR_CONCURRENCY` workers that pull
    // from a shared cursor caps live promise chains at the pool size — with
    // `findings.map(async ...)` we'd materialise N continuations up-front
    // before the limiter gated any of them.
    const workerCount = Math.min(VALIDATOR_CONCURRENCY, validatableIndices.length);
    const workers = Array.from({ length: workerCount }, async () => {
        for (;;) {
            const slot = cursor;

            cursor += 1;

            if (slot >= validatableIndices.length) {
                return;
            }

            const index = validatableIndices[slot] as number;

            // eslint-disable-next-line no-await-in-loop -- Sequential by design: a worker processes one finding at a time so concurrency stays bounded by the pool size.
            results[index] = await resolveOneValidation(findings[index] as Finding, context);
        }
    });

    await Promise.all(workers);

    return results;
};

let warnedOnlyVerifiedWithoutValidate = false;

const applyOnlyVerified = (findings: Finding[], options: ScanOptions | undefined): Finding[] => {
    if (options?.config?.onlyVerified !== true) {
        return findings;
    }

    // Footgun guard: with `validate: false` the scanner never populates
    // `validation`, so `onlyVerified` drops every finding and the user sees an
    // empty result with no signal. Warn once, *then* filter — a caller that
    // pre-populates `validation` externally (e.g. a cached validation layer in
    // CI) is a legitimate use, so we still apply the filter.
    if (options?.config?.validate !== true && findings.length > 0) {
        const allUnvalidated = findings.every((finding) => finding.validation === undefined);

        if (allUnvalidated && !warnedOnlyVerifiedWithoutValidate) {
            warnedOnlyVerifiedWithoutValidate = true;

            // eslint-disable-next-line no-console -- Diagnostic output; stderr is the intended channel for library warnings.
            console.error(
                "secret-scanner: `config.onlyVerified: true` with `config.validate: false` and no pre-populated `validation` fields will drop every finding. Set `config.validate: true` or seed `finding.validation` before calling.",
            );
        }
    }

    return findings.filter((finding) => finding.validation === "verified");
};

/** Test-only: reset the once-per-process warning gate. */
export const resetPipelineWarningsForTests = (): void => {
    warnedOnlyVerifiedWithoutValidate = false;
};

/** The per-finding filters that run before validation: rule include/exclude, heuristics, checksum. */
const preValidation = <F extends Finding>(
    findings: F[],
    prepared: PreparedScan,
    options: ScanOptions | undefined,
    bases: ReadonlyArray<string>,
    forValidation = false,
): F[] => {
    // A dependency that only an override enables still has to reach validation in the files the override skips.
    const filtered = applyRuleFilters(findings, prepared, options, bases, forValidation ? prepared.overrideCompanions : NO_RULES);
    const heuristicsFiltered = applyHeuristicFilters(filtered, options);

    return applyChecksumFilter(heuristicsFiltered, prepared.ruleMeta);
};

/** Drop the findings of companion rules: they exist to feed validation and are never reported. */
const withoutCompanions = <F extends Finding>(findings: F[], prepared: PreparedScan): F[] => {
    const { companionOnly } = prepared;

    if (companionOnly.size === 0) {
        return findings;
    }

    return findings
        .filter((finding) => !companionOnly.has(finding.ruleId))
        .map((finding) =>
            (finding.alternateMatches.some((id) => companionOnly.has(id)) ? { ...finding, alternateMatches: finding.alternateMatches.filter((id) => !companionOnly.has(id)) } : finding),
        );
};

/**
 * What a validated scan reports: the findings that reached validation, minus the companions and minus the
 * override-only dependencies in the files no override enables them for.
 */
const reportedAfterValidation = <F extends Finding>(findings: F[], prepared: PreparedScan, options: ScanOptions | undefined, bases: ReadonlyArray<string>): F[] =>
    withoutCompanions(prepared.overrideCompanions.size === 0 ? findings : applyRuleFilters(findings, prepared, options, bases), prepared);

/**
 * Gitleaks parity (`detect.filter`): the catch-all `generic-api-key` rule only
 * reports text no other rule matched. `token = "ghp_…"` is a `github-pat`
 * finding, not also a generic one. The native span dedup only collapses
 * identical spans, and the generic match also covers the variable name, so the
 * two never share a span.
 *
 * Only a finding the scan would report shadows: one that survives the rule
 * filter, heuristics and checksum, so excluding `github-pat` brings the
 * generic finding back. Active findings shadow active generic ones only, so
 * turning on `reportSuppressed` never changes `findings`; a suppressed generic
 * finding is dropped when any finding overlaps it.
 */
export const dropShadowedGenericFindings = (
    report: ProcessedFindings,
    prepared: PreparedScan,
    options: ScanOptions | undefined,
    bases: ReadonlyArray<string>,
): ProcessedFindings => {
    // A companion rule is never reported, so it cannot hide a generic finding either.
    const activeShadowers = preValidation(withoutCompanions(report.findings, prepared), prepared, options, bases);

    return {
        findings: dropShadowedBy(report.findings, activeShadowers),
        suppressed: dropShadowedBy(report.suppressed, [...activeShadowers, ...preValidation(report.suppressed, prepared, options, bases)]),
    };
};

/**
 * Per-scan suppression state. Build it once per scan (not per file / blob):
 * the `.gitleaksignore` matcher records which entries were used.
 */
export interface SuppressionContext {
    baseline: ReadonlySet<string>;
    /** Directories a relative `finding.file` may be relative to. */
    bases: ReadonlyArray<string>;
    ignore?: GitleaksIgnore;

    /**
     * Commit allowlist of a git history scan (`allowlists[].commits`): true
     * when the finding's rule is allowlisted for its commit. Checked before
     * any other suppression, and before validation.
     */
    isCommitAllowlisted?: (finding: Finding & { commit?: { sha: string } }) => boolean;
    /** Reported findings are masked unless `redact: false`; the baseline matches against the reported form. */
    redact: boolean;
}

export const createSuppressionContext = async (options: ScanOptions | undefined, bases: ReadonlyArray<string>): Promise<SuppressionContext> => {
    const ignorePath = options?.gitleaksIgnore;
    const ignore = typeof ignorePath === "string" && ignorePath !== "" ? GitleaksIgnore.load(ignorePath) : undefined;

    return {
        baseline: await resolveBaselineSet(options?.baseline),
        bases,
        ignore,
        redact: options?.redact !== false,
    };
};

/**
 * First suppressor for a finding, or `undefined`. Every `.gitleaksignore`
 * entry that matches is marked used, even when the baseline wins, so an
 * entry shadowed by the baseline isn't reported as stale.
 *
 * `.gitleaksignore` secret entries match the real secret. Baselines are matched
 * against both the real finding and its masked form, so real-value baselines
 * and baselines captured from redacted output both suppress, whatever `redact`
 * says about what is reported.
 */
const suppressionFor = (
    finding: Finding,
    masked: Finding,
    context: SuppressionContext,
): { entry?: SuppressedFinding["suppressedByEntry"]; reason: SuppressionReason } | undefined => {
    if (context.ignore?.isIgnoreFile(finding, context.bases)) {
        return { reason: "gitleaksignore" };
    }

    const entry = context.ignore?.match(finding, context.bases);

    if (context.baseline.size > 0 && [...baselineKeys(finding), ...baselineKeys(masked)].some((key) => context.baseline.has(key))) {
        return { reason: "baseline" };
    }

    return entry === undefined ? undefined : { entry, reason: "gitleaksignore" };
};

const toSuppressed = <F extends Finding>(finding: F, reason: SuppressionReason, entry?: SuppressedFinding["suppressedByEntry"]): SuppressedFinding<F> => {
    const suppressed = { ...finding, suppressedBy: reason } as SuppressedFinding<F>;

    if (entry !== undefined) {
        suppressed.suppressedByEntry = entry;
    }

    return suppressed;
};

/** Output of {@link postProcessDetailed}. */
export interface ProcessedFindings {
    findings: Finding[];
    /** Empty unless `options.reportSuppressed`. */
    suppressed: SuppressedFinding[];
}

/** Milliseconds since this call, or a constant 0 without a profiler so an unprofiled scan reads no clock. */
const stopwatch = (profiler: ProfileAccumulator | undefined): (() => number) => {
    if (profiler === undefined) {
        return () => 0;
    }

    const started = performance.now();

    return () => performance.now() - started;
};

/** Report the pipeline's wall clock, with validation (when it ran) as its own phase. */
const recordPhases = (profiler: ProfileAccumulator | undefined, validated: boolean, totalMs: number, validationMs: number): void => {
    profiler?.addPhase("postprocess", totalMs - validationMs);

    if (validated) {
        profiler?.addPhase("validate", validationMs);
    }
};

/**
 * Shared post-processing pipeline for every scan variant. Takes the native
 * report (active findings, plus the allowlisted / inline-allowed ones under
 * `reportSuppressed`) and the prepared-scan bundle, and returns the findings
 * to report and (with `reportSuppressed`) the ones that were suppressed.
 */
export const postProcessDetailed = async (
    report: ProcessedFindings,
    prepared: PreparedScan,
    options: ScanOptions | undefined,
    suppression: SuppressionContext,
    profiler?: ProfileAccumulator,
): Promise<ProcessedFindings> => {
    const elapsed = stopwatch(profiler);
    const { findings: shadowFree, suppressed: suppressedShadowFree } = dropShadowedGenericFindings(report, prepared, options, suppression.bases);
    // Commit-allowlisted findings are suppressed first, like the native
    // allowlist: they skip validation and join the native suppressed ones.
    const active: Finding[] = [];
    const preSuppressed: SuppressedFinding[] = [...suppressedShadowFree];

    for (const finding of shadowFree) {
        if (suppression.isCommitAllowlisted?.(finding) === true) {
            preSuppressed.push(toSuppressed(finding, "allowlist"));
        } else {
            active.push(finding);
        }
    }

    const checked = preValidation(active, prepared, options, suppression.bases, true);
    const validationElapsed = stopwatch(profiler);
    const validated = reportedAfterValidation(await applyValidation(checked, options, prepared.ruleMeta), prepared, options, suppression.bases);
    const validationMs = validationElapsed();
    const verifiedOnly = applyOnlyVerified(validated, options);
    // The single masking point for `redact`: the native scan returns real values.
    const findings: Finding[] = [];
    const suppressed: SuppressedFinding[] = [];

    for (const finding of verifiedOnly) {
        const masked = maskFinding(finding);
        const shown = suppression.redact ? masked : finding;
        const hit = suppressionFor(finding, masked, suppression);

        if (hit === undefined) {
            findings.push(shown);
        } else {
            suppressed.push(toSuppressed(shown, hit.reason, hit.entry));
        }
    }

    for (const finding of withoutCompanions(preValidation(preSuppressed, prepared, options, suppression.bases), prepared)) {
        // Mark matching ignore entries used; the allowlist reason wins.
        suppression.ignore?.match(finding, suppression.bases);

        suppressed.push(suppression.redact ? maskFinding(finding) : finding);
    }

    recordPhases(profiler, options?.config?.validate === true, elapsed(), validationMs);

    return { findings, suppressed: options?.reportSuppressed === true ? suppressed : [] };
};
