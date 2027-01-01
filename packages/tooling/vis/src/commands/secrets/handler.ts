import type { CommandExecute, Toolbox } from "@visulima/cerebro";
import { dim, yellow } from "@visulima/colorize";
import { isAccessibleSync } from "@visulima/fs";
import { isAbsolute, join, relative, resolve } from "@visulima/path";
import type { Finding, RuleInfo, ScanOptions } from "@visulima/secret-scanner";
import {
    DEFAULT_MAX_FILE_SIZE,
    inspectRuleset,
    isPathExcluded,
    listRequiredValidators,
    listRules,
    maskFinding,
    scan,
    scanDetailed,
    scanFilesDetailed,
    scanGitHistoryDetailed,
    scanGitStaged,
    scanStringDetailed,
} from "@visulima/secret-scanner";

import { VisUserError } from "../../errors/vis-user-error";
import { pail } from "../../io/logger";
import { createSpinner } from "../../io/spinner";
import { diffBaseline, rebaseBaseline, rebaseFile, rebaseFinding, rebaseProfile, writeBaseline } from "../../secrets/baseline";
import { fixSecrets } from "../../secrets/fix";
import { filesSince, hasGit } from "../../secrets/git";
import { parseReportTargets } from "../../secrets/report";
import type { StagedMergeScope } from "../../secrets/staged-scope";
import { getStagedMergeScope, isMergeOwnFile } from "../../secrets/staged-scope";
import { mergeIncomingNotice } from "../../staged/git/diff";
import { assertNoUnknownFlags } from "../../task/unknown-flags";
import { pathExists } from "../../util/toolbox-fs";
import type { SecretsFlags, VisSecretsConfig } from "./flags";
import {
    assertArchiveFlags,
    assertDryRunFlags,
    assertFixFlags,
    assertHistoryFlags,
    assertReportingFlags,
    partialScanReasons,
    resolveScanOptions,
    stdinFilename,
    toArray,
    validateFormat,
} from "./flags";
import type { SecretsOptions } from "./index";
import { secretsOptionDefinitions } from "./index";
import type { ScanOutcome } from "./report";
import { applyDiagnosticGates, emitReports, emptyProfile, GITLEAKS_IGNORE, printBaselineDiff, printDiagnostics, printFixResult, printProfile, status } from "./report";

const DEFAULT_BASELINE = ".secrets-baseline.json";

const printListRules = async (scanOptions: ScanOptions, useColor: boolean): Promise<void> => {
    const rules: RuleInfo[] = await listRules(scanOptions);

    process.stdout.write(`${String(rules.length)} rules loaded\n\n`);

    for (const rule of rules) {
        const id = useColor ? yellow(rule.id) : rule.id;
        const tags = rule.tags.length > 0 ? ` ${useColor ? dim(`[${rule.tags.join(", ")}]`) : `[${rule.tags.join(", ")}]`}` : "";

        process.stdout.write(`${id}${tags}\n  ${rule.description}\n`);

        if (rule.keywords.length > 0) {
            const kw = `keywords: ${rule.keywords.slice(0, 6).join(", ")}${rule.keywords.length > 6 ? ", ..." : ""}`;

            process.stdout.write(`  ${useColor ? dim(kw) : kw}\n`);
        }

        process.stdout.write("\n");
    }
};

const printListValidators = async (scanOptions: ScanOptions, useColor: boolean): Promise<void> => {
    const report = await listRequiredValidators(scanOptions);

    if (report.length === 0) {
        process.stdout.write(
            useColor ? `${dim("No non-HTTP validators required by the current ruleset.")}\n` : "No non-HTTP validators required by the current ruleset.\n",
        );

        return;
    }

    process.stdout.write(`${String(report.length)} non-HTTP validator type(s) referenced by the current ruleset:\n\n`);

    for (const entry of report) {
        const title = useColor ? yellow(entry.displayName) : entry.displayName;
        const typeLabel = `(${entry.type}, ${String(entry.ruleCount)} rule${entry.ruleCount === 1 ? "" : "s"})`;

        process.stdout.write(`${title} ${useColor ? dim(typeLabel) : typeLabel}\n`);
        process.stdout.write(`  ${entry.summary}\n`);

        const hint = entry.packageName ? `install: npm add ${entry.packageName}` : "no driver — bespoke implementation required";

        process.stdout.write(`  ${useColor ? dim(hint) : hint}\n\n`);
    }
};

const runInit = async (root: string, scanOptions: ScanOptions, dryRun: boolean): Promise<void> => {
    const baselinePath = join(root, DEFAULT_BASELINE);

    if (!dryRun && isAccessibleSync(baselinePath)) {
        pail.warn(`Detected existing ${DEFAULT_BASELINE} — refusing to overwrite. Delete it first to re-init.`);
        process.exitCode = 1;

        return;
    }

    pail.info(dryRun ? "[dry-run] Previewing init — no files will be written." : "Scanning workspace to seed baseline…");
    const spinner = createSpinner();

    spinner.start("scanning");

    let findings: Finding[];

    try {
        findings = await scan([root], scanOptions);
        spinner.succeed();
    } catch (error) {
        spinner.failed();
        throw error;
    }

    if (dryRun) {
        pail.info(`[dry-run] Would create ${DEFAULT_BASELINE} with ${String(findings.length)} finding(s).`);

        return;
    }

    const count = writeBaseline(findings, baselinePath, root, { replace: true });

    pail.success(`Wrote ${DEFAULT_BASELINE} (${String(count)} findings).`);
    pail.notice("Commit it. Use `vis secrets --baseline .secrets-baseline.json` in CI. Add path patterns to .gitignore to exclude directories from scanning.");
};

/** What a scan reads, resolved once from the validated flags. */
type ScanMode = { files: string[]; kind: "files" } | { kind: "history" } | { kind: "paths"; paths: string[] } | { content: string; filename: string; kind: "stdin" } | { kind: "staged" };

/** Spinner text and failure prefix per scan mode. */
const SCAN_LABELS: Record<ScanMode["kind"], { failure: string; spinner: string }> = {
    files: { failure: "secret scan", spinner: "scanning for secrets" },
    history: { failure: "git-history secret scan", spinner: "scanning git history for secrets" },
    paths: { failure: "secret scan", spinner: "scanning for secrets" },
    staged: { failure: "secret scan", spinner: "scanning for secrets" },
    stdin: { failure: "piped-input secret scan", spinner: "scanning piped input" },
};

/** Root-relative with posix separators like every other mode; the absolute path when the file lies outside `root`. */
const stdinScanFile = (filename: string, root: string, cwd: string): string => {
    const absolute = resolve(cwd, filename);
    const relativePath = relative(root, absolute);

    return relativePath === "" || relativePath === ".." || relativePath.startsWith("../") || isAbsolute(relativePath) ? absolute : relativePath;
};

/** Buffers piped input, refusing more than the size the scanner reads from a file so an endless pipe can't exhaust memory. */
const readStdin = async (): Promise<string> => {
    const chunks: Buffer[] = [];
    let size = 0;

    for await (const chunk of process.stdin as AsyncIterable<Buffer>) {
        size += chunk.length;

        if (size > DEFAULT_MAX_FILE_SIZE) {
            throw new VisUserError(`--stdin input exceeds ${String(DEFAULT_MAX_FILE_SIZE)} bytes, the largest file the scanner reads. Scan it as a file instead.`);
        }

        chunks.push(chunk);
    }

    return Buffer.concat(chunks).toString("utf8");
};

/**
 * `injectedStdin` is the buffered input a cerebro caller passed as `CliOptions.stdin`
 * (`toolbox.process.stdin`); when it is empty the real stdin pipe is read.
 */
const resolveScanMode = async (flags: SecretsFlags, args: string[], root: string, cwd: string, injectedStdin: string): Promise<ScanMode> => {
    const stdinName = stdinFilename(flags);

    if (stdinName !== undefined) {
        if (injectedStdin !== "") {
            if (Buffer.byteLength(injectedStdin) > DEFAULT_MAX_FILE_SIZE) {
                throw new VisUserError(`--stdin input exceeds ${String(DEFAULT_MAX_FILE_SIZE)} bytes, the largest file the scanner reads. Scan it as a file instead.`);
            }

            return { content: injectedStdin, filename: stdinScanFile(stdinName, root, cwd), kind: "stdin" };
        }

        if (process.stdin.isTTY) {
            throw new VisUserError("--stdin expects piped input, but stdin is a terminal. Pipe content in, e.g. `cat .env | vis secrets --stdin .env`.");
        }

        return { content: await readStdin(), filename: stdinScanFile(stdinName, root, cwd), kind: "stdin" };
    }

    const paths = args.length > 0 ? args.map((p) => resolve(root, p)) : [root];
    const gitFlag = flags.history ? "--history" : flags.staged ? "--staged" : flags.since === undefined ? undefined : "--since";

    if (gitFlag !== undefined && !hasGit(root)) {
        throw new VisUserError(`${gitFlag} requires a git working tree, and none was detected.`);
    }

    if (flags.history) {
        return { kind: "history" };
    }

    if (flags.staged) {
        return { kind: "staged" };
    }

    if (flags.since !== undefined) {
        return { files: filesSince(root, flags.since), kind: "files" };
    }

    if (flags.affected) {
        // Best-effort: derive a file list from `git diff` against a base ref. For more
        // control, use --since with the preferred base (e.g. `--since main`).
        if (!hasGit(root)) {
            status.warn("--affected requires git; falling back to full scan");

            return { kind: "paths", paths };
        }

        return { files: filesSince(root, process.env["VIS_BASE"] ?? "HEAD~1"), kind: "files" };
    }

    return { kind: "paths", paths };
};

const runScan = async (
    mode: ScanMode,
    flags: SecretsFlags,
    scanOptions: ScanOptions,
    root: string,
    mergeScope: StagedMergeScope | null,
): Promise<ScanOutcome> => {
    if (mode.kind === "stdin") {
        const { allowWarnings, findings } = isPathExcluded(mode.filename, scanOptions, root)
            ? { allowWarnings: [], findings: [] }
            : await scanStringDetailed(mode.content, mode.filename, scanOptions);

        return { allowWarnings, findings, skipped: [], skippedUnit: "file", suppressed: [], unusedIgnores: [] };
    }

    if (mode.kind === "history") {
        const result = await scanGitHistoryDetailed({ ...scanOptions, all: flags.all, cwd: root, maxCommits: flags.maxCommits, range: flags.historyRange });

        return { ...result, skippedUnit: "blob" };
    }

    if (mode.kind === "paths") {
        const result = await scanDetailed(mode.paths, scanOptions);

        return { ...result, skippedUnit: "file" };
    }

    // The scanner reports staged and file-list findings relative to the real
    // process cwd (not `toolbox.process.cwd`), which differs from `root` when vis
    // runs from a subdirectory. Hand it the baseline under those paths too, then
    // report root-relative paths like every other mode.
    const base = process.cwd();
    const options = {
        ...scanOptions,
        baseline: typeof scanOptions.baseline === "string" ? rebaseBaseline(scanOptions.baseline, root, base) : scanOptions.baseline,
    };
    // During a merge the blobs the merged branch brought in are not read: their findings are dropped below anyway.
    const result
        = mode.kind === "staged"
            ? await scanGitStaged({ ...options, cwd: root, onlyPaths: mergeScope?.own })
            : await scanFilesDetailed(mode.files, { ...options, ignoreRoot: root });
    // Findings in files the merged branch brought in are not reported (see `getStagedMergeScope`).
    const inScope = (finding: { file: string }): boolean => mergeScope === null || isMergeOwnFile(mergeScope, finding.file, root);

    return {
        allowWarnings: result.allowWarnings.map((warning) => {
            return { ...warning, file: rebaseFile(warning.file, base, root) };
        }),
        findings: result.findings.map((finding) => rebaseFinding(finding, base, root)).filter((finding) => inScope(finding)),
        profile: result.profile && rebaseProfile(result.profile, base, root),
        skipped: result.skipped,
        skippedUnit: mode.kind === "staged" ? "blob" : "file",
        suppressed: result.suppressed.map((finding) => rebaseFinding(finding, base, root)).filter((finding) => inScope(finding)),
        unusedIgnores: result.unusedIgnores,
    };
};

/** The outcome with every secret-bearing field masked, as the report shows it. */
const maskOutcome = (outcome: ScanOutcome): ScanOutcome => {
    return {
        ...outcome,
        findings: outcome.findings.map((finding) => maskFinding(finding)),
        suppressed: outcome.suppressed.map((finding) => maskFinding(finding)),
    };
};

const execute = async (toolbox: Toolbox<Console, SecretsOptions>): Promise<void> => {
    const { argument, options, rawUnknown, visConfig, workspaceRoot } = toolbox;
    const flags = options as unknown as SecretsFlags;

    // A misspelt flag (or the old `--config` spelling, once the loader has moved it) must not be dropped silently.
    assertNoUnknownFlags(rawUnknown, Object.keys(secretsOptionDefinitions));
    const args = (argument as string[] | undefined) ?? [];
    const root = workspaceRoot ?? toolbox.process.cwd;
    const useColor = !flags.quiet && process.stdout.isTTY;
    const visSecrets = (visConfig as { secrets?: VisSecretsConfig } | undefined)?.secrets;
    const scanOptions = resolveScanOptions(flags, visSecrets, root);
    const toolVersion = "0.0.0-alpha"; // vis injects its own version via cerebro; this just tags SARIF.

    // Before the --list-*/--init early returns, so no mode silently drops a flag.
    assertHistoryFlags(flags);
    assertArchiveFlags(flags);
    assertReportingFlags(flags, args.length > 0);
    assertDryRunFlags(flags);
    assertFixFlags(flags, scanOptions, args.length);

    // Fix mode needs the real secret to find its span; its output never prints one.
    if (flags.fix) {
        scanOptions.redact = false;
    }

    const format = validateFormat(flags.format);
    const reports = parseReportTargets(toArray(flags.report));
    const ignorePath = join(root, GITLEAKS_IGNORE);

    // gitleaks reads `.gitleaksignore` from the scan root; do the same unless --no-gitleaks-ignore.
    if (flags.gitleaksIgnore !== false && (await pathExists(toolbox.fs, ignorePath))) {
        scanOptions.gitleaksIgnore = ignorePath;
    }

    // The scan reads real values even when the output is masked: a baseline entry is a hash of
    // the value, and the baseline diff compares hashes. What is shown is masked after the
    // baseline has been read or written.
    const { redact } = scanOptions;
    const scanTimeOptions: ScanOptions = { ...scanOptions, redact: false };
    // `ScanOptions.baseline` also accepts an inline Finding[]/fingerprint Set, but this
    // command only resolves a baseline file path (see resolveScanOptions), so narrow to
    // the string form and fall back to the default path otherwise.
    const baselineFullPath = typeof scanOptions.baseline === "string" ? scanOptions.baseline : join(root, DEFAULT_BASELINE);

    // The baseline diff counts the findings a baseline hides, so the scan reports them too.
    if (isAccessibleSync(baselineFullPath)) {
        scanTimeOptions.reportSuppressed = true;
    }

    if (flags.listRules) {
        await printListRules(scanOptions, useColor);

        return;
    }

    if (flags.listValidators) {
        await printListValidators(scanOptions, useColor);

        return;
    }

    if (flags.init) {
        await runInit(root, scanTimeOptions, flags.dryRun ?? false);

        return;
    }

    const mode = await resolveScanMode(flags, args, root, toolbox.process.cwd, toolbox.process.stdin);
    const history = mode.kind === "history";

    // A merge stages the whole incoming diff; only the merge's own changes are scanned, as `vis staged` does.
    const mergeScope = mode.kind === "staged" ? await getStagedMergeScope(root) : null;

    if (mergeScope !== null && mergeScope.skipped > 0 && !flags.quiet) {
        status.info(mergeIncomingNotice(mergeScope.skipped));
    }

    if (mode.kind === "files" && mode.files.length === 0) {
        if (!flags.quiet) {
            status.success("No files to scan.");
        }

        // An explicit profile must never silently disappear just because the
        // selection was empty.
        if (flags.profile) {
            printProfile(emptyProfile(), useColor);
        }

        return;
    }

    const spinner = createSpinner({ verbose: !flags.quiet && format === "text" && !flags.fix });

    spinner.start(SCAN_LABELS[mode.kind].spinner);

    let outcome: ScanOutcome;

    try {
        outcome = await runScan(mode, flags, scanTimeOptions, root, mergeScope);
        spinner.succeed();
    } catch (error) {
        spinner.failed();

        throw new VisUserError(`${SCAN_LABELS[mode.kind].failure} failed: ${error instanceof Error ? error.message : String(error)}`, {
            cause: error,
        });
    }

    if (flags.fix) {
        // A path scan reports findings relative to its one positional path, so the
        // rewriter needs that path to find the actual working-tree file.
        const result = fixSecrets(outcome.findings, root, flags.dryRun === true, mode.kind === "paths" ? mode.paths[0] : root);

        printFixResult(result, outcome.skipped.length, flags.dryRun === true, flags.quiet === true);

        if (result.skipped.length > 0) {
            process.exitCode = 1;
        }

        return;
    }

    const context = {
        flags,
        format,
        fullScan: partialScanReasons(flags, args.length > 0).length === 0,
        history,
        reports,
        root,
        scanOptions,
        stdin: mode.kind === "stdin" ? mode.content : undefined,
        toolbox,
        toolVersion,
        useColor,
    };

    // The baseline is written from, and diffed against, the unmasked findings: an entry is the
    // hash of the value. Nothing below this point prints or writes them unmasked.
    const baselineDiff
        = format === "text" && !history && !flags.quiet && !flags.updateBaseline && isAccessibleSync(baselineFullPath)
            ? diffBaseline(outcome.findings, baselineFullPath, root, outcome.suppressed)
            : undefined;
    const baselineCount = flags.updateBaseline
        ? writeBaseline(outcome.findings, baselineFullPath, root, { replace: flags.replaceBaseline })
        : undefined;

    if (redact) {
        outcome = maskOutcome(outcome);
    }

    printDiagnostics(outcome, context);
    printProfile(outcome.profile, useColor);

    const { findings } = outcome;

    if (baselineCount !== undefined) {
        status.success(`Baseline updated: ${relative(root, baselineFullPath) || baselineFullPath} now contains ${String(baselineCount)} entries.`);

        return;
    }

    await emitReports(outcome, context);

    if (baselineDiff !== undefined) {
        printBaselineDiff(baselineDiff);
    }

    if (findings.length > 0) {
        if (!flags.quiet) {
            status.warn(`${String(findings.length)} potential secret(s) found${history ? " across git history" : ""}`);
            status.notice(
                history
                    ? "Findings reference the commit that introduced them — rotate the credential and rewrite history (e.g. git filter-repo) if it is still reachable."
                    : "Suppress individual lines with `gitleaks:allow` / `secret-scanner:allow`, or run `vis secrets --update-baseline`.",
            );
        }

        process.exitCode = 1;
    } else if (!flags.quiet) {
        status.success(history ? "No secrets detected in git history." : "No secrets detected.");
    }

    applyDiagnosticGates(outcome, flags, flags.strict ? await inspectRuleset(scanTimeOptions) : []);
};

// fallow-ignore-next-line unused-export -- lazy-loaded command entry (cerebro loader/lazyNamed dynamic import)
export default execute as CommandExecute<Toolbox>;
