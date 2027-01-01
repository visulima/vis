import type { InferOptions } from "@visulima/cerebro";
import { defineCommand } from "@visulima/cerebro";

import { negatable } from "../../util/negatable-option";

export const secretsOptionDefinitions = {
    affected: {
        defaultValue: false,
        description: "Scan only projects affected by the current branch",
        type: Boolean,
    },
    ...negatable({
        defaultValue: false,
        description:
            "With --history, walk every branch, tag and remote ref (like `git rev-list --all`) instead of only HEAD. Cannot be combined with --history-range.",
        name: "all",
        type: Boolean,
    }),
    baseline: {
        description: "Path to a baseline JSON of previously-triaged findings",
        type: String,
    },
    concurrency: {
        description: "Rayon worker threads (0 / omit = auto)",
        type: Number,
    },
    "dry-run": {
        defaultValue: false,
        description: "With --fix or --init, preview changes without writing files",
        type: Boolean,
    },
    "enable-rule": {
        description:
            "Enable an opt-in rule or tag without restricting output — additive (e.g. tag:preset:weak-passwords, tag:preset:password-manager). Repeatable.",
        multiple: true,
        type: String,
    },
    exclude: {
        description: "Gitignore-syntax pattern to exclude from the walk (repeatable)",
        multiple: true,
        type: String,
    },
    "exclude-from": {
        description: "Path to a gitignore-shaped file the walker should honor (repeatable)",
        multiple: true,
        type: String,
    },
    "exclude-rule": {
        description: "Rule id or tag:<name> selector — drop matching findings. Repeatable.",
        multiple: true,
        type: String,
    },
    fix: {
        defaultValue: false,
        description:
            "Replace detected secret values in working-tree files with <REDACTED>. Prints only a masked summary; combine with --dry-run to preview.",
        type: Boolean,
    },
    ...negatable({
        defaultValue: false,
        description:
            "Exit non-zero when a file or directory could not be read (permission denied, broken path, I/O error, or a blob missing from git). Files over --max-size don't count.",
        name: "fail-on-unreadable",
        type: Boolean,
    }),
    ...negatable({
        defaultValue: false,
        description:
            "Exit non-zero when a .gitleaksignore entry matched no finding. Needs a full scan (no --staged/--since/--affected/paths/--history-range/--max-commits).",
        name: "fail-on-unused-ignores",
        type: Boolean,
    }),
    ...negatable({
        defaultValue: false,
        description:
            "Exit non-zero when a rule failed to compile and was skipped (invalid regex or unsatisfiable \"required\"), so the scan ran with fewer rules than configured.",
        name: "strict",
        type: Boolean,
    }),
    format: {
        defaultValue: "text",
        description: "Report format on stdout: text (default), json, sarif, csv, junit, gitlab-code-quality, github",
        type: String,
    },
    ...negatable({
        defaultValue: true,
        description:
            "Honour .gitleaksignore at the workspace root: fingerprints ([commit:]file:rule:line), secret:<value> entries and * globs (use --no-gitleaks-ignore to disable)",
        name: "gitleaks-ignore",
        type: Boolean,
    }),
    history: {
        defaultValue: false,
        description:
            "Scan git history instead of the working tree. Surfaces secrets that were committed and later removed; each secret is reported once, at the commit that introduced it (merge commits included). Binary, oversized and missing blobs are skipped and counted; a git read failure exits non-zero. Cannot be combined with --staged/--since/--affected.",
        type: Boolean,
    },
    "history-range": {
        description:
            "With --history, limit the walk to a rev-list range (e.g. main..HEAD, HEAD~50..HEAD, or a single ref). Defaults to all reachable history of HEAD.",
        type: String,
    },
    "include-hidden": {
        defaultValue: false,
        description: "Scan dotfiles",
        type: Boolean,
    },
    "include-rule": {
        description: "Rule id or tag:<name> selector — whitelist, only matching findings are emitted. Implies enablement. Repeatable.",
        multiple: true,
        type: String,
    },
    ...negatable({
        defaultValue: true,
        description:
            "Honour inline gitleaks:allow / secret-scanner:allow / pragma: allowlist markers (use --no-inline-allow in CI to report findings developers suppressed in code)",
        name: "inline-allow",
        type: Boolean,
    }),
    init: {
        defaultValue: false,
        description: "Scaffold a baseline from current findings",
        type: Boolean,
    },
    "list-rules": {
        defaultValue: false,
        description: "Print all bundled detection rules and exit",
        type: Boolean,
    },
    "list-validators": {
        defaultValue: false,
        description: "Print non-HTTP validator types referenced by the current ruleset, with install hints for their optional peer dependencies.",
        type: Boolean,
    },
    ...negatable({
        defaultValue: false,
        description: "Print every suppressed finding (baseline, allowlist, inline marker, .gitleaksignore) with the reason, to stderr",
        name: "log-ignored",
        type: Boolean,
    }),
    "max-archive-depth": {
        description:
            "Open zip / tar / gzip / tar.gz files (detected by content) and scan their entries, up to this nesting depth (0-8). Findings use the path archive.zip!inner/file. Default: 0 (archives are skipped as binary). Not with --history or --staged.",
        type: Number,
    },
    "max-commits": {
        description: "With --history, cap the number of commits walked (most-recent first); at least 1",
        type: Number,
    },
    "max-decode-depth": {
        description:
            "Layers of base64 / hex / percent-encoding to decode and rescan for secrets (0 disables decoding). Findings in decoded text point at the encoded span. Default: 2",
        type: Number,
    },
    "max-size": {
        description: "Skip files larger than this (bytes). Default: 10 MiB",
        type: Number,
    },
    "min-confidence": {
        description:
            "Drop rules below this author-declared confidence: low (default), medium, high. Rules without a declared confidence (every gitleaks rule) are treated as low, so --min-confidence medium or higher drops them along with explicit low-confidence rules.",
        type: String,
    },
    "no-extend-bundled": {
        defaultValue: false,
        description: "With --rules-config, do not merge on top of the bundled ruleset — replace it.",
        type: Boolean,
    },
    "no-gitignore": {
        defaultValue: false,
        description: "Do not respect .gitignore",
        type: Boolean,
    },
    // No `defaultValue`: with one, the parser would overwrite `secretlintignore`.
    "no-secretlintignore": {
        description: "Disable .secretlintignore auto-discovery and explicit files.",
        hidden: true,
        type: Boolean,
    },
    "only-verified": {
        defaultValue: false,
        description: "With --validate, drop every finding whose validation is not 'verified'. Useful for CI gating.",
        type: Boolean,
    },
    profile: {
        defaultValue: false,
        description: "Print scan timing by phase, rule and file to stderr (slightly slows the scan)",
        type: Boolean,
    },
    quiet: {
        defaultValue: false,
        description: "Suppress all progress output (only emit findings)",
        type: Boolean,
    },
    ...negatable({
        description: "Mask secret values in output (default; use --no-redact to reveal them)",
        name: "redact",
        type: Boolean,
    }),
    "replace-baseline": {
        defaultValue: false,
        description: "With --update-baseline, replace rather than merge",
        type: Boolean,
    },
    report: {
        description:
            "Also write a report file as <format>=<path> (repeatable), e.g. --report sarif=secrets.sarif --report csv=secrets.csv. Formats as --format. Files are created mode 0600 unless findings are masked (--no-redact reveals them); --history reports are always owner-only, as commit messages are not masked.",
        multiple: true,
        type: String,
    },
    "rules-config": {
        description:
            "Path to a scanner rules file (JSON, gitleaks-compatible shape) that extends the bundled ruleset, or replaces it with --no-extend-bundled. Not the vis config: that is the global --config.",
        type: String,
    },
    secretlintignore: {
        description:
            "Additional .secretlintignore file to honour (repeatable). Auto-discovered .secretlintignore files are combined with these and with .gitignore, unless the config sets `secretlintIgnore: false`, in which case only these files apply; use --no-secretlintignore to disable all of them.",
        multiple: true,
        type: String,
    },
    since: {
        description: "Scan only files changed since <ref> (e.g. main, origin/HEAD)",
        type: String,
    },
    staged: {
        defaultValue: false,
        description: "Scan the content staged for commit (the git index), not the working-tree files",
        type: Boolean,
    },
    stdin: {
        description: "Scan piped stdin as a virtual file named <filename> (e.g. --stdin config/.env). Not with paths or another scan target",
        type: String,
    },
    "update-baseline": {
        defaultValue: false,
        description: "Merge current findings into the baseline and exit 0",
        type: Boolean,
    },
    validate: {
        defaultValue: false,
        description:
            "Live-verify each finding against its provider (one HTTP call per finding, max 8 concurrent). Only supports Kingfisher-style HTTP validators with StatusMatch / WordMatch response matchers; other types (gRPC, multi-step, checksum) mark the finding as validation=skipped. WARNING: sends candidate secrets to the provider — some providers alert their security team on failed auth attempts.",
        type: Boolean,
    },
    verbose: {
        defaultValue: false,
        description: "Print diagnostic info (skipped rules, etc.)",
        type: Boolean,
    },
} as const;

const secrets = defineCommand({
    argument: {
        description: "One or more paths to scan (defaults to workspace root)",
        name: "paths",
        type: String,
    },
    description: "Scan a repository for hardcoded secrets and credentials",
    examples: [
        ["vis secrets", "Scan the workspace with grouped, colourised output"],
        ["vis secrets --staged", "Scan only files staged for the current commit (pre-commit hooks)"],
        ["vis secrets --since main", "Scan only files changed since the `main` branch"],
        ["cat .env | vis secrets --stdin .env", "Scan piped content as a virtual file"],
        ["vis secrets --affected", "Scan only projects affected by the current branch"],
        ["vis secrets --history", "Scan the full git history for secrets that were committed then removed"],
        ["vis secrets --history --history-range main..HEAD", "Scan only commits on the current branch since main"],
        ["vis secrets --history --all", "Scan every branch and tag, including unmerged ones"],
        ["vis secrets --history --max-commits 100", "Scan the last 100 commits with secret values masked"],
        ["vis secrets --no-redact", "Scan and show the full secret values (use with care)"],
        ["vis secrets --init", "Write an initial baseline from current findings"],
        ["vis secrets --fix", "Replace secrets in working-tree files with <REDACTED>"],
        ["vis secrets --fix --dry-run", "Preview which secrets --fix would replace, without writing files"],
        ["vis secrets --list-rules", "Print all bundled detection rules"],
        ["vis secrets --list-validators", "Print non-HTTP validator types in the ruleset + install hints for each"],
        ["vis secrets --exclude-rule generic-api-key --exclude-rule aws-access-token", "Drop noisy rules"],
        ["vis secrets --include-rule stripe-access-token", "Check a single rule"],
        ["vis secrets --enable-rule tag:preset:weak-passwords", "Enable an opt-in rule group additively (defaults still fire)"],
        ["vis secrets --include-rule tag:preset:password-manager", "Restrict output to one opt-in group only"],
        ["vis secrets --min-confidence high", "Drop rules without a high confidence label (CI-friendly precision filter)"],
        ["vis secrets --validate --only-verified", "Live-verify each finding against its provider (one HTTP call per finding)"],
        ["vis secrets --exclude 'dist/**' --exclude-from .secretsignore", "Extra gitignore-syntax exclusions for the walker"],
        ["vis secrets --secretlintignore config/secrets.ignore", "Add a .secretlintignore file alongside the auto-discovered one"],
        ["vis secrets --rules-config ./leaks.json --no-extend-bundled", "Use only the supplied rules file, skip the bundled ruleset"],
        ["vis secrets --concurrency 4", "Cap the rayon thread pool (0 / omit = auto)"],
        ["vis secrets --baseline .secrets-baseline.json", "Suppress known findings; print diff vs. baseline"],
        ["vis secrets --update-baseline", "Merge current findings into the baseline (use --replace-baseline to overwrite)"],
        ["vis secrets --format sarif > report.sarif", "SARIF output for GitHub code-scanning"],
        ["vis secrets --format github", "GitHub Actions annotations on stdout"],
        ["vis secrets --report sarif=secrets.sarif --report gitlab-code-quality=gl-code-quality.json", "Write several report formats in one run"],
        ["vis secrets --no-inline-allow --log-ignored", "Audit suppressions: ignore inline markers and list everything still suppressed"],
        ["vis secrets --profile", "Print scan timing by phase, rule and file to stderr"],
        ["vis secrets --fail-on-unreadable --fail-on-unused-ignores", "CI: fail on unreadable files and stale .gitleaksignore entries"],
        ["vis secrets --strict", "CI: fail when a rule failed to compile and was skipped"],
    ],
    group: "Security",
    loader: () => import("./handler"),
    name: "secrets",
    options: secretsOptionDefinitions,
});

export default secrets;

export type SecretsOptions = InferOptions<typeof secretsOptionDefinitions>;
