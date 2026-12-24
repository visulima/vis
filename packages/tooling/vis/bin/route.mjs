import { existsSync, statSync } from "node:fs";
import { dirname, join } from "node:path";

import { GROUP_LISTINGS } from "./group-listing.mjs";

// Which `vis` invocations the Node launcher (`bin/vis.mjs`) hands to the native
// binary. Kept free of side effects so the routing table is unit-testable without
// a binary, the same way `resolve-binary.mjs` is shared.

// Commands answered by the native binary. Every entry here MUST be handled by the
// binary (natively or via its own Node delegation), with VERIFIED parity to the
// Node behavior. Unknown commands never reach the binary: they take the in-process
// path unchanged. NOTE: `-v` is cerebro's verbose flag (not version), so it is
// deliberately absent.
//
// `exec` parity was verified empirically against cerebro: tool flags after the
// command are forwarded to the tool on both the native path and the Node handler
// (src/commands/exec/handler.ts), which was fixed to stop dropping them.
//
// `--help` / `-h` before a `--` is vis's own help for these too (except `x`, whose entry keeps it for the file
// name Node takes it for): the binary answers it from its manifest and never asks the package manager, so
// the launcher needs no help rule for them. `Help` in `native/cli/src/route.rs` is the binary's half.
const NATIVE_COMMANDS = new Set(["--version", "-V", "__native-info", "__pm-shim", "dedupe", "exec", "link", "pm", "remove", "unlink", "why", "x"]);

// `--help` / `-h` anywhere before a `--` separator.
const asksForHelp = (args) => {
    const separatorIndex = args.indexOf("--");
    const optionArguments = separatorIndex === -1 ? args : args.slice(0, separatorIndex);

    return optionArguments.some((argument) => argument === "--help" || argument === "-h");
};

// `TERM` values whose terminfo entry is 80 columns by 24 lines, the size the width lookup of pail treats as "no
// answer". Same list as `TERMS_WITH_DEFAULT_SIZE` in `native/cli/src/pail.rs`; keep them in step.
const TERMS_WITH_DEFAULT_SIZE = new Set([
    "alacritty",
    "ansi",
    "dumb",
    "foot",
    "ghostty",
    "kitty",
    "linux",
    "rxvt",
    "rxvt-256color",
    "rxvt-unicode",
    "rxvt-unicode-256color",
    "screen",
    "screen-256color",
    "screen-bce",
    "tmux",
    "tmux-256color",
    "vt100",
    "vt220",
    "wezterm",
    "xterm",
    "xterm-16color",
    "xterm-256color",
    "xterm-color",
    "xterm-direct",
    "xterm-ghostty",
    "xterm-kitty",
]);

// The Node runtime warns on stderr, with its process id, when `FORCE_COLOR` is set together with `NO_COLOR` or
// `NODE_DISABLE_COLORS`. The binary leaves such a run to Node for every command (`node_warns_about_colour` in `term.rs`).
const nodeWarnsAboutColour = (environment) => environment.FORCE_COLOR !== undefined && (environment.NO_COLOR !== undefined || environment.NODE_DISABLE_COLORS !== undefined);

const LEADING_DASHES = /^-+/;

const isColourFlag = (argument) => {
    const name = argument.replace(LEADING_DASHES, "");

    return argument.startsWith("-") && (name.startsWith("color") || name.startsWith("no-color"));
};

// Whether the binary can decide the colour Node prints (`colourIsDecidable`), and for the commands that log through pail
// also what pail prints (`pailOutputIsDecidable`). The colour of the header of each pail line follows the detection in
// `piped_colour_level` (`native/cli/src/term.rs`), and the width of a line follows `pail_width` (`native/cli/src/pail.rs`).
// The binary answers for every colour environment (`GITHUB_ACTIONS`, `FORCE_COLOR`, ...) and prints the codes Node prints.
// It leaves to Node: a colour flag among the arguments (`bin.ts` turns `--no-color` into `NO_COLOR`); a PM2 process
// without `CI` set (Node treats it as a terminal, which only the checks after the CI providers look at); `FORCE_COLOR`
// together with `NO_COLOR` or `NODE_DISABLE_COLORS` (the Node runtime then warns on stderr, with its process id); and, where
// the width matters, a `TERM` that may give pail another width than 80 (it asks `tput`). The binary also leaves a process
// with a controlling terminal to Node, which the launcher does not check.
const colourIsDecidable = (environment, args) =>
    !args.some((argument) => isColourFlag(argument)) && !(environment.CI === undefined && environment.PM2_HOME !== undefined && environment.pm_id !== undefined) && !nodeWarnsAboutColour(environment);

const pailOutputIsDecidable = (environment, args) => colourIsDecidable(environment, args) && (environment.TERM === undefined || TERMS_WITH_DEFAULT_SIZE.has(environment.TERM));

// `DEBUG` and `CEREBRO_*`: the part of the output settings that makes Node trace a command around the output it prints. The
// binary keeps the same list in `debug_output_is_default` (`native/cli/src/node_context.rs`). A command that prints through no
// logger of its own (`exec`, `hook run`, the package-manager commands, `cache list`, `cache size`) needs only this part.
const debugOutputIsDefault = (environment) => environment.DEBUG === undefined && !Object.keys(environment).some((key) => key.startsWith("CEREBRO_"));

// The output settings that change what the binary's log lines (and the commands that print JSON beside them) look like:
// `NODE_ENV` of `test` or `debug`, `DEBUG`, `PAIL_LOG_LEVEL` and `CEREBRO_*`. A run with any of them stays in Node.
// The binary keeps the same list in `output_settings_are_default` (`native/cli/src/node_context.rs`); the `NODE_ENV`, `DEBUG`,
// `PAIL_LOG_LEVEL` and `CEREBRO_*` cases of `native/cli/tests/fixtures/routing.json` run both halves and fail when they differ.
const outputSettingsAreDefault = (environment) => !["debug", "test"].includes(environment.NODE_ENV) && environment.PAIL_LOG_LEVEL === undefined && debugOutputIsDefault(environment);

// Markers that Node's root search (`findMonorepoRootSync` in `@visulima/package`) reads. Same list
// as `ROOT_MARKERS` in `native/cli/src/advisories.rs`; keep them in step.
const ROOT_MARKERS = [
    "lerna.json",
    "turbo.json",
    "pnpm-workspace.yaml",
    "package.json",
    "pnpm-lock.yaml",
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "bun.lock",
    "bun.lockb",
];

const holdsRootMarker = (directory) => ROOT_MARKERS.some((name) => existsSync(join(directory, name)));

// Whether Node's root search would return `cwd` itself: a marker in `cwd` and none above it. Walks
// to the filesystem root, as the Rust `ancestors()` does, so `/` is checked too.
const rootIsCwd = (cwd, holdsMarker = holdsRootMarker) => {
    if (!holdsMarker(cwd)) {
        return false;
    }

    for (let directory = dirname(cwd); ; directory = dirname(directory)) {
        if (holdsMarker(directory)) {
            return false;
        }

        if (dirname(directory) === directory) {
            return true;
        }
    }
};

// `is-in-ci`: `CI` or `CONTINUOUS_INTEGRATION` set to anything but `0` or `false`.
const inCi = (environment) => ["CI", "CONTINUOUS_INTEGRATION"].some((key) => environment[key] !== undefined && environment[key] !== "0" && environment[key] !== "false");

// The variables that change how Node's `fetch` reaches a server or whom it trusts, or that the native HTTP client reads
// differently: the proxy variables and Node's switch for reading them, the CA files, and the Node options. The binary keeps
// the same list in `NETWORK_VARIABLES` (`http/node_fetch.rs`); the shared cases of `native/cli/tests/fixtures/routing.json` run
// both halves for each variable and fail when the two differ. `NO_PROXY` alone changes nothing.
const NETWORK_VARIABLES = [
    "ALL_PROXY",
    "all_proxy",
    "HTTPS_PROXY",
    "https_proxy",
    "HTTP_PROXY",
    "http_proxy",
    "NODE_USE_ENV_PROXY",
    "NODE_EXTRA_CA_CERTS",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NODE_TLS_REJECT_UNAUTHORIZED",
    "NODE_OPTIONS",
];

const networkEnvironmentIsPlain = (environment) => NETWORK_VARIABLES.every((name) => environment[name] === undefined);

// Whether the launcher's root search ends at `cwd`, so a binary that computes the root from the working
// directory finds the same one as Node. The inherited `VIS_MONOREPO_ROOT` is only a reason to delegate,
// never the root itself.
const cwdIsRoot = (environment, cwd, holdsMarker) => {
    const inheritedRoot = environment.VIS_MONOREPO_ROOT;

    if (inheritedRoot && inheritedRoot !== cwd) {
        return false;
    }

    return rootIsCwd(cwd, holdsMarker);
};

// Whether `vis ignore` can pass the binary's native gate (`native_context` in `ignore.rs`). The
// binary re-checks everything; this only skips the extra process when it would delegate anyway.
// It never answers `ignore` on Windows (path handling differs there).
const ignoreMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive) {
        return false;
    }

    if (!inCi(environment) || !outputSettingsAreDefault(environment)) {
        return false;
    }

    if (!cwdIsRoot(environment, cwd, holdsMarker)) {
        return false;
    }

    return colourIsDecidable(environment, args);
};

// Whether `vis clean` can pass the binary's native gate (`plan` in `clean.rs`). The binary re-checks
// everything; this only skips the extra process when it would delegate anyway. Flags are the
// default, `--dry-run` and `--lockfile`/`-l`, each at most once. `plan` delegates everywhere but
// unix (its header clock is unix-only), so Windows stays in Node.
const cleanMayRunNatively = (platform, environment, args, interactive) => {
    if (platform === "win32" || interactive) {
        return false;
    }

    if (!inCi(environment) || !pailOutputIsDecidable(environment, args) || !outputSettingsAreDefault(environment)) {
        return false;
    }

    const flags = args.slice(1);
    const known = new Set(["--dry-run", "--lockfile", "-l"]);

    return flags.every((flag) => known.has(flag)) && new Set(flags).size === flags.length;
};

// Whether `vis implode` can pass the binary's native gate (`reply` in `implode.rs`): any argument list, in a CI context off a
// terminal. The binary parses the arguments with the tree `manifest.json` describes (`native/cli/src/clap_tree`): `implode` takes
// no positional, so an option or word it does not declare is Node's error, printed in Node's words, and `--yes`/`-y` is the
// answer. It re-checks everything, including the workspace, the home directory and the profiles it would edit, and hands every
// other shape back to Node before it does anything. It leaves out a colour flag among the arguments (`bin.ts` turns it into
// `NO_COLOR`, which only Node reads). Windows stays in Node.
const implodeMayRunNatively = (platform, environment, args, interactive) =>
    platform !== "win32" && !interactive && inCi(environment) && !nodeWarnsAboutColour(environment) && outputSettingsAreDefault(environment) && !args.some((argument) => isColourFlag(argument));

// Variables that send `vis run` to Node: the remote cache, the cache location, selection, concurrency,
// logging. Same list as `NODE_ONLY_VARIABLES` in `native/cli/src/run.rs`; keep them in step. The CI providers'
// log grouping (`GITHUB_ACTIONS`, `GITLAB_CI`, `BUILDKITE`, `TF_BUILD`) is printed by the binary itself.
const RUN_NODE_ONLY_VARIABLES = [
    "CACHE_TOKEN",
    "DEBUG",
    "PAIL_LOG_LEVEL",
    "TURBO_API",
    "TURBO_TEAM",
    "TURBO_TOKEN",
    "VIS_AFFECTED_FILES",
    "VIS_CACHE_DIRECTORY",
    "VIS_CLI_TEST",
    "VIS_PARTITION",
    "VIS_POLYFILL",
    "VIS_RUNNER_TAGS",
    "VIS_RUNTIME",
    "VIS_RUN_CONCURRENCY_LIMIT",
];

// Whether a task cache can exist for `cwd`: the default directory is there, or the checkout is a linked
// worktree (`.git` is a file), whose cache lives in the main checkout. Without one nothing can hit, so the
// run goes to Node without the extra process.
const taskCacheMayExist = (cwd) => {
    try {
        if (statSync(join(cwd, ".git")).isFile()) {
            return true;
        }
    } catch {
        // No `.git`: the checkout is its own cache anchor.
    }

    return existsSync(join(cwd, "node_modules", ".cache", "vis"));
};

// Whether `NODE_OPTIONS` is unset or only sizes the heap (`node_options_are_inert` in `native/cli/src/run/preflight.rs`).
// Any other option (a preload, a loader, an env file, an inspector) runs in the Node CLI's own process and can print or
// set variables its tasks inherit, which the binary does not reproduce.
const NODE_OPTIONS_SEPARATOR = /[\t\n\f\r ]+/;
const HEAP_SIZE_OPTION = /^--max-(?:old|semi)-space-size=\d+$/;

const nodeOptionsAreInert = (value) => value === undefined || value.split(NODE_OPTIONS_SEPARATOR).every((option) => option === "" || HEAP_SIZE_OPTION.test(option));

// The flags the binary takes after the target of `vis run` (`parse` in `native/cli/src/run/mod.rs`, which checks the
// value of `--parallel=`), not on Windows.
const RUN_NATIVE_FLAG = /^--no-cache$|^--parallel=/;

// Whether `vis run <target>` can pass the binary's native gate (`attempt` in `run/mod.rs`): one plain target, in a CI
// context (or piped outside CI, off Windows) off a terminal, with none of the variables above, from a workspace root.
// The binary re-checks everything and hands to Node, before printing anything, a run it cannot answer: one whose tasks
// do not all hit, unless it can run the ones that miss (unix only, and for several tasks only where no project depends
// on another; a run of several hits over projects that depend on each other is handed over on every platform) and store
// the outputs they declare (the forms and the Node versions `miss.rs` accepts; the binary reads the config, which this
// check does not). So off Windows the run may be native without a task cache, and with `--no-cache` and `--parallel=<n>`
// after the target. Windows is answered for a run of
// hits alone, with no flag: the binary's output there was compared with the Node CLI's on Windows
// (`tests/windows_node_parity.rs`), and what it cannot reproduce there (a toolchain pin, a task order the file system
// decides) it hands back like any other miss.
const runMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker, cacheMayExist) => {
    if (interactive || nodeWarnsAboutColour(environment) || args.length < 2 || args.length > 4 || args[1].startsWith("-")) {
        return false;
    }

    if (!args.slice(2).every((flag) => RUN_NATIVE_FLAG.test(flag)) || (platform === "win32" && args.length !== 2)) {
        return false;
    }

    // Neither `CI` nor `CONTINUOUS_INTEGRATION` set: the piped run outside CI, which the binary answers for a project with a config (it
    // checks that itself), but not on Windows. Any other value of either is Node's, as in the binary: parts of the Node run read
    // `process.env.CI` directly, so `CI` itself must be set, not just `CONTINUOUS_INTEGRATION`.
    const outsideCi = environment.CI === undefined && environment.CONTINUOUS_INTEGRATION === undefined;

    if (outsideCi ? platform === "win32" : !inCi(environment) || !environment.CI || environment.CI === "0" || environment.CI === "false") {
        return false;
    }

    if (
        RUN_NODE_ONLY_VARIABLES.some((key) => environment[key] !== undefined)
        || !nodeOptionsAreInert(environment.NODE_OPTIONS)
        || ["debug", "test"].includes(environment.NODE_ENV)
        // Windows reads its variables without regard to case, and so does Node's `process.env`.
        || Object.keys(environment).some((key) => (platform === "win32" ? key.toUpperCase() : key).startsWith("CEREBRO_"))
    ) {
        return false;
    }

    return cwdIsRoot(environment, cwd, holdsMarker) && (platform !== "win32" || cacheMayExist(cwd));
};

// Whether `vis list` can pass the binary's native gate (`run` in `list.rs`). Any argument list may: the binary parses
// them with the tree `manifest.json` describes (`native/cli/src/clap_tree`), answers the plain listing, prints Node's
// error for an option or word the command does not declare, and hands every other shape back to Node before it does
// anything (`--deps`, `--targets`, `--inferred`, `--query`, `--tag`, ndjson, a global option, an odd value). It leaves
// out what the binary cannot decide: a terminal, a run outside CI, the output settings above, and a colour flag among
// the arguments (`bin.ts` turns it into `NO_COLOR`), which only Node reads.
const listMayRunNatively = (platform, environment, args, interactive) =>
    !interactive && inCi(environment) && !nodeWarnsAboutColour(environment) && outputSettingsAreDefault(environment) && colourIsDecidable(environment, args);

// Whether `vis cache hash` and `vis cache why` can pass the binary's native gate (`native` in `cache_hash.rs` and `cache_why.rs`):
// any argument list, in a CI context off a terminal. The binary parses the arguments with the tree `manifest.json` describes
// (`native/cli/src/clap_tree`) and answers one task id with `--format json|table` and `--run <id>`. Both commands take a
// positional, so a token they do not declare is their handler's: the binary hands every other shape back to Node, before it
// does anything. It leaves out a table in a colour context it cannot decide (the JSON is written raw, so colour does not matter
// there), and stays in Node on Windows (pail's clock is unix-only there).
const cacheHashAsksForJson = (flags) => flags.includes("--format=json") || flags.some((flag, index) => flag === "--format" && flags[index + 1] === "json");

const cacheHashMayRunNatively = (platform, environment, args, interactive) => {
    if (platform === "win32" || interactive || !inCi(environment) || !outputSettingsAreDefault(environment)) {
        return false;
    }

    // `bin.ts` turns a colour flag into `NO_COLOR`, which only Node reads, whatever the format.
    return !args.some((argument) => isColourFlag(argument)) && (cacheHashAsksForJson(args.slice(2)) || pailOutputIsDecidable(environment, args));
};

// Whether `vis replay` can pass the binary's native gate (`parse` and `native` in `replay.rs`): any argument list, in a CI context
// off a terminal. The binary parses the arguments with the tree `manifest.json` describes (`native/cli/src/clap_tree`), answers
// `--format`, `--run` and `--task` with a value, `--failed` and `--list`, prints Node's error for an option or word the command
// does not declare, and hands every other shape back to Node before it does anything (a global option, an odd value). It leaves
// out what the binary cannot decide: a colour flag among the arguments (`bin.ts` turns it into `NO_COLOR`), and a table in a
// colour context (the JSON is written raw, so colour does not matter there). Windows stays in Node.
const replayMayRunNatively = (platform, environment, args, interactive) => {
    const flags = args.slice(1);

    if (platform === "win32" || interactive || !inCi(environment) || !outputSettingsAreDefault(environment) || args.some((argument) => isColourFlag(argument))) {
        return false;
    }

    return cacheHashAsksForJson(flags) || pailOutputIsDecidable(environment, args);
};

// A version `vis self-update` hands to npm natively: `x.y.z` with an optional `-pre` and `+build` part. Same
// shape as `is_plain_version` in `native/cli/src/self_update.rs`.
const SELF_UPDATE_VERSION = /^\d+\.\d+\.\d+(?:-[0-9A-Z.-]+)?(?:\+[0-9A-Z.-]+)?$/i;

// Whether `vis self-update` can pass the binary's native gate (`parse` and `native_context` in `self_update.rs`):
// at most one plain version and each of `--check`, `--force`, `--silent` at most once, in a CI context off a
// terminal, without `DEBUG`, `CEREBRO_*` or an inherited `VIS_MONOREPO_ROOT`. The binary re-checks everything, including the
// config and Deno files, `VIS_VERSION` and npm itself; this only skips the extra process when it would delegate
// anyway. It stays in Node on Windows.
const selfUpdateMayRunNatively = (platform, environment, args, interactive) => {
    if (
        platform === "win32"
        || interactive
        || !inCi(environment)
        || nodeWarnsAboutColour(environment)
        || environment.DEBUG !== undefined
        || environment.VIS_MONOREPO_ROOT !== undefined
        || Object.keys(environment).some((key) => key.startsWith("CEREBRO_"))
    ) {
        return false;
    }

    const flags = new Set();
    let version = false;

    for (const argument of args.slice(1)) {
        if (["--check", "--force", "--silent"].includes(argument) && !flags.has(argument)) {
            flags.add(argument);
        } else if (!version && SELF_UPDATE_VERSION.test(argument)) {
            version = true;
        } else {
            return false;
        }
    }

    return true;
};

const CACHE_NATIVE_SUBCOMMANDS = new Set(["clean", "hash", "list", "prune", "size", "verify", "why"]);

// Whether `vis cache clean` can pass the binary's native gate (`plan` in `cache_clean.rs`): any argument list, in a CI context
// off a terminal where pail's layout is decidable (every message is a pail block). The binary parses the arguments with the tree
// `manifest.json` describes (`native/cli/src/clap_tree`): it answers `--cache-dir <dir>`, `--type <store>`, `--dry-run` and
// `--force`, prints Node's error for an option or word the command does not declare, and hands every other shape back to Node
// before it does anything. It also re-checks the context and the directory it would delete.
const cacheCleanMayRunNatively = (platform, environment, args, interactive) =>
    platform !== "win32" && !interactive && inCi(environment) && pailOutputIsDecidable(environment, args) && outputSettingsAreDefault(environment);

// Whether `vis cache prune` can pass the binary's native gate (`plan` in `cache_prune.rs`): any argument list, in the context of
// `cache clean` above. The binary answers `--cache-dir`, `--scope`, `--keep-last`, `--max-age-days` and `--max-size`, each with a
// plain value, prints Node's error for an option or word the command does not declare, and hands every other shape (a number or
// size Node reads differently, the entries it would remove) back to Node before it does anything.
const cachePruneMayRunNatively = cacheCleanMayRunNatively;

// Whether `vis cache verify` can pass the binary's native gate (`parse` and `answer` in `cache_verify.rs`): the gate of `cache hash`
// above, whose positional and options it shares. The binary answers one task id with `--cache-dir`, `--scope` and `--format`, each
// with a value, hands every other shape back to Node before it does anything, and re-checks the cache entry and the names in it.
const cacheVerifyMayRunNatively = cacheHashMayRunNatively;

// Whether `vis cache list|size` can pass the binary's native gate (`answer` in `cache.rs`). The binary
// re-checks everything, including the flags, the root and the config; this only skips the extra process
// when it would delegate anyway: not on Windows, not in a terminal, and only in a CI context. Any argument
// list may pass: the binary prints Node's error for an option or word the commands do not declare, once it has
// checked the output settings too (`NODE_ENV` and `PAIL_LOG_LEVEL` change what Node logs around an error, so such a
// run goes on to Node). `hash`, `why` and `verify` have their own, stricter gate above.
const cacheMayRunNatively = (subcommand, platform, environment, args, interactive) => {
    if (subcommand === "hash" || subcommand === "why") {
        return cacheHashMayRunNatively(platform, environment, args, interactive);
    }

    if (subcommand === "clean") {
        return cacheCleanMayRunNatively(platform, environment, args, interactive);
    }

    if (subcommand === "prune") {
        return cachePruneMayRunNatively(platform, environment, args, interactive);
    }

    if (subcommand === "verify") {
        return cacheVerifyMayRunNatively(platform, environment, args, interactive);
    }

    return platform !== "win32" && !interactive && inCi(environment) && !nodeWarnsAboutColour(environment) && debugOutputIsDefault(environment);
};

// Whether `vis affected` can pass the binary's native gate (`answer` in `affected.rs`). Only the
// `--sparse-checkout` shape is native, in a CI context; every other shape forwards to `vis run
// --affected`, which the binary hands to Node itself. The binary re-checks everything, so this only
// skips the extra process when it would delegate anyway.
const affectedMayRunNatively = (platform, environment, args, interactive) =>
    platform !== "win32" && !interactive && inCi(environment) && !nodeWarnsAboutColour(environment) && outputSettingsAreDefault(environment) && args.includes("--sparse-checkout");

// Whether `vis status` can pass the binary's native gate (`parse` and `answer` in `status.rs`): the plain overview or
// `--json`, in a CI context off a terminal. The binary re-checks everything, including whether it can learn the Node
// version a pin needs, so this only skips the extra process when it would delegate anyway. A workspace with a `vis.config` takes the
// same gate: the launcher does not look at the config, because the binary reads a literal one itself (`config_workspace.rs`), answers
// only the keys it has shown cannot change the overview, and hands every other config, and a run from a project directory, to Node.
const statusMayRunNatively = (platform, environment, args, interactive) =>
    !interactive && inCi(environment) && !nodeWarnsAboutColour(environment) && outputSettingsAreDefault(environment) && (args.length === 1 || (args.length === 2 && args[1] === "--json"));

// The value of a `--name value` or `--name=value` option at `args[index]`, as `[value, next index]`:
// `undefined` when the argument is not that option, `false` when its value is missing or looks like a flag.
const optionValue = (args, index, name) => {
    if (args[index] === name) {
        const value = args[index + 1];

        return value === undefined || value === "" || value.startsWith("-") ? false : [value, index + 2];
    }

    if (args[index].startsWith(`${name}=`)) {
        const value = args[index].slice(name.length + 1);

        return value === "" || value.startsWith("-") ? false : [value, index + 1];
    }

    return undefined;
};

// Whether `vis secrets` can pass the binary's native gate (`parse` and `context` in `secrets.rs`): the
// working-tree scan with `--format json|sarif|text`, `--quiet` and `--baseline <file>`, each at most once,
// and the text view only with `--quiet`. The binary re-checks everything, including the workspace root
// and the ignore and config files; this only skips the extra process when it would delegate anyway. Like
// `ignore`, it stays in Node when the working directory is not the workspace root. Like `clean`, it never
// answers on Windows or on a terminal, and not where `NODE_ENV`, `DEBUG`, `PAIL_LOG_LEVEL`
// or `CEREBRO_*` output settings could change what the status lines look like.
const secretsMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || !pailOutputIsDecidable(environment, args)) {
        return false;
    }

    if (
        ["debug", "test"].includes(environment.NODE_ENV)
        || environment.DEBUG !== undefined
        || environment.PAIL_LOG_LEVEL !== undefined
        || Object.keys(environment).some((key) => key.startsWith("CEREBRO_"))
    ) {
        return false;
    }

    let format;
    let quiet = false;
    let baseline = false;
    let index = 1;

    while (index < args.length) {
        if (args[index] === "--quiet" && !quiet) {
            quiet = true;
            index += 1;

            continue;
        }

        const given = optionValue(args, index, "--format");

        if (given === false || (given !== undefined && (format !== undefined || !["json", "sarif", "text"].includes(given[0])))) {
            return false;
        }

        if (given !== undefined) {
            [format, index] = given;

            continue;
        }

        const base = optionValue(args, index, "--baseline");

        if (!Array.isArray(base) || baseline) {
            return false;
        }

        baseline = true;
        [, index] = base;
    }

    return (format ?? "text") !== "text" || quiet;
};

// The flags `vis install` takes natively (`parse` in `install.rs`): each at most once, none of them with a value
// except `--filter`, and no package names (those run the `add` pipeline).
const INSTALL_FLAGS = [
    ["--ci"],
    ["-D", "--dev"],
    ["-P", "--prod"],
    ["-f", "--force"],
    ["--frozen-lockfile"],
    ["--no-frozen-lockfile"],
    ["--lockfile-only"],
    ["--no-optional"],
    ["--offline"],
    ["-r", "--recursive"],
    ["--run-scripts"],
    ["-s", "--silent"],
    ["-w", "--workspace-root"],
];

// Kept in `seen` when `--target latest` was read, which is `--latest`.
const TARGET_LATEST = "--target latest";

// Where the arguments continue after the `--filter` option at `flags[index]`: `undefined` when it is another
// argument, `-1` when its value is missing or looks like a flag.
const afterFilter = (flags, index) => {
    const flag = flags[index];

    if (flag.startsWith("--filter=")) {
        const inline = flag.slice("--filter=".length);

        return inline === "" || inline.startsWith("-") ? -1 : index + 1;
    }

    if (flag !== "-F" && flag !== "--filter") {
        return undefined;
    }

    const value = flags[index + 1];

    return value === undefined || value === "" || value.startsWith("-") ? -1 : index + 2;
};

// Whether the arguments after `install` / `i` are a shape the binary answers: the flags above, `--filter` with a value.
const installShapeIsNative = (flags) => {
    const seen = new Set();
    let index = 0;

    while (index < flags.length) {
        const next = afterFilter(flags, index);

        if (next === -1) {
            return false;
        }

        if (next !== undefined) {
            index = next;

            continue;
        }

        const flag = flags[index];
        const group = INSTALL_FLAGS.find((names) => names.includes(flag));

        if (group === undefined || seen.has(group)) {
            return false;
        }

        seen.add(group);
        index += 1;
    }

    // Node rejects these pairs with a usage error.
    const named = (...names) => names.some((name) => flags.includes(name));

    return !(named("-D", "--dev") && named("-P", "--prod")) && !(named("--frozen-lockfile") && named("--no-frozen-lockfile"));
};

// Whether the context lets `vis install` and `vis add` pass the binary's native gate (`install::setup` in
// `install.rs`): a CI context with no terminal, no colour the binary cannot decide and none of the variables that change which installer Node
// picks or what its output looks like. It stays in Node on Windows, where Node runs the package manager through a shell.
// `allowedMarshall` names the `MARSHALL_*` variables the command reads itself; any other one changes what Node does before it installs.
const installContextIsNative = (platform, environment, args, interactive, allowedMarshall = []) => {
    if (platform === "win32" || interactive || !inCi(environment) || !pailOutputIsDecidable(environment, args)) {
        return false;
    }

    return !(
        ["debug", "test"].includes(environment.NODE_ENV)
        || ["DEBUG", "PAIL_LOG_LEVEL", "VIS_INSTALLER", "VIS_MONOREPO_ROOT", "VIS_RUNTIME", "VIS_SECURITY_WARNINGS"].some((key) => environment[key] !== undefined)
        || Object.keys(environment).some((key) => key.startsWith("CEREBRO_") || (key.startsWith("MARSHALL_") && !allowedMarshall.includes(key)))
    );
};

// The `MARSHALL_*` variables `vis install` reads itself: each turns one policy of the lockfile check off (`VARIABLES` in
// `install_check.rs`).
const INSTALL_CHECK_VARIABLES = ["MARSHALL_DISABLE_MIN_RELEASE_AGE", "MARSHALL_DISABLE_PROVENANCE"];

// Whether `vis install` can pass the binary's native gate (`plan` in `install.rs`): the plain install in that
// context. Without `--offline` the lockfile check asks the registry (`prepare` in `install_check.rs`), so the environment
// must hold no proxy, CA or Node option, and the install must be frozen: `--no-frozen-lockfile` (without `--ci`) and
// `--lockfile-only` let the manager write the lockfile, whose check after the install is Node's. The binary re-checks
// everything, including the workspace root, the config, `package.json`, the lockfile and the `.npmrc`; this only skips
// the extra process when it would delegate anyway.
const installMayRunNatively = (platform, environment, args, interactive) => {
    if (!installContextIsNative(platform, environment, args, interactive, INSTALL_CHECK_VARIABLES) || !installShapeIsNative(args.slice(1))) {
        return false;
    }

    if (args.includes("--offline")) {
        return true;
    }

    const writesLockfile = (args.includes("--no-frozen-lockfile") && !args.includes("--ci")) || args.includes("--lockfile-only");

    return networkEnvironmentIsPlain(environment) && !writesLockfile;
};

// The flags `vis add` takes natively (`parse` in `add.rs`): each at most once, none of them with a value except
// `--filter`.
const ADD_FLAGS = [
    ["-D", "--save-dev"],
    ["-E", "--exact"],
    ["-O", "--save-optional"],
    ["-P", "--save-peer"],
    ["-g", "--global"],
    ["-w", "--workspace-root"],
    ["--workspace"],
    ["--run-scripts"],
    ["--no-marshall-check"],
    ["--no-socket-check"],
    ["--no-typosquat-check"],
];

// A package argument of the plain `name[@spec]` or `@scope/name[@spec]` shape (`parse_package_argument` in `add.rs`).
const ADD_PACKAGE = /^(?:@[a-z0-9][\w.~-]*\/)?[a-z0-9][\w.~-]*(?:@[\w.^~<>=*|+:/#,@-]+)?$/i;

// The `MARSHALL_DISABLE_*` variables of the marshalls the check of `vis add` runs (`disable_variables` in
// `native/cli/src/marshall_check/mod.rs`), which the binary reads; any other `MARSHALL_*` variable stays in Node.
const ADD_MARSHALL_VARIABLES = [
    "ARCHIVED_REPO",
    "AUTHOR",
    "DEPRECATION",
    "DOWNLOADS",
    "EXPIRED_DOMAINS",
    "METADATA",
    "NEW_BIN",
    "PACKAGE_AGE",
    "PROVENANCE",
    "S1NGULARITY",
].map((name) => `MARSHALL_DISABLE_${name}`);

// Whether the arguments after `add` are a shape the binary answers: plain packages first, then the flags above and
// `--filter` with a value.
const addShapeIsNative = (rest) => {
    const seen = new Set();
    let packages = 0;
    let filtered = false;
    let index = 0;

    while (index < rest.length) {
        const next = afterFilter(rest, index);

        if (next === -1) {
            return false;
        }

        if (next !== undefined) {
            filtered = true;
            index = next;

            continue;
        }

        const flag = rest[index];
        const group = ADD_FLAGS.find((names) => names.includes(flag));

        if (group === undefined) {
            // Node reads every word after `--filter` as another filter, so a package after one is no package.
            if (filtered || flag.startsWith("-") || !ADD_PACKAGE.test(flag)) {
                return false;
            }

            packages += 1;
            index += 1;

            continue;
        }

        if (seen.has(group)) {
            return false;
        }

        seen.add(group);
        index += 1;
    }

    return packages > 0;
};

// Whether `vis add` can pass the binary's native gate (`plan` in `add.rs`). The binary re-checks everything,
// including the packages against the typosquat blocklist; this only skips the extra process when it would delegate anyway.
// The native `add` has only been compared with Node's output where no colour is on, so any variable that can turn
// colour on keeps it in Node (the binary re-checks the colour level it finds).
const ADD_COLOUR_ENVIRONMENT = [
    "CLICOLOR_FORCE",
    "FORCE_COLOR",
    "COLORTERM",
    "TERM_PROGRAM",
    "TERMINAL_EMULATOR",
    "TEAMCITY_VERSION",
    "TF_BUILD",
    "PM2_HOME",
    "GITEA_ACTIONS",
    "CIRCLECI",
    "GITHUB_WORKFLOW",
    "GITHUB_ACTIONS",
    "TRAVIS",
    "APPVEYOR",
    "GITLAB_CI",
    "BUILDKITE",
    "DRONE",
    "CI_NAME",
];

const addColourIsPlain = (environment) => {
    const term = environment.TERM?.toLowerCase();

    return !ADD_COLOUR_ENVIRONMENT.some((key) => environment[key] !== undefined) && (term === undefined || term.includes("dumb") || term.includes("mono"));
};

// The flags of `vis check` the binary answers (`parse` in `native/cli/src/check/args.rs`): each flag at most once, `--include` and
// `--exclude` repeated, a package pattern, and nothing else. A word right after the value of `--include` or `--exclude` is left to
// Node, which reads it as another value of that option. `--ai`, `--ai-type`, `--security-config`, `--sync`, `--include-internal` and
// every flag written with `=` are Node's.
const CHECK_BOOLEANS = [["-D", "--dev"], ["-P", "--prod"], ["--peer"], ["--prerelease"], ["--exit-code"], ["--no-security"]];
const CHECK_VALUES = new Map([
    ["--format", ["table", "json", "minimal"]],
    ["--target", ["latest", "minor", "patch"]],
    ["-t", ["latest", "minor", "patch"]],
]);
const CHECK_PATTERN = /^[\u0021-\u007E]+$/;

// One token of `check`'s arguments: where to go on from and whether it was a value of `--include` or `--exclude`, or `undefined` when the
// token is not one the binary answers. `seen` holds the flags read so far.
const checkTokenStep = (rest, index, seen) => {
    const token = rest[index];

    if (token === "--include" || token === "--exclude") {
        const value = rest[index + 1];

        return value !== undefined && CHECK_PATTERN.test(value) && !value.startsWith("-") ? { multiValue: true, next: index + 2 } : undefined;
    }

    if (CHECK_VALUES.has(token)) {
        const group = token === "-t" ? "--target" : token;

        if (seen.has(group) || !CHECK_VALUES.get(token).includes(rest[index + 1])) {
            return undefined;
        }

        seen.add(group);

        return { multiValue: false, next: index + 2 };
    }

    if (token.startsWith("-")) {
        const names = CHECK_BOOLEANS.find((flag) => flag.includes(token));

        if (names === undefined || seen.has(names[0])) {
            return undefined;
        }

        seen.add(names[0]);

        return { multiValue: false, next: index + 1 };
    }

    return CHECK_PATTERN.test(token) ? { multiValue: false, next: index + 1 } : undefined;
};

const checkShapeIsNative = (rest) => {
    const seen = new Set();
    let afterMultiValue = false;
    let index = 0;

    while (index < rest.length) {
        // A word right after the value of `--include` or `--exclude` is another value of that option in Node.
        if (afterMultiValue && !rest[index].startsWith("-")) {
            return false;
        }

        const step = checkTokenStep(rest, index, seen);

        if (step === undefined) {
            return false;
        }

        ({ multiValue: afterMultiValue, next: index } = step);
    }

    // cerebro rejects the pair with an error of its own.
    return !(seen.has("-D") && seen.has("-P"));
};

// Whether `vis check` (and its aliases `c` and `outdated`) can pass the binary's native gate (`answer` in `native/cli/src/check/mod.rs`): the install
// context (a CI run off a terminal with no setting that changes Node's output), at the workspace root, with no colour the
// binary cannot decide and no proxy, CA file or Node option, since the run asks the registry. The binary re-checks everything,
// including the workspace, the config and the `.npmrc`; this only skips the extra process when it would delegate anyway.
const checkMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) =>
    installContextIsNative(platform, environment, args, interactive)
    && cwdIsRoot(environment, cwd, holdsMarker)
    && addColourIsPlain(environment)
    && networkEnvironmentIsPlain(environment)
    && checkShapeIsNative(args.slice(1));

// The marshall check asks the registry and other services, which needs the environment to lead `fetch` and the binary's
// client to the same servers the same way; `--no-marshall-check` makes no request.
const addMayRunNatively = (platform, environment, args, interactive) =>
    installContextIsNative(platform, environment, args, interactive, ADD_MARSHALL_VARIABLES)
    && addColourIsPlain(environment)
    && addShapeIsNative(args.slice(1))
    && (args.includes("--no-marshall-check") || networkEnvironmentIsPlain(environment));

// The flags `vis update` takes natively (`parse` in `update.rs`): each at most once, none of them with a value except
// `--filter`, `--format` and `--target`. The preview and `--no-catalog` are required, so the catalog and ecosystem
// paths and the manager's own run stay in Node. The second block holds the options the manager's own update never
// reads; both spellings of a negatable option are one group.
const UPDATE_FLAGS = [
    ["-d", "--dry-run"],
    ["--no-catalog"],
    ["-D", "--dev"],
    ["-P", "--prod"],
    ["-g", "--global"],
    ["-L", "--latest"],
    ["-r", "--recursive"],
    ["-w", "--workspace-root"],
    ["--no-optional"],
    ["--no-save"],
    ["--no-typosquat-check"],
    ["-y", "--yes"],
    ["--install", "--no-install"],
    ["--security", "--no-security"],
    ["--peer"],
    ["--changelog"],
    ["--prerelease"],
    ["-l", "--include-locked"],
    ["--no-marshall-check"],
    ["--no-actions"],
    ["--no-docker"],
    ["--no-gitlab"],
    ["--rollback"],
];

// The group a flag belongs to, by one of its names.
const updateFlag = (name) => UPDATE_FLAGS.find((names) => names.includes(name));

// The options with a value (`set_value` in `update.rs`): the names that take it as the next word or after `=`, and the
// values the binary reads.
const UPDATE_VALUES = new Map([
    ["--format", ["table", "json", "minimal"]],
    ["--target", ["latest", "minor", "patch"]],
    ["-t", ["latest", "minor", "patch"]],
]);

// Where the arguments continue after the `--filter` option at `rest[index]` (`update` has no short name for it):
// `undefined` when it is another argument, `-1` when its value is missing or looks like a flag.
const afterUpdateFilter = (rest, index) => {
    const word = rest[index];

    if (word !== "--filter" && !word.startsWith("--filter=")) {
        return undefined;
    }

    const value = word === "--filter" ? rest[index + 1] : word.slice("--filter=".length);

    if (value === undefined || value === "" || value.startsWith("-")) {
        return -1;
    }

    return word === "--filter" ? index + 2 : index + 1;
};

// Where the arguments continue after the `--format` or `--target` option at `rest[index]`: `undefined` when it is another
// argument, `-1` when its value is missing or not one the binary reads, or the option was given before (`group` is the
// name its first spelling is kept under in `seen`).
const afterUpdateValue = (rest, index, seen) => {
    const word = rest[index];
    const equals = word.indexOf("=");
    const name = equals === -1 ? word : word.slice(0, equals);

    if (!UPDATE_VALUES.has(name) || (equals !== -1 && name === "-t")) {
        return undefined;
    }

    const value = equals === -1 ? rest[index + 1] : word.slice(equals + 1);
    const group = name === "--format" ? "--format" : "--target";

    if (seen.has(group) || !UPDATE_VALUES.get(name).includes(value)) {
        return -1;
    }

    seen.add(group);

    if (group === "--target" && value === "latest") {
        seen.add(TARGET_LATEST);
    }

    return equals === -1 ? index + 2 : index + 1;
};

// One token of `update`'s arguments: where to go on from and whether it was a package, or `undefined` when the token is
// not one the binary answers. `seen` holds the flags and options read so far.
const updateStep = (rest, index, seen) => {
    const filterEnd = afterUpdateFilter(rest, index);

    if (filterEnd !== undefined) {
        if (filterEnd === -1 || seen.has("--filter")) {
            return undefined;
        }

        seen.add("--filter");

        return { next: filterEnd, package: false };
    }

    const afterValue = afterUpdateValue(rest, index, seen);

    if (afterValue !== undefined) {
        return afterValue === -1 ? undefined : { next: afterValue, package: false };
    }

    const word = rest[index];
    const group = updateFlag(word);

    if (group === undefined) {
        return word.startsWith("-") || !ADD_PACKAGE.test(word) ? undefined : { next: index + 1, package: true };
    }

    if (seen.has(group)) {
        return undefined;
    }

    seen.add(group);

    return { next: index + 1, package: false };
};

// The packages and flags of the arguments after `update` / `up`, or `undefined` where one of them is not the binary's.
const readUpdateArguments = (rest) => {
    const seen = new Set();
    let packages = 0;
    let index = 0;

    while (index < rest.length) {
        const step = updateStep(rest, index, seen);

        if (step === undefined) {
            return undefined;
        }

        index = step.next;
        packages += step.package ? 1 : 0;
    }

    return { packages, seen };
};

// Whether the arguments after `update` / `up` are a shape the binary answers (`shape` in `update.rs`): at most one
// `--filter` with a value, the flags above and plain packages, and then one of
// - `--rollback` without packages;
// - the preview with `--no-catalog` and at least one package (or every ecosystem switched off);
// - a blanket `--latest` (no packages, no preview, no `--yes`), whose refusal is coloured and so needs an environment
//   without colour.
const updateShapeIsNative = (rest, environment) => {
    const read = readUpdateArguments(rest);

    if (read === undefined) {
        return false;
    }

    const { packages, seen } = read;
    const has = (name) => seen.has(updateFlag(name));

    if ((has("--dev") && has("--prod")) || (has("--latest") && seen.has("--target"))) {
        return false;
    }

    // The restore reads none of the other flags, and takes no package.
    if (has("--rollback")) {
        return packages === 0;
    }

    if (has("--dry-run")) {
        // Without a package Node scans the ecosystems, unless all three are switched off.
        return has("--no-catalog") && (packages > 0 || ["--no-actions", "--no-docker", "--no-gitlab"].every((name) => has(name)));
    }

    return packages === 0 && (has("--latest") || seen.has(TARGET_LATEST)) && !has("--yes") && addColourIsPlain(environment);
};

// Whether `vis update` / `vis up` can pass the binary's native gate (`plan` in `update.rs`): a shape above in the context
// `vis install` needs. The binary re-checks everything, including the workspace root, the config, the packages (or
// `package.json`) against the typosquat blocklist and the manager's version.
const updateMayRunNatively = (platform, environment, args, interactive) =>
    installContextIsNative(platform, environment, args, interactive) && updateShapeIsNative(args.slice(1), environment);

// A word of `vis info` the binary passes through (`is_plain_word` in `native/cli/src/info.rs`): the package, then the fields.
const INFO_WORD = /^[a-z@][\w@/.~^<>=*|+:#,-]*$/i;

// Whether `vis info` / `vis view` can pass the binary's native gate (`plan` in `info.rs`): plain words, at least one, and
// `--json` at most once, in the context `vis install` needs. The binary re-checks everything, including the workspace
// root, the config and the installer; this only skips the extra process when it would delegate anyway.
const infoMayRunNatively = (platform, environment, args, interactive) => {
    if (!installContextIsNative(platform, environment, args, interactive)) {
        return false;
    }

    const flags = args.slice(1);
    const words = flags.filter((flag) => flag !== "--json");

    return flags.length - words.length <= 1 && words.length > 0 && words.every((word) => INFO_WORD.test(word) && word !== "true" && word !== "false");
};

// The flags `vis dlx` takes natively (`parse` in `dlx.rs`), each at most once.
const DLX_FLAGS = [["--no-info"], ["-y", "--yes"], ["--offline"], ["-s", "--silent"], ["-c", "--shell-mode"]];

// The words of `vis dlx`, its `-p` packages and its flags, or `undefined` for a shape the binary does not answer: no other
// flag, no `--`, and `-p <word>` directly followed by another flag, because the option takes every word up to the next one.
const dlxShape = (rest) => {
    const shape = { flags: new Set(), packages: [], words: [] };
    const isFlag = (token) => token === "-p" || token === "--package" || DLX_FLAGS.some((names) => names.includes(token));

    for (let index = 0; index < rest.length; index += 1) {
        const token = rest[index];

        if (token === "-p" || token === "--package") {
            const [value, after] = [rest[index + 1], rest[index + 2]];

            if (value === undefined || value === "" || value.startsWith("-") || after === undefined || !isFlag(after)) {
                return undefined;
            }

            shape.packages.push(value);
            index += 1;
        } else if (token.startsWith("-")) {
            const group = DLX_FLAGS.find((names) => names.includes(token));

            if (group === undefined || shape.flags.has(group[0])) {
                return undefined;
            }

            shape.flags.add(group[0]);
        } else {
            shape.words.push(token);
        }
    }

    return shape.words.length > 0 ? shape : undefined;
};

// Whether `vis dlx` can pass the binary's native gate (`plan` in `dlx.rs`): the shapes above, and an environment that
// leaves the installer and Node's output alone. The first-run gate is the binary's to decide (it does nothing with
// `--no-info`, `--yes`, CI or a stream that is not a terminal, and on a terminal it looks the package up and answers only
// for a version already approved), and so are the lockfiles, `packageManager` pins and `aube` on `PATH`; this only skips
// the extra process for a shape the binary would delegate anyway. The lean entry reads no config and no workspace root,
// and prints nothing of its own.
const dlxMayRunNatively = (platform, environment, args) => {
    if (
        platform === "win32"
        || nodeWarnsAboutColour(environment)
        || ["DEBUG", "VIS_INSTALLER", "VIS_RUNTIME"].some((key) => environment[key] !== undefined)
        || Object.keys(environment).some((key) => key.startsWith("CEREBRO_"))
    ) {
        return false;
    }

    return dlxShape(args.slice(1)) !== undefined;
};

// Whether `vis sync ci-workflow` can pass the binary's native gate (`native_root` and `parse` in
// `ci_workflow/mod.rs`): the generator and its `--check`, with `--check` at most once and any number of
// `--provider` values. The binary re-checks everything, including the config, the providers and the
// workspace; this only skips the extra process when it would delegate anyway. Like `secrets`, it stays in
// Node when the working directory is not the workspace root, on Windows, on a terminal, and where
// `NODE_ENV`, `DEBUG`, `PAIL_LOG_LEVEL` or `CEREBRO_*` output settings could change the log lines.
const syncCiWorkflowMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || !colourIsDecidable(environment, args)) {
        return false;
    }

    if (
        ["debug", "test"].includes(environment.NODE_ENV)
        || environment.DEBUG !== undefined
        || environment.PAIL_LOG_LEVEL !== undefined
        || Object.keys(environment).some((key) => key.startsWith("CEREBRO_"))
    ) {
        return false;
    }

    let check = false;
    let index = 2;

    while (index < args.length) {
        if (args[index] === "--check" && !check) {
            check = true;
            index += 1;

            continue;
        }

        const given = optionValue(args, index, "--provider");

        if (!Array.isArray(given)) {
            return false;
        }

        [, index] = given;
    }

    return true;
};

// The flags `vis sort-package-json` takes natively (`parse` in `sort_package_json/mod.rs`): the boolean ones at most
// once each, and the ones with a value (`--name value` or `--name=value`, the value neither empty nor a flag). The
// list flags may repeat, the other two may not.
const SORT_PACKAGE_JSON_BOOLEAN_FLAGS = [
    ["--check", "-c"],
    ["--sort-scripts"],
    ["--no-editorconfig"],
    ["--no-final-newline"],
    ["--no-format-bugs"],
    ["--no-format-repository"],
    ["--no-sort-exports"],
];
const SORT_PACKAGE_JSON_LIST_FLAGS = ["--ignore", "--sort-order", "--unsorted"];
const SORT_PACKAGE_JSON_SINGLE_FLAGS = ["--indent", "--line-ending"];

// The flag at `flags[index]`: its name and the index after it (and its value), or `undefined` when the binary does not take it.
const sortPackageJsonFlagAt = (flags, index) => {
    const booleanFlag = SORT_PACKAGE_JSON_BOOLEAN_FLAGS.find((names) => names.includes(flags[index]));

    if (booleanFlag !== undefined) {
        return [booleanFlag[0], index + 1];
    }

    for (const name of [...SORT_PACKAGE_JSON_LIST_FLAGS, ...SORT_PACKAGE_JSON_SINGLE_FLAGS]) {
        const given = optionValue(flags, index, name);

        if (Array.isArray(given)) {
            return [name, given[1]];
        }
    }

    return undefined;
};

const sortPackageJsonShapeIsNative = (flags) => {
    const seen = new Set();
    let index = 0;

    while (index < flags.length) {
        const flag = sortPackageJsonFlagAt(flags, index);

        if (flag === undefined || (seen.has(flag[0]) && !SORT_PACKAGE_JSON_LIST_FLAGS.includes(flag[0]))) {
            return false;
        }

        seen.add(flag[0]);
        [, index] = flag;
    }

    return true;
};

// Whether `vis sort-package-json` can pass the binary's native gate (`context` and `parse` in
// `sort_package_json/mod.rs`): a pnpm workspace whose root is the working directory, in a CI context off a terminal,
// with no `vis.config`, and none of the variables that change what pail prints. The binary re-checks everything,
// including the workspace patterns, the ignore files and every file's JSON; this only skips the extra process when it
// would delegate anyway. It stays in Node on Windows.
const sortPackageJsonMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || !pailOutputIsDecidable(environment, args)) {
        return false;
    }

    if (
        ["debug", "test"].includes(environment.NODE_ENV)
        || environment.DEBUG !== undefined
        || environment.PAIL_LOG_LEVEL !== undefined
        || Object.keys(environment).some((key) => key.startsWith("CEREBRO_"))
    ) {
        return false;
    }

    return sortPackageJsonShapeIsNative(args.slice(1));
};

// The flags `vis sbom` takes natively (`parse` in `native/cli/src/sbom/mod.rs`): each at most once, `--format` only as
// `json` or `xml` in either case (Node lowercases it), `--include-dev` without a value, `--focus` and `--output` with one.
// `--output` is `-` (stdout) or a plain path.
const SBOM_FLAGS = new Set(["--focus", "--format", "--include-dev", "--output"]);
const SBOM_FORMAT = /^(?:json|xml)$/i;

// The value of `--name value` or `--name=value` at `flags[index]` as `[value, next index]`, or `false` when it is missing,
// empty or looks like a flag; `-` is a value here, unlike in `optionValue`.
const sbomValue = (flags, index, name) => {
    const inline = flags[index] !== name;
    const value = inline ? flags[index].slice(name.length + 1) : flags[index + 1];

    return value === undefined || value === "" || (value !== "-" && value.startsWith("-")) ? false : [value, inline ? index + 1 : index + 2];
};

const SBOM_PRINTABLE_ASCII = /^[\u0021-\u007E]+$/;
const LEADING_SLASH = /^\//;

// A path `resolve` of `@visulima/path` leaves as typed: printable ASCII, no `\\`, one leading `/` at most (it folds `//a` into
// `/a`), no empty, `.` or `..` segment, no trailing `/`.
const sbomOutputIsPlain = (output) =>
    output === "-"
    || (SBOM_PRINTABLE_ASCII.test(output) && !output.includes("\\") && !output.startsWith("//") && !output.endsWith("/") && output.replace(LEADING_SLASH, "").split("/").every((segment) => segment !== "" && segment !== "." && segment !== ".."));

const sbomValueIsNative = (name, value) => {
    if (name === "--format") {
        return SBOM_FORMAT.test(value);
    }

    if (name === "--output") {
        return sbomOutputIsPlain(value);
    }

    return [...value].every((character) => character.codePointAt(0) < 128);
};

// The output path of the arguments after `sbom` when they are a native shape, else `undefined`. Without `--output` it is
// a file name (the `.json` one, whichever format): only `-` makes a difference to the caller.
const sbomOutput = (flags) => {
    const seen = new Set();
    let output = "sbom.cdx.json";
    let index = 0;

    while (index < flags.length) {
        const name = flags[index].startsWith("--") ? flags[index].split("=")[0] : flags[index];

        if (!SBOM_FLAGS.has(name) || seen.has(name)) {
            return undefined;
        }

        seen.add(name);

        if (name === "--include-dev") {
            if (flags[index] !== name) {
                return undefined;
            }

            index += 1;

            continue;
        }

        const given = sbomValue(flags, index, name);

        if (given === false || !sbomValueIsNative(name, given[0])) {
            return undefined;
        }

        output = name === "--output" ? given[0] : output;
        [, index] = given;
    }

    return output;
};

// Whether `vis sbom` can pass the binary's native gate (`answer` and `context` in `sbom/mod.rs`): the JSON or XML BOM at the
// workspace root, in a CI context off a terminal, written to a file (where pail's layout has to be decidable) or to stdout.
// Like `secrets`, it stays in Node on Windows, when the working directory is not the workspace root, and where `NODE_ENV`,
// `DEBUG`, `PAIL_LOG_LEVEL` or `CEREBRO_*` output settings could change the log lines. The binary re-checks everything,
// including the lockfile, the config and the other ecosystems' files; this only skips the extra process when it would delegate anyway.
const sbomMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    if (
        ["debug", "test"].includes(environment.NODE_ENV)
        || environment.DEBUG !== undefined
        || environment.PAIL_LOG_LEVEL !== undefined
        || Object.keys(environment).some((key) => key.startsWith("CEREBRO_"))
    ) {
        return false;
    }

    const output = sbomOutput(args.slice(1));

    return output !== undefined && (output === "-" || pailOutputIsDecidable(environment, args));
};

// Whether `vis graph` can pass the binary's native gate (`parse` in `graph_view.rs`): the ASCII, DOT and JSON
// graph, with `--format`/`-f` and `--depth`/`-d` at most once each, in a CI context off a terminal with no output setting
// (`NODE_ENV`, `DEBUG`, `PAIL_LOG_LEVEL`, `CEREBRO_*`) that changes what the logger prints. `html`, `--output`
// and every other flag stay in Node. The binary re-checks everything, so this only skips the extra process when it
// would delegate anyway. A workspace with a `vis.config` takes the same gate: the launcher does not look at the config, because the
// binary reads a literal one itself (`config_workspace.rs`), answers the keys it has shown cannot change the projects or their edges
// (`projectIgnore` is applied), and hands every other config, and a run from a project directory, to Node.
const GRAPH_FORMATS = new Set(["ascii", "dot", "json", "tui"]);
const GRAPH_DEPTH = /^\d+$/;
const GRAPH_FLAGS = new Map([
    ["--depth", "depth"],
    ["--format", "format"],
    ["-d", "depth"],
    ["-f", "format"],
]);

// The `[kind, value, next index]` of the graph option at `args[index]`, with its value after a space or an `=` (the
// short names take a space only), or `undefined` when it is no graph option.
const graphOption = (args, index) => {
    const argument = args[index];
    const equals = argument.startsWith("--") ? argument.indexOf("=") : -1;
    const kind = GRAPH_FLAGS.get(equals === -1 ? argument : argument.slice(0, equals));

    if (kind === undefined) {
        return undefined;
    }

    return equals === -1 ? [kind, args[index + 1], index + 2] : [kind, argument.slice(equals + 1), index + 1];
};

const graphMayRunNatively = (platform, environment, args, interactive) => {
    if (interactive || !inCi(environment) || nodeWarnsAboutColour(environment) || !outputSettingsAreDefault(environment)) {
        return false;
    }

    const seen = new Set();
    let index = 1;

    while (index < args.length) {
        const option = graphOption(args, index);

        if (option === undefined) {
            return false;
        }

        const [kind, value, next] = option;

        if (seen.has(kind) || !(kind === "format" ? GRAPH_FORMATS.has(value) : GRAPH_DEPTH.test(value))) {
            return false;
        }

        seen.add(kind);
        index = next;
    }

    return true;
};

// The flags `vis optimize` takes natively (`parse` in `optimize/mod.rs`): the boolean ones and `--format table|json`, each at
// most once (`-d` is `--dry-run`).
const OPTIMIZE_BOOLEAN_FLAGS = [["--dry-run", "-d"], ["--pin"], ["--prod"], ["--no-install"]];

// The flag at `flags[index]`: its name and the index after it (and its value), or `undefined` when the binary does not take it.
const optimizeFlagAt = (flags, index) => {
    const booleanFlag = OPTIMIZE_BOOLEAN_FLAGS.find((names) => names.includes(flags[index]));

    if (booleanFlag !== undefined) {
        return [booleanFlag[0], index + 1];
    }

    const given = optionValue(flags, index, "--format");

    return Array.isArray(given) && ["json", "table"].includes(given[0]) ? ["--format", given[1]] : undefined;
};

const optimizeShapeIsNative = (flags) => {
    const seen = new Set();
    let index = 0;

    while (index < flags.length) {
        const flag = optimizeFlagAt(flags, index);

        if (flag === undefined || seen.has(flag[0])) {
            return false;
        }

        seen.add(flag[0]);
        [, index] = flag;
    }

    return true;
};

// Whether `vis optimize` can pass the binary's native gate (`parse` and `context` in `optimize/mod.rs`): the report without a
// terminal, for a pnpm, npm or yarn workspace, in a CI context, and none of the variables that change what pail prints. The
// report names no path, so the working directory may be the root or a directory below it; the binary finds the root. It re-checks
// everything, including the root, the `vis.config` (absent, or a literal Node loads without a word), the workspace patterns,
// the manifests and the package manager; this only skips the extra process when it would delegate anyway. It stays in Node on
// Windows.
const optimizeMayRunNatively = (platform, environment, args, interactive) => {
    if (platform === "win32" || interactive || !inCi(environment) || !pailOutputIsDecidable(environment, args)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && optimizeShapeIsNative(args.slice(1));
};

// The flags `vis release next-version` takes natively (`parse` in `release/next_version.rs`): `--json`, `--package <name>` and
// `--channel <branch>`, each at most once, with the value after a space or an `=`. `--print-config`, `--first-release` and
// every other flag stay in Node.
const releaseNextVersionFlagAt = (flags, index) => {
    if (flags[index] === "--json") {
        return ["--json", index + 1];
    }

    for (const name of ["--channel", "--package"]) {
        const given = optionValue(flags, index, name);

        if (given !== undefined) {
            return given === false ? undefined : [name, given[1]];
        }
    }

    return undefined;
};

const releaseNextVersionShapeIsNative = (flags) => {
    const seen = new Set();
    let index = 0;

    while (index < flags.length) {
        const flag = releaseNextVersionFlagAt(flags, index);

        if (flag === undefined || seen.has(flag[0])) {
            return false;
        }

        seen.add(flag[0]);
        [, index] = flag;
    }

    return true;
};

// Whether `vis release next-version` can pass the binary's native gate (`answer` in `release/next_version.rs`): the printer of the
// pending plan, for a pnpm workspace in a CI context off a terminal, none of the variables that change what pail prints and no
// colour flag. The binary re-checks everything (the root, the `vis.config` and its `release` keys, the workspace files, the
// manifests, the change files and `pre.json`, the collation) and hands every other shape to Node before it prints a byte; this only
// skips the extra process when it would delegate anyway. It stays in Node on Windows.
const releaseNextVersionMayRunNatively = (platform, environment, args, interactive) => {
    if (platform === "win32" || interactive || !inCi(environment) || !pailOutputIsDecidable(environment, args)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && releaseNextVersionShapeIsNative(args.slice(2));
};

// The flags `vis release status` and `vis release plan` take natively (`parse` in `release/status.rs`): `--json` (status
// only) and the value options of `values`, each at most once, with the value after a space or an `=`. `--print-config`,
// `--interactive`, `--write` and every other flag stay in Node.
const releasePlanFlagAt = (flags, index, values, jsonAllowed) => {
    if (jsonAllowed && flags[index] === "--json") {
        return ["--json", index + 1];
    }

    for (const name of values) {
        const given = optionValue(flags, index, name);

        if (given !== undefined) {
            return given === false ? undefined : [name, given[1]];
        }
    }

    return undefined;
};

const releasePlanShapeIsNative = (flags, values, jsonAllowed) => {
    const seen = new Set();
    let index = 0;

    while (index < flags.length) {
        const flag = releasePlanFlagAt(flags, index, values, jsonAllowed);

        if (flag === undefined || seen.has(flag[0])) {
            return false;
        }

        seen.add(flag[0]);
        [, index] = flag;
    }

    return true;
};

// Whether a `release` command that prints the pending plan can pass the binary's native gate (`answer` in `release/status.rs` and
// `release/ci_plan.rs`): a pnpm workspace in a CI context off a terminal, none of the variables that change what pail prints and no
// colour flag. The binary re-checks everything (the root, the `vis.config` and its `release` keys, the workspace files, the manifests,
// the change files, `pre.json`, the collation, `$GITHUB_OUTPUT`) and hands every other shape to Node before it prints a byte; this
// only skips the extra process when it would delegate anyway. It stays in Node on Windows.
const releasePlanMayRunNatively = (platform, environment, args, interactive, shapeIsNative) => {
    if (platform === "win32" || interactive || !inCi(environment) || !pailOutputIsDecidable(environment, args)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && shapeIsNative;
};

// The variables that can make `npmUsesOidc` true (`version-actions/auth.ts`): `buildContext` then runs `npm --version` for a
// `check` that does not skip the registry lookup, and may fail the run. `release/check.rs` keeps the same list.
const RELEASE_OIDC_VARIABLES = ["ACTIONS_ID_TOKEN_REQUEST_URL", "NPM_ID_TOKEN"];

// Whether `vis release check` (not `--strict`) can pass the binary's native gate (`answer` in `release/check.rs`): no flag or one
// `--no-fail`, a pnpm workspace in a CI context off a terminal, none of the variables that change what pail prints, no colour
// flag, and none of the OIDC variables. The binary re-checks everything, the `release` keys of the resolver and the catalog
// included; this only skips the extra process when it would delegate anyway. It stays in Node on Windows.
const releaseCheckMayRunNatively = (platform, environment, args, interactive) => {
    if (platform === "win32" || interactive || !inCi(environment) || !pailOutputIsDecidable(environment, args)) {
        return false;
    }

    const flags = args.slice(2);

    return outputSettingsAreDefault(environment) && !RELEASE_OIDC_VARIABLES.some((name) => environment[name] !== undefined) && (flags.length === 0 || (flags.length === 1 && flags[0] === "--no-fail"));
};

// Whether `vis release changelog` can pass the binary's native gate (`answer` in `release/changelog/command.rs`): `--json`,
// `--channel <branch>` and `--filter <csv>`, each at most once (the flags `status` takes, less `--bump`), a pnpm workspace in a CI
// context off a terminal, none of the variables that change what pail prints, no colour flag, and none of the OIDC variables (the
// command does not skip the registry lookup, like `check`). The binary re-checks everything, and answers only the default
// formatter (`changelog` absent, `"default"`, `false` or a `["default", {…}]` tuple it can read); every other value of the key,
// the change files whose meta lines it does not read exactly and any text outside what the plain logger is proved for go to Node
// before a byte is printed. It stays in Node on Windows.
const releaseChangelogMayRunNatively = (platform, environment, args, interactive) =>
    !RELEASE_OIDC_VARIABLES.some((name) => environment[name] !== undefined)
    && releasePlanMayRunNatively(platform, environment, args, interactive, releasePlanShapeIsNative(args.slice(2), ["--channel", "--filter"], true));

// Bare `vis release` prints the help of the command, like `vis help release`; the binary answers it for no flag or the two colour
// flags and hands every other argument to Node.
const releaseIsBare = (args) => args.slice(1).every((argument) => argument === "--color" || argument === "--no-color");

// Whether `vis security list` can pass the binary's native gate (`args_are_native` and `context` in `security_list/mod.rs`):
// `--json` and nothing else, for a pnpm workspace whose root is the working directory, in a CI context. The command prints no
// pail line in this form, so the colour and width of pail do not matter, but the Node runtime's own colour warning does. The
// binary re-checks everything, including the config, the package manager and every manifest under `node_modules`.
const securityListMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && args.length === 3 && args[2] === "--json";
};

// Whether `vis security sync` can pass the binary's native gate (`parse` and `answer` in `security_sync/mod.rs`): the two skip
// flags, each at most once and in either order, for a pnpm workspace whose root is the working directory, in a CI context off a
// terminal with a pail layout the environment decides. The command rewrites `pnpm-workspace.yaml` and `package.json` and prints pail
// lines. The binary re-checks everything, including the config, the files and whether each line fits one line of the layout (a run
// it cannot reproduce goes to Node before anything is printed or written); this only skips the extra process when it would
// delegate anyway. It stays in Node on Windows.
const SECURITY_SYNC_FLAGS = new Set(["--skip-allow-builds", "--skip-min-release-age"]);

const securitySyncArgsAreNative = (args) => {
    const flags = args.slice(2);

    return flags.every((flag) => SECURITY_SYNC_FLAGS.has(flag)) && new Set(flags).size === flags.length;
};

const securitySyncMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || !pailOutputIsDecidable(environment, args)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && securitySyncArgsAreNative(args);
};

// Whether `vis init` can pass the binary's native gate (`parse` and `answer` in `init.rs`): the flags that ask nothing, each spelled
// exactly and given once, in a CI context off a terminal at the root of a pnpm workspace. The binary also hands the run to Node when
// stdin is a terminal (Node then asks its questions), which the launcher does not see, and re-checks everything else (the package
// manager, an existing config, the files it would merge into); this only skips the extra process when it would delegate anyway.
// `--yes` is not an `init` option, `--interactive` and any other editor than `vscode` stay in Node. Windows stays in Node.
const INIT_FLAGS = new Set(["--agent", "--force", "--no-interactive", "--schema", "--sync-native"]);

const initArgsAreNative = (args) => {
    const flags = args.slice(1);
    const seen = new Set();

    for (let index = 0; index < flags.length; index += 1) {
        let flag = flags[index];

        if (flag === "--editor" && flags[index + 1] === "vscode") {
            index += 1;
        } else if (flag !== "--editor=vscode" && !INIT_FLAGS.has(flag)) {
            return false;
        }

        flag = flag.startsWith("--editor") ? "--editor" : flag;

        if (seen.has(flag)) {
            return false;
        }

        seen.add(flag);
    }

    return true;
};

const initMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || !pailOutputIsDecidable(environment, args)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && initArgsAreNative(args);
};

// Whether `vis security verify-lockfile` can pass the binary's native gate (`parse` and `answer` in `security_verify_lockfile.rs`):
// `--offline` and `--json`, each at most once and in either order, for a pnpm workspace whose root is the working directory, in a CI
// context off a terminal. The text form also needs a pail layout the environment decides; the JSON form prints no pail line, but the
// Node runtime's own colour warning still matters. Without `--offline` the policies ask the registry, so the environment must hold no
// proxy, CA or Node option either (a request Node's `fetch` and the binary's client would send differently). The binary re-checks
// everything, including the config, the lockfile and every answer of the registry; this only skips the extra process when it would
// delegate anyway.
const VERIFY_LOCKFILE_FLAGS = new Set(["--json", "--offline"]);

const securityVerifyLockfileMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    const flags = args.slice(2);

    if (!flags.every((flag) => VERIFY_LOCKFILE_FLAGS.has(flag)) || new Set(flags).size !== flags.length) {
        return false;
    }

    return (
        outputSettingsAreDefault(environment)
        && (flags.includes("--offline") || networkEnvironmentIsPlain(environment))
        && (flags.includes("--json") || pailOutputIsDecidable(environment, args))
    );
};

// Whether `vis security keys-refresh` can pass the binary's native gate (`parse` and `answer` in `keys_refresh.rs`): `--json` and
// `--clear`, each at most once and in either order, for a pnpm workspace whose root is the working directory, in a CI context off a
// terminal, with no proxy, CA or Node option in the environment. The JSON form prints no pail line, so the colour and width of pail
// do not matter, but the Node runtime's own colour warning does; the text form prints one pail line and needs a layout the
// environment decides. The binary re-checks everything, including the key URL, the cache file and the answer (a run it cannot
// reproduce goes to Node before anything is printed or written).
const KEYS_REFRESH_FLAGS = new Set(["--clear", "--json"]);

const keysRefreshArgsAreNative = (environment, args) => {
    const flags = args.slice(2);

    return flags.every((flag) => KEYS_REFRESH_FLAGS.has(flag)) && new Set(flags).size === flags.length && (flags.includes("--json") || pailOutputIsDecidable(environment, args));
};

// The flags of `vis attest` (`parse` in `attest/mod.rs`): `--name value` or `--name=value` for the values, `--name` for the
// switches, each at most once, and plain words. A value that is empty or starts with a dash, any other flag and `--` are not.
const attestFlag = (shape, rest, index, values, switches) => {
    const [name, ...inline] = rest[index].slice(2).split("=");

    if (switches.includes(name)) {
        if (inline.length > 0 || shape.switches.has(name)) {
            return undefined;
        }

        shape.switches.add(name);

        return index + 1;
    }

    const value = inline.length > 0 ? inline.join("=") : rest[index + 1];

    if (!values.includes(name) || shape.values.has(name) || value === undefined || value === "" || value.startsWith("-")) {
        return undefined;
    }

    shape.values.set(name, value);

    return inline.length > 0 ? index + 1 : index + 2;
};

const attestShape = (rest, values, switches) => {
    const shape = { switches: new Set(), values: new Map(), words: [] };
    let index = 0;

    while (index < rest.length) {
        const token = rest[index];

        if (!token.startsWith("-")) {
            shape.words.push(token);
            index += 1;

            continue;
        }

        index = token.startsWith("--") ? attestFlag(shape, rest, index, values, switches) : undefined;

        if (index === undefined) {
            return undefined;
        }
    }

    return shape;
};

const ATTEST_FORMATS = ["json", "ndjson", "table"];

// Whether `vis attest <subject>` can pass the binary's native gate (`answer` in `attest/emit.rs`): the run that has no ambient OIDC
// token, so Node hashes the artifact and skips signing. A run that signs, `--require-signing` and the failures stay in Node. The
// binary re-checks everything, including the subject and the workspace.
const attestEmitShapeIsNative = (environment, rest) => {
    const shape = attestShape(rest, ["format", "output", "predicate"], ["require-signing"]);

    return shape !== undefined
        && shape.words.length === 1
        && shape.words[0] !== "verify"
        && !shape.switches.has("require-signing")
        && ["slsaProvenance", undefined].includes(shape.values.get("predicate"))
        && [undefined, ...ATTEST_FORMATS].includes(shape.values.get("format"))
        && environment.CI !== "true"
        && environment.ACTIONS_ID_TOKEN_REQUEST_URL === undefined
        && environment.SIGSTORE_ID_TOKEN === undefined;
};

// `vis attest <subject>`, in a CI context off a terminal at the root of a pnpm workspace, with no proxy, CA or Node option in
// the environment. `vis attest verify` is not here: attestation verification has one implementation, the Node one.
const attestMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || !pailOutputIsDecidable(environment, args)) {
        return false;
    }

    if (!outputSettingsAreDefault(environment) || !networkEnvironmentIsPlain(environment)) {
        return false;
    }

    return attestEmitShapeIsNative(environment, args.slice(1));
};

const keysRefreshMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && networkEnvironmentIsPlain(environment) && keysRefreshArgsAreNative(environment, args);
};

// Whether `vis inspect` can pass the binary's native gate (`parse` in `inspect/args.rs`, `answer` in `inspect/mod.rs`): one package
// in the plain shape of a registry name and spec, `--json`, and `--strict` and `--only <list>` at most once, for a pnpm workspace
// whose root is the working directory, in a CI context off a terminal, with no proxy, CA or Node option in the environment.
// Every marshall is the binary's (`author`, `provenance`, `s1ngularity`, `newBin` and `metadata` read the packument, `downloads` asks the
// registry's download API, `archivedRepo` asks GitHub, `signatures` verifies the registry's signatures and `expiredDomains` asks a DNS
// resolver), so which ones a run executes (`--only`, or all but `signatures`, less the ones `MARSHALL_DISABLE_*` turns off) is for the
// binary to read. It re-checks everything, including the registry and the packument, and hands to Node a run it cannot reproduce.
const INSPECT_MARSHALLS = new Set(["archivedRepo", "author", "downloads", "expiredDomains", "metadata", "newBin", "provenance", "s1ngularity", "signatures"]);
const INSPECT_NAME = /^(?:@[a-z0-9][a-z0-9._-]*\/)?[a-z0-9][a-z0-9._-]*$/;
const INSPECT_SPEC = /^[\w.+-]*$/;
const INSPECT_ONLY = /^[\da-z,]+$/i;

const inspectPackageIsNative = (token) => {
    const separator = token.indexOf("@", 1);
    const name = separator === -1 ? token : token.slice(0, separator);
    const spec = separator === -1 ? "" : token.slice(separator + 1);

    return INSPECT_NAME.test(name) && INSPECT_SPEC.test(spec);
};

const inspectOnlyIsNative = (value) => value !== undefined && INSPECT_ONLY.test(value) && value.split(",").every((entry) => INSPECT_MARSHALLS.has(entry));

// `--only <list>` once and valid, or not at all; the arguments without it.
const inspectWithoutOnly = (rest) => {
    const only = rest.indexOf("--only");

    if (only === -1) {
        return { others: rest };
    }

    if (!inspectOnlyIsNative(rest[only + 1]) || rest.includes("--only", only + 1)) {
        return undefined;
    }

    return { list: rest[only + 1].split(","), others: [...rest.slice(0, only), ...rest.slice(only + 2)] };
};

const inspectFlagsAreNative = (others) => {
    const flags = others.filter((token) => token.startsWith("-"));
    const packages = others.filter((token) => !token.startsWith("-"));

    return packages.length === 1 && inspectPackageIsNative(packages[0]) && flags.includes("--json") && new Set(flags).size === flags.length && flags.every((flag) => flag === "--json" || flag === "--strict");
};

const inspectArgsAreNative = (args) => {
    const parsed = inspectWithoutOnly(args.slice(1));

    return parsed !== undefined && inspectFlagsAreNative(parsed.others);
};

const inspectMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && networkEnvironmentIsPlain(environment) && inspectArgsAreNative(args);
};

// The flags `vis audit` takes natively (`parse_format` in `native/cli/src/audit/mod.rs`): `--format json`, `sarif`, `junit`,
// `gitlab` or `csaf` and `--policies none` (the default config runs the `publisherChange` policy, which asks the registry)
// and, at most once each, `--severity` and `--fail-on` with one of the four levels, and `--exit-code`; the binary maps each
// record of OSV's answer as the handler does (`mapOsvVuln`), keeps the packages with a finding at `--severity` or above, prints
// the document and ends with the status the gates give. A record it does not read exactly (a field of another type, a letter
// `toUpperCase` folds) goes to Node before anything is printed. `table` (a live progress view) and `cyclonedx-vex` (a random
// serial number and the whole bill of materials) stay Node's.
const AUDIT_LEVELS = new Set(["critical", "high", "low", "medium"]);
const AUDIT_FORMATS = new Set(["csaf", "gitlab", "json", "junit", "sarif"]);

const AUDIT_VALUES = new Map([
    ["--fail-on", (value) => AUDIT_LEVELS.has(value)],
    ["--format", (value) => AUDIT_FORMATS.has(value)],
    ["--policies", (value) => value === "none"],
    ["--severity", (value) => AUDIT_LEVELS.has(value)],
]);

// The flag at `flags[index]` as its name and the index after it (and its value), or `undefined` when the binary does not take it.
const auditFlagAt = (flags, index) => {
    const argument = flags[index];
    const equals = argument.startsWith("--") ? argument.indexOf("=") : -1;
    const name = equals === -1 ? argument : argument.slice(0, equals);

    if (name === "--exit-code") {
        return equals === -1 ? { name, next: index + 1 } : undefined;
    }

    const value = equals === -1 ? flags[index + 1] : argument.slice(equals + 1);
    const accepted = AUDIT_VALUES.get(name)?.(value) ?? false;

    return accepted ? { name, next: index + (equals === -1 ? 2 : 1) } : undefined;
};

const auditArgsAreNative = (flags) => {
    const seen = new Set();
    let index = 0;

    while (index < flags.length) {
        const flag = auditFlagAt(flags, index);

        if (flag === undefined || seen.has(flag.name)) {
            return false;
        }

        seen.add(flag.name);
        index = flag.next;
    }

    return seen.has("--format") && seen.has("--policies");
};

// Whether `vis audit` can pass the binary's native gate (`parse_format` and `answer` in `audit/mod.rs`): `--format json|sarif|junit|gitlab|csaf
// --policies none` for a pnpm workspace whose root is the working directory, in a CI context off a terminal, with no proxy, CA or Node
// option in the environment. The binary hands everything it does not reproduce to Node before it prints (the OSV answer, the lockfile,
// the config, the manifests of the workspace, pail's layout and `pnpm-workspace.yaml` are its to check). The Node runtime's own colour warning is Node's.
const auditMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && networkEnvironmentIsPlain(environment) && auditArgsAreNative(args.slice(1));
};

// Whether `vis task-why` can pass the binary's native gate (`parse` and `answer` in `task_why.rs`): one id of the shape
// `<project>:<target>` with exactly one colon (the handler splits at the colon with a limit of two, which truncates a
// longer id), in printable ASCII and not starting with `-`, for a pnpm workspace whose root is the working directory, in a
// CI context off a terminal. The output is the same in every colour environment, but the Node runtime's own colour warning
// is not. The binary re-checks everything, including the config, the project and its target (an error prints a stack
// trace, which stays in Node); this only skips the extra process when it would delegate anyway. The text holds no path and no colour, so Windows answers it too.
// A workspace with a literal `vis.config` `tasks` block takes the same gate: the launcher does not look at the config, because the
// binary builds the configured graph from it and delegates every shape it cannot reproduce (a refused key, a `project.json` or
// overlay, an inference marker, a name it cannot print), and it does that on unix only, so on Windows a config always reaches Node.
const TASK_WHY_ID = /^[\u0021-\u007E]+$/;

const taskWhyIdIsNative = (id) => {
    if (id === undefined || id.startsWith("-") || !TASK_WHY_ID.test(id)) {
        return false;
    }

    const parts = id.split(":");

    return parts.length === 2 && parts.every((part) => part !== "");
};

const taskWhyMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && args.length === 2 && taskWhyIdIsNative(args[1]);
};

// Whether `vis hook list`, `validate`, `install` and `uninstall` can pass the binary's native gate (`parse` and `answer` in `hook/{list,validate,install,uninstall}.rs`), at the root
// of a pnpm workspace in a CI context off a terminal. `validate` and `install` take the plain command or one `--hooks-dir` that is a relative path of plain segments the argument
// parser keeps as a string (`install --force` is Node's); `list` and `uninstall` take any argument list (`hookMayRunNatively`). The binary re-checks everything, including the files of
// the hooks directory and the repository, so this only skips the extra process when it would delegate anyway. Only `hook list` answers on Windows.
const HOOKS_DIRECTORY_START = /^(?:[A-Z_]|\.[A-Z_])/i;
const HOOKS_DIRECTORY_SEGMENT = /^[\w.-]+$/;
const HOOKS_DIRECTORY_RESERVED = new Set(["false", "infinity", "nan", "null", "true", "undefined"]);

const hooksDirectoryIsNative = (value) => {
    if (value === undefined || !HOOKS_DIRECTORY_START.test(value) || HOOKS_DIRECTORY_RESERVED.has(value.toLowerCase())) {
        return false;
    }

    return value.split("/").every((segment) => HOOKS_DIRECTORY_SEGMENT.test(segment) && segment !== "." && segment !== "..");
};

const hookShapeIsNative = (args) => {
    if (args.length === 2) {
        return true;
    }

    if (args.length === 4) {
        return args[2] === "--hooks-dir" && hooksDirectoryIsNative(args[3]);
    }

    return args.length === 3 && args[2].startsWith("--hooks-dir=") && hooksDirectoryIsNative(args[2].slice("--hooks-dir=".length));
};

const hookMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    // `hook validate` runs `sh -n` and reads file modes, which the binary only does on unix.
    if ((platform === "win32" && args[1] !== "list") || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    // `list` and `uninstall` parse their arguments with the tree `manifest.json` describes (`native/cli/src/clap_tree`), so any argument list
    // may pass: the binary prints Node's error for an option or word they do not declare (`hook/common.rs`) and hands every other shape back to
    // Node before it does anything. A colour flag stays out (`bin.ts` turns it into `NO_COLOR`, which only Node reads).
    if (args[1] === "list" || args[1] === "uninstall") {
        return outputSettingsAreDefault(environment) && !args.some((argument) => isColourFlag(argument));
    }

    return outputSettingsAreDefault(environment) && hookShapeIsNative(args);
};

// Whether `vis hook migrate` can pass the binary's native gate (`parse` and `context` in `hook/migrate.rs`): a unix CI run off a terminal at the root of a pnpm
// workspace with none of the output settings, and at most one `--dry-run` and one `--hooks-dir` with a plain relative path, in either order and either spelling. The binary re-checks
// everything, including the husky directory, the repository, `package.json` and the config (a prek config is read by the binary's own YAML and TOML readers, which take the plain subset of each and
// leave the rest to Node), and hands to Node, before it writes or starts anything, whatever it does not answer, so this only skips the extra process for a call it would delegate anyway. Windows stays in Node.
const hookMigrateShapeIsNative = (flags) => {
    const directories = [];
    let dryRuns = 0;

    for (let index = 0; index < flags.length; index += 1) {
        const token = flags[index];

        if (token === "--dry-run") {
            dryRuns += 1;
        } else if (token === "--hooks-dir") {
            directories.push(flags[index + 1]);
            index += 1;
        } else if (token.startsWith("--hooks-dir=")) {
            directories.push(token.slice("--hooks-dir=".length));
        } else {
            return false;
        }
    }

    return dryRuns <= 1 && directories.length <= 1 && directories.every((directory) => hooksDirectoryIsNative(directory) && !directory.includes(".."));
};

const hookMigrateMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && hookMigrateShapeIsNative(args.slice(2));
};

// Whether `vis hook add` can pass the binary's native gate (`parse` and `plan` in `hook/add.rs`): a unix CI run off a terminal with none of
// the output settings, at most one plain target word (`secrets` or the user's typo of it, which the binary prints the message for) and at most
// one `--hooks-dir` with a plain relative path, in either order. The binary re-checks everything, including the workspace root, the config and the hook file, so this only skips the extra
// process for a call it would delegate anyway. Windows stays in Node.
const HOOK_ADD_TARGET = /^[A-Z][\w-]*$/i;

const hookAddTargetIsNative = (word) => HOOK_ADD_TARGET.test(word) && !HOOKS_DIRECTORY_RESERVED.has(word.toLowerCase());

const hookAddShapeIsNative = (flags) => {
    const directories = [];
    const targets = [];

    for (let index = 0; index < flags.length; index += 1) {
        const token = flags[index];

        if (token === "--hooks-dir") {
            directories.push(flags[index + 1]);
            index += 1;
        } else if (token.startsWith("--hooks-dir=")) {
            directories.push(token.slice("--hooks-dir=".length));
        } else {
            targets.push(token);
        }
    }

    return directories.length <= 1 && directories.every((directory) => hooksDirectoryIsNative(directory)) && targets.length <= 1 && targets.every((word) => hookAddTargetIsNative(word));
};

const hookAddMayRunNatively = (platform, environment, args, interactive) => {
    if (platform === "win32" || interactive || !inCi(environment) || nodeWarnsAboutColour(environment) || !outputSettingsAreDefault(environment)) {
        return false;
    }

    return hookAddShapeIsNative(args.slice(2));
};

// Whether `vis toolchain <detect|which|status|use|install>` can pass the binary's native gate (`toolchain_cmd.rs`, `toolchain_status.rs`,
// `toolchain_use.rs`, `toolchain_install.rs`): a unix CI run off a terminal with none of the output settings and no colour warning from the
// Node runtime. `detect` takes no argument; `which` takes one tool of `TOOLCHAIN_TOOLS`, typed in letters only (a missing or unknown tool is
// a plain `Error` in Node, so the binary hands it over); `status` takes `--json` and `--exit-code` once each; `use` takes one `<tool>@<version>`
// (a known tool and a version of letters, digits and `._+-`) with `--dry-run` and `--no-engines` once each; `install` takes `--dry-run` once.
// The binary re-checks everything, including the workspace root, the config, `PATH`, the pins and the managers, so this only skips the extra
// process for a call it would delegate anyway. Windows stays in Node.
const TOOLCHAIN_TOOLS = new Set(["aube", "bun", "go", "node", "npm", "pnpm", "python", "ruby", "rust", "yarn"]);
// `normalizeToolName` in `src/runtime/toolchain.ts`, for the names `use` reads.
const TOOLCHAIN_TOOL_ALIASES = new Set([...TOOLCHAIN_TOOLS, "golang", "nodejs", "python3", "rustc"]);
const TOOLCHAIN_TOOL_NAME = /^[a-z]+$/i;
const TOOLCHAIN_USE_SPEC = /^([a-z][\w-]*)@([\w.+-]+)$/i;

// The flags of a subcommand, each at most once.
const toolchainFlagsAreNative = (words, flags) => {
    const seen = new Set();

    for (const word of words) {
        if (!flags.includes(word) || seen.has(word)) {
            return false;
        }

        seen.add(word);
    }

    return true;
};

const toolchainUseIsNative = (words) => {
    const specs = words.filter((word) => !word.startsWith("-"));

    if (specs.length !== 1) {
        return false;
    }

    const match = TOOLCHAIN_USE_SPEC.exec(specs[0]);

    return match !== null && TOOLCHAIN_TOOL_ALIASES.has(match[1].toLowerCase()) && toolchainFlagsAreNative(words.filter((word) => word.startsWith("-")), ["--dry-run", "--no-engines"]);
};

const toolchainShapeIsNative = (subcommand, args) => {
    const words = args.slice(2);

    switch (subcommand) {
        case "detect": {
            return args.length === 2;
        }
        case "install": {
            return toolchainFlagsAreNative(words, ["--dry-run"]);
        }
        case "status": {
            return toolchainFlagsAreNative(words, ["--json", "--exit-code"]);
        }
        case "use": {
            return toolchainUseIsNative(words);
        }
        default: {
            return args.length === 3 && TOOLCHAIN_TOOL_NAME.test(args[2]) && TOOLCHAIN_TOOLS.has(args[2].toLowerCase());
        }
    }
};

const toolchainMayRunNatively = (subcommand, platform, environment, args, interactive) => {
    if (platform === "win32" || interactive || !inCi(environment) || nodeWarnsAboutColour(environment) || !outputSettingsAreDefault(environment)) {
        return false;
    }

    return toolchainShapeIsNative(subcommand, args);
};

// Whether `vis split` can pass the binary's native gate (`parse` and `plan` in `split.rs`): a unix CI run off a terminal with none of the output
// settings, and at most one package word, `--dry-run`, `--annotate`, `--force`, `--push` and `--remove` once each
// (bare), and `--output` (`-o`), `--branch` (`-b`) and `--remote` once each with a value (`--name value`, `--name=value`, or the short form with a
// separate value). The package and every value are strings to the Node CLI, so each is printable ASCII without a space, a `%` or a leading dash. Without
// `--dry-run` the binary answers only what the handler refuses before it starts git (no package, no output, an unknown package, an output that is not
// empty, a dirty tree under `--remove`); the run itself, which commits and runs git, stays in Node, and the binary hands it over before it writes anything.
// The binary re-checks everything, including the workspace, the config and the git working tree, so this only skips the extra process for a call it
// would delegate anyway. Windows stays in Node.
const SPLIT_FLAGS = new Map([
    ["--annotate", false],
    ["--branch", true],
    ["--dry-run", false],
    ["--force", false],
    ["--output", true],
    ["--push", false],
    ["--remote", true],
    ["--remove", false],
]);
const SPLIT_SHORT_FLAGS = new Map([
    ["-b", "--branch"],
    ["-o", "--output"],
]);
const splitValueIsNative = (value) => value !== undefined && value.length > 0 && [...value].every((character) => character > " " && character <= "~") && !value.startsWith("-") && !value.includes("%");

// The option at `flags[index]`: its long name and where the flags continue, `false` when it is one the binary reads but with a value it does not, and
// `undefined` when the token is no option it reads (a package word, or anything the binary hands over).
const takeSplitFlag = (flags, index) => {
    const token = flags[index];
    const equals = token.indexOf("=");
    const inline = equals === -1 ? undefined : token.slice(equals + 1);
    const name = equals === -1 ? token : token.slice(0, equals);
    const long = inline === undefined ? SPLIT_SHORT_FLAGS.get(name) ?? name : name;

    if (!SPLIT_FLAGS.has(long)) {
        return undefined;
    }

    if (!SPLIT_FLAGS.get(long)) {
        return inline === undefined ? { long, next: index + 1 } : false;
    }

    return splitValueIsNative(inline ?? flags[index + 1]) ? { long, next: inline === undefined ? index + 2 : index + 1 } : false;
};

const splitShapeIsNative = (flags) => {
    const seen = new Set();
    let packages = 0;
    let index = 0;

    while (index < flags.length) {
        const taken = takeSplitFlag(flags, index);

        if (taken === false || (taken !== undefined && seen.has(taken.long))) {
            return false;
        }

        if (taken === undefined) {
            packages += 1;

            if (packages > 1 || !splitValueIsNative(flags[index])) {
                return false;
            }

            index += 1;
        } else {
            seen.add(taken.long);
            index = taken.next;
        }
    }

    return true;
};

const splitMayRunNatively = (platform, environment, args, interactive) => {
    if (platform === "win32" || interactive || !inCi(environment) || nodeWarnsAboutColour(environment) || !outputSettingsAreDefault(environment)) {
        return false;
    }

    return splitShapeIsNative(args.slice(1));
};

// Whether `vis staged` can pass the binary's native gate (`args::parse` and `prepare` in `staged/`): the options it
// reads (`--quiet`, `--verbose`, `--relative`, `--revert`, `--no-stash`, `--concurrent false|<n>`, `--diff <range>`), at
// the root of a pnpm workspace in a CI context off a terminal, and a run that cannot end in the stack trace Node prints
// for an emptied commit: a `--diff` run, which never makes that check, or `--quiet` without `--verbose`. The Node
// handler reads `--allow-empty`, `--auto-stage`, `--continue-on-error`, `--fail-on-changes`, `--force-kill`,
// `--diff-filter` and the two `--hide-*` flags under a name its parser does not give them, so they do nothing there and
// the binary leaves a call that names one to Node. The binary re-checks everything, including the config, the
// repository, the glob patterns and the programs; this only skips the extra process when it would delegate anyway.
// Unix only.
const STAGED_FLAGS = new Set(["--no-stash", "--quiet", "--relative", "--revert", "--verbose"]);
const STAGED_VALUES = new Set(["--concurrent", "--diff"]);
const STAGED_CONCURRENT = /^(?:false|[1-9]\d{0,5})$/;
const STAGED_RANGE = /^[a-z_][\w./~^@-]*$/i;
const STAGED_RESERVED_RANGES = new Set(["false", "infinity", "nan", "null", "true", "undefined"]);

const stagedValueIsNative = (name, value) => {
    if (value === undefined) {
        return false;
    }

    return name === "--concurrent" ? STAGED_CONCURRENT.test(value) : STAGED_RANGE.test(value) && !STAGED_RESERVED_RANGES.has(value.toLowerCase());
};

// `--name=value` of an option that takes one, as a name and its value; any other word is its own name.
const splitStagedWord = (word) => {
    const equals = word.indexOf("=");

    return equals !== -1 && STAGED_VALUES.has(word.slice(0, equals)) ? [word.slice(0, equals), word.slice(equals + 1)] : [word, undefined];
};

// The options the binary reads, by name, or `undefined` for an option it does not read, a repeated one (the parser reads it as a list) or a bad value.
const stagedOptions = (words) => {
    const options = new Map();

    for (let index = 0; index < words.length; index += 1) {
        const [name, inline] = splitStagedWord(words[index]);
        let value = inline;

        if (STAGED_VALUES.has(name) && value === undefined) {
            index += 1;
            value = words[index];
        }

        if (options.has(name) || !(STAGED_FLAGS.has(name) || (STAGED_VALUES.has(name) && stagedValueIsNative(name, value)))) {
            return undefined;
        }

        options.set(name, value);
    }

    return options;
};

const stagedShapeIsNative = (args) => {
    const options = stagedOptions(args.slice(1));

    return options !== undefined && (options.has("--diff") || (options.has("--quiet") && !options.has("--verbose")));
};

const stagedMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && colourIsDecidable(environment, args) && environment.VIS_STAGED_CONCURRENT === undefined && stagedShapeIsNative(args);
};

// Whether `vis shim status` can pass the binary's native gate (`answer` in `shim_status.rs`): exactly `shim status`, at the root of a pnpm
// workspace in a CI context off a terminal. The binary re-checks everything, so this only skips the extra process when it would delegate anyway.
// `shim install` and `shim uninstall` write files and stay in Node. Windows stays in Node.
const shimStatusMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && args.length === 2;
};

// Whether `vis version` (typed `version`, `v` or `V`) can pass the binary's native gate (`answer` in `version_command.rs`): the word alone, in a CI context
// off a terminal at the root of a pnpm workspace, with none of the settings that change what Node prints. Unlike `--version` and `-V`, which cerebro answers
// before any plugin runs, the command goes through the config loader, the upgrade check and the tips, so it needs the same context as the commands that
// read the workspace; the binary re-checks it, including that there is no `vis.config`. Node prints a `VIS_VERSION` of the environment (the launcher gives the
// binary the version of its own `package.json`), so a run that sets one stays in Node. The binary hands every argument after the word to Node, which rejects it.
// Windows stays in Node.
const versionMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment) || environment.VIS_VERSION) {
        return false;
    }

    return outputSettingsAreDefault(environment) && args.length === 1;
};

// A shell as `requested_shell` in `completion.rs` takes it: a letter, then letters, digits, dashes and underscores, at most 32 characters.
const COMPLETION_SHELL_WORD = /^[a-z][\w-]{0,31}$/i;

// The shapes of `vis completion` the binary answers: no argument, one shell as a positional or `--shell=<shell>`, or `--shell <shell>`. `--runtime`, a second
// argument and every other flag stay in Node.
const completionShapeIsNative = (flags) => {
    if (flags.length === 0) {
        return true;
    }

    if (flags.length === 1) {
        return COMPLETION_SHELL_WORD.test(flags[0].startsWith("--shell=") ? flags[0].slice("--shell=".length) : flags[0]);
    }

    return flags.length === 2 && flags[0] === "--shell" && COMPLETION_SHELL_WORD.test(flags[1]);
};

// Whether `vis completion` can pass the binary's native gate (`run` in `completion.rs`): a shell shape of `completionShapeIsNative`, in the same context as
// `version`, bar the `VIS_VERSION` rule (the scripts do not print it). The scripts are `@bomb.sh/tab`'s output, embedded as they are. The binary re-checks the
// context and the shell variables it reads (a value that is not ASCII goes to Node). Windows stays in Node.
const completionMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && completionShapeIsNative(args.slice(1));
};

// Whether `vis advisories prune` can pass the binary's native gate (`parse` and `plan` in `advisories_prune.rs`): `--db <path>` with `--force` and
// `--format json|table`, each at most once and nothing else, at the root of a pnpm workspace in a CI context off a terminal where pail's layout is
// decidable (the warning and the hint are pail blocks). The path is printable ASCII without spaces and does not start with a dash. Without `--db` the
// handler creates and reads the cache directory, which stays in Node. The binary re-checks everything, including the four files it would remove, and hands
// a shape it cannot reproduce to Node before it removes anything; this only skips the extra process when it would delegate anyway. Windows stays in Node.
const advisoriesPruneValueIsPath = (value) => value.length > 0 && [...value].every((character) => character > " " && character <= "~");

const advisoriesPruneShapeIsNative = (words) => {
    const seen = new Set();

    for (let index = 0; index < words.length;) {
        if (words[index] === "--force" && !seen.has("--force")) {
            seen.add("--force");
            index += 1;

            continue;
        }

        const name = ["--db", "--format"].find((candidate) => optionValue(words, index, candidate) !== undefined);
        const given = name === undefined ? undefined : optionValue(words, index, name);

        if (given === undefined || given === false || seen.has(name)) {
            return false;
        }

        const [value, next] = given;

        if (name === "--db" ? !advisoriesPruneValueIsPath(value) : value !== "json" && value !== "table") {
            return false;
        }

        seen.add(name);
        index = next;
    }

    return seen.has("--db");
};

const advisoriesPruneMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || !pailOutputIsDecidable(environment, args)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && advisoriesPruneShapeIsNative(args.slice(2));
};

// Whether `vis advisories status` can pass the binary's native gate (`parse` and `answer` in `advisories_status.rs`): `--db <path>` with `--format json|table`,
// each at most once and nothing else, at the root of a pnpm workspace in a CI context off a terminal. The table is a run of pail blocks, so it also needs a layout
// that is decidable from the environment; the JSON document needs only the colour variables to be free of the Node runtime's warning. The path is printable ASCII without spaces and does not start with a dash. Without `--db`
// the handler resolves the cache directory and creates it, which stays in Node. The binary re-checks everything, including the database it reads, and hands a
// shape it cannot reproduce to Node before it prints anything; this only skips the extra process when it would delegate anyway. Windows stays in Node.
const advisoriesStatusShape = (words) => {
    const seen = new Set();
    let json = false;

    for (let index = 0; index < words.length;) {
        const name = ["--db", "--format"].find((candidate) => optionValue(words, index, candidate) !== undefined);
        const given = name === undefined ? undefined : optionValue(words, index, name);

        if (given === undefined || given === false || seen.has(name)) {
            return undefined;
        }

        const [value, next] = given;

        if (name === "--db" ? !advisoriesPruneValueIsPath(value) : value !== "json" && value !== "table") {
            return undefined;
        }

        json = json || (name === "--format" && value === "json");
        seen.add(name);
        index = next;
    }

    return seen.has("--db") ? { json } : undefined;
};

const advisoriesStatusMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || !outputSettingsAreDefault(environment)) {
        return false;
    }

    const shape = advisoriesStatusShape(args.slice(2));

    return shape !== undefined && (shape.json ? colourIsDecidable(environment, args) : pailOutputIsDecidable(environment, args));
};

// Whether `vis advisories bloom sync` can pass the binary's native gate (`parse` and `context_decline` in `advisories_bloom_sync/mod.rs`): `--format json` and
// `--cache-dir <dir>`, with `--force` and `--source <url>`, each at most once and nothing else, in the context of the other commands that print a document and a
// progress row (a unix CI run off a terminal at the root of a pnpm workspace, no output setting that makes Node trace the command), with no colour, the glyphs
// of a Unicode terminal, a locale that groups digits the American way (the row prints a count), and no proxy, CA file or Node option (the run asks the mirror).
// Without `--cache-dir` the lookup creates directories, and the table output draws a live progress UI even into a pipe: both stay in Node. The binary re-checks
// everything, including the `--source` (only the built-in host is read, and only in the plain spellings of its URL) and the cache directory, and hands what it
// cannot reproduce to Node before it writes anything; this only skips the extra process when it would delegate anyway. Windows stays in Node.
const PLAIN_LOCALES = new Set(["", "C", "C.utf8", "C.UTF-8", "en_US", "en_US.utf8", "en_US.UTF-8", "POSIX"]);

const localeIsPlain = (environment) => ["LC_ALL", "LC_MESSAGES", "LANG"].every((name) => environment[name] === undefined || PLAIN_LOCALES.has(environment[name]));

const advisoriesBloomSyncShapeIsNative = (words) => {
    const seen = new Set();

    for (let index = 0; index < words.length;) {
        if (words[index] === "--force" && !seen.has("--force")) {
            seen.add("--force");
            index += 1;

            continue;
        }

        const name = ["--cache-dir", "--format", "--source"].find((candidate) => optionValue(words, index, candidate) !== undefined);
        const given = name === undefined ? undefined : optionValue(words, index, name);

        if (given === undefined || given === false || seen.has(name)) {
            return false;
        }

        const [value, next] = given;

        if (name === "--format" && value !== "json") {
            return false;
        }

        seen.add(name);
        index = next;
    }

    return seen.has("--cache-dir") && seen.has("--format");
};

const advisoriesBloomSyncMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) =>
    platform !== "win32"
    && !interactive
    && inCi(environment)
    && cwdIsRoot(environment, cwd, holdsMarker)
    && debugOutputIsDefault(environment)
    && !args.some((argument) => isColourFlag(argument))
    && addColourIsPlain(environment)
    && networkEnvironmentIsPlain(environment)
    && localeIsPlain(environment)
    && advisoriesBloomSyncShapeIsNative(args.slice(3));

// `NETWORK_VARIABLES` without `NODE_EXTRA_CA_CERTS`, which `vis advisories sync` lets a run set (to a PEM file of certificates; the binary reads
// the file itself and trusts nothing but it). The binary keeps the rule in `plain_environment_with_extra_ca` (`http/node_fetch.rs`).
const networkEnvironmentIsPlainBesidesTheExtraCa = (environment) =>
    NETWORK_VARIABLES.every((name) => name === "NODE_EXTRA_CA_CERTS" || environment[name] === undefined) && environment.NODE_EXTRA_CA_CERTS !== "";

// Whether ICU's default locale prints numbers the way en-US does: the first of `LC_ALL`, `LC_MESSAGES` and `LANG` that is set and not empty is the
// C locale or en-US. The binary keeps the same list in `locale_is_en_us` (`advisories_db.rs`).
const EN_US_LOCALES = new Set(["C", "C.utf8", "C.UTF-8", "en_US", "en_US.utf8", "en_US.UTF8", "en_US.UTF-8", "POSIX"]);

const numberLocaleIsEnUs = (environment) => {
    const named = ["LC_ALL", "LC_MESSAGES", "LANG"].map((name) => environment[name]).find((value) => value !== undefined && value !== "");

    return named === undefined || EN_US_LOCALES.has(named);
};

// The names `canonicalEcosystem` (`src/security/multi-eco-lockfiles.ts`) maps, lower case; the binary keeps them in `ALIASES` (`advisories_sync.rs`).
const ADVISORY_ECOSYSTEM_ALIASES = new Set([
    "cargo",
    "composer",
    "crates.io",
    "dart",
    "go",
    "gradle",
    "hex",
    "maven",
    "npm",
    "nuget",
    "packagist",
    "pub",
    "pypi",
    "rubygems",
    "swift",
    "swifturl",
]);

// Whether `vis advisories sync` can pass the binary's native gate (`parse` and `plan` in `advisories_sync.rs`): `--db <path>` with `--format json`, at most
// one of `--ecosystem <name>` (one name of the alias table), `--source <https url>` and `--force`, each once and nothing else, at the root of a pnpm
// workspace in a CI context off a terminal, with no colour, a locale that prints digits as en-US does and a network environment with no proxy and no
// certificate variable but `NODE_EXTRA_CA_CERTS`. The text output drives a live renderer and stays in Node. The binary re-checks everything, including the
// database, the source and its host, and hands a shape it cannot reproduce to Node before it has written anything; this only skips the extra process when
// it would delegate anyway. Windows stays in Node.
const advisoriesSyncShapeIsNative = (words) => {
    const seen = new Set();

    for (let index = 0; index < words.length;) {
        if (words[index] === "--force" && !seen.has("--force")) {
            seen.add("--force");
            index += 1;

            continue;
        }

        const name = ["--db", "--format", "--ecosystem", "--source"].find((candidate) => optionValue(words, index, candidate) !== undefined);
        const given = name === undefined ? undefined : optionValue(words, index, name);

        if (given === undefined || given === false || seen.has(name)) {
            return false;
        }

        const [value, next] = given;
        const valid = {
            "--db": advisoriesPruneValueIsPath(value),
            "--ecosystem": ADVISORY_ECOSYSTEM_ALIASES.has(value.toLowerCase()),
            "--format": value === "json",
            "--source": value.startsWith("https://"),
        }[name];

        if (!valid) {
            return false;
        }

        seen.add(name);
        index = next;
    }

    return seen.has("--db") && seen.has("--format");
};

const advisoriesSyncMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || !outputSettingsAreDefault(environment)) {
        return false;
    }

    return (
        colourIsDecidable(environment, args)
        && environment.TERM !== "linux"
        && numberLocaleIsEnUs(environment)
        && networkEnvironmentIsPlainBesidesTheExtraCa(environment)
        && advisoriesSyncShapeIsNative(args.slice(2))
    );
};

// Whether `vis docker init`, `vis docker prune` and `vis docker lint` can pass the binary's native gate (`plan` in `docker_init.rs`,
// `docker_prune.rs` and `docker_lint.rs`): a unix CI run off a terminal with none of the output settings, and only the flags the binary reads.
// `init`: `--dry-run` and `--force` once each, `--focus` and `--node` once each with a value (`--name value` or `--name=value`),
// and one positional path. `prune`: `--context` once, with a value. `lint`: `--json` once and one positional path; `--fix`, `--install`,
// `--config` and a second path stay in Node. A value is non-empty and does not start with a dash.
// The binary re-checks everything, including the workspace root, the config, the values and the files, so this only skips the
// extra process for a call it would delegate anyway. `scaffold` has its own gate below, and so does Windows.
const DOCKER_VALUE_FLAGS = { init: ["--focus", "--node"], lint: [], prune: ["--context"] };
const DOCKER_BOOLEAN_FLAGS = { init: ["--dry-run", "--force"], lint: ["--json"], prune: [] };

const dockerValueIsNative = (value) => value !== undefined && value !== "" && !value.startsWith("-");

// Reads the flag at `index`: the index after it, `false` for a value the binary does not read, `undefined` when the token is no flag it reads
// (a flag given twice, a boolean with a value, anything else), which the caller takes as the one positional or refuses.
const takeDockerFlag = (subcommand, flags, index, seen) => {
    const token = flags[index];
    const equals = token.indexOf("=");
    const name = equals === -1 ? token : token.slice(0, equals);

    if (seen.has(name)) {
        return undefined;
    }

    if (DOCKER_BOOLEAN_FLAGS[subcommand].includes(name) && equals === -1) {
        seen.add(name);

        return index + 1;
    }

    if (DOCKER_VALUE_FLAGS[subcommand].includes(name)) {
        seen.add(name);

        const separate = equals === -1;
        const value = separate ? flags[index + 1] : token.slice(equals + 1);

        if (!dockerValueIsNative(value)) {
            return false;
        }

        return separate ? index + 2 : index + 1;
    }

    return undefined;
};

const dockerFlagsAreNative = (subcommand, flags) => {
    const seen = new Set();
    let positional = false;
    let index = 0;

    while (index < flags.length) {
        const next = takeDockerFlag(subcommand, flags, index, seen);

        if (next === false) {
            return false;
        }

        if (next === undefined) {
            if (subcommand === "prune" || flags[index].startsWith("-") || positional) {
                return false;
            }

            positional = true;
            index += 1;
        } else {
            index = next;
        }
    }

    return true;
};

const dockerMayRunNatively = (subcommand, platform, environment, args, interactive) => {
    if (platform === "win32" || interactive || !inCi(environment) || nodeWarnsAboutColour(environment) || !outputSettingsAreDefault(environment)) {
        return false;
    }

    return dockerFlagsAreNative(subcommand, args.slice(2));
};

// Whether `vis create` can pass the binary's native gate (`parse` and `answer` in `create/mod.rs`): a unix CI run off a terminal at the root of a
// pnpm workspace with a plain pail layout, and only the shapes that need no network, no prompt and no install. `--list` alone, or one of the
// built-in templates `vis:library`, `vis:lib`, `vis:monorepo` and `vis:generator` with at most one project name (a plain lowercase word that is no
// core-module name and no boolean word) and `--agent`, `--no-agent` or `--no-interactive`, each at most once (`--agent` and `--no-agent` not together).
// A scaffold also needs `create.install: false` in the config, and the binary hands every other config to Node. The binary re-checks everything,
// including the config, the target and the files it writes, and goes to Node before it prints or writes anything; this only skips the extra
// process for a call it would delegate anyway. `vis:app`, remote templates and a bare `create` stay in Node, and so does Windows.
const CREATE_TEMPLATES = new Set(["vis:generator", "vis:lib", "vis:library", "vis:monorepo"]);
const CREATE_FLAGS = new Set(["--agent", "--list", "--no-agent", "--no-interactive"]);
const CREATE_RESERVED_NAMES = new Set(["assert", "buffer", "cluster", "console", "constants", "crypto", "dgram", "dns", "domain", "events", "fs", "http", "http2", "https", "inspector", "module", "net", "os", "path", "process", "punycode", "querystring", "readline", "repl", "sea", "sqlite", "stream", "sys", "test", "timers", "tls", "tty", "url", "util", "v8", "vm", "wasi", "zlib"]);
const CREATE_BOOLEAN_WORDS = new Set(["0", "1", "f", "false", "n", "no", "off", "on", "t", "true", "y", "yes"]);

const CREATE_PLAIN_NAME = /^[a-z][\da-z]*(?:-[\da-z]+)*$/;

const createNameIsPlain = (name) => name.length <= 60 && CREATE_PLAIN_NAME.test(name) && !CREATE_RESERVED_NAMES.has(name) && !CREATE_BOOLEAN_WORDS.has(name);

const createShapeIsNative = (tokens) => {
    const flags = tokens.filter((token) => token.startsWith("-"));
    const words = tokens.filter((token) => !token.startsWith("-"));

    if (flags.some((flag) => !CREATE_FLAGS.has(flag)) || new Set(flags).size !== flags.length) {
        return false;
    }

    if (flags.includes("--list")) {
        return flags.length === 1 && words.length === 0;
    }

    return !(flags.includes("--agent") && flags.includes("--no-agent")) && (words.length === 1 || words.length === 2) && CREATE_TEMPLATES.has(words[0]) && (words.length === 1 || createNameIsPlain(words[1]));
};

const createMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || !pailOutputIsDecidable(environment, args)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && createShapeIsNative(args.slice(1));
};

// Whether `vis docker scaffold` can pass the binary's native gate (`plan` in `docker_scaffold.rs`). Any argument list may: the binary parses
// them with the tree `manifest.json` describes, answers `--focus` (and `--out`, `--include-sources`, `--no-prune-lockfile`) once each, prints
// Node's error for an option or word the command does not declare, and hands every other shape back to Node before it prints or writes
// anything (a lockfile to prune that is not a plain pnpm one, a focus that is no project, a source tree it does not copy as Node does, a global option). It leaves out what
// the binary cannot decide: a terminal, a run outside CI, the output settings, and a colour flag among the arguments (`bin.ts` turns it into
// `NO_COLOR`), which only Node reads. Windows stays in Node.
const dockerScaffoldMayRunNatively = (platform, environment, args, interactive) =>
    platform !== "win32" && !interactive && inCi(environment) && !nodeWarnsAboutColour(environment) && outputSettingsAreDefault(environment) && colourIsDecidable(environment, args);

// Whether `vis import` can pass the binary's native gate (`parse` and `plan` in `import.rs`): a unix CI run off a terminal with none of the output
// settings, and `--dry-run` (which prints the planned `git subtree add` and changes nothing), `--squash` and `--no-register`
// at most once each with no value, `--prefix`/`-p`, `--ref`/`-r` and `--message`/`-m` at most once each (as one flag or its alias, `--name value`
// or `--name=value` and the alias with a separate value only) with a value that is not empty and does not start with a dash, and at most one
// positional source. The binary re-checks everything, including the workspace root, the config, git and the target, so this only skips the
// extra process for a call it would delegate anyway. A run without `--dry-run` pulls the repository in, which stays in Node (the binary hands it over
// before it writes anything); the binary answers only what the handler refuses before it starts git (no source, no prefix, no repository, a target
// that exists, a dirty tree). Windows stays in Node.
const IMPORT_FLAG_SLOTS = new Map([
    ["--message", "message"],
    ["--prefix", "prefix"],
    ["--ref", "ref"],
    ["-m", "message"],
    ["-p", "prefix"],
    ["-r", "ref"],
]);
const IMPORT_BOOLEAN_FLAGS = new Set(["--dry-run", "--no-register", "--squash"]);

// Reads the flag at `index`: the index after it, `false` for a flag it cannot read (given twice, an empty or dash-led value, an inline short alias),
// `undefined` when the token is no flag it reads, which the caller takes as the one positional or refuses.
const takeImportFlag = (flags, index, seen) => {
    const token = flags[index];
    const equals = token.indexOf("=");
    const name = equals === -1 ? token : token.slice(0, equals);

    if (IMPORT_BOOLEAN_FLAGS.has(name) && equals === -1) {
        if (seen.has(name)) {
            return false;
        }

        seen.add(name);

        return index + 1;
    }

    if (!IMPORT_FLAG_SLOTS.has(name) || (equals !== -1 && !name.startsWith("--"))) {
        return undefined;
    }

    const slot = IMPORT_FLAG_SLOTS.get(name);
    const value = equals === -1 ? flags[index + 1] : token.slice(equals + 1);

    if (seen.has(slot) || value === undefined || value === "" || value.startsWith("-")) {
        return false;
    }

    seen.add(slot);

    return equals === -1 ? index + 2 : index + 1;
};

// A word the binary leaves to Node after a flag without a value, which may take it as its value (`--squash false`).
const IMPORT_BOOLEAN_WORDS = new Set(["0", "1", "f", "false", "n", "no", "off", "on", "t", "true", "y", "yes"]);

const importShapeIsNative = (flags) => {
    const seen = new Set();
    let positional = false;
    let index = 0;

    while (index < flags.length) {
        const afterBoolean = index > 0 && IMPORT_BOOLEAN_FLAGS.has(flags[index - 1]);
        const next = takeImportFlag(flags, index, seen);

        if (next === false) {
            return false;
        }

        if (next === undefined) {
            if (flags[index] === "" || flags[index].startsWith("-") || positional || (afterBoolean && IMPORT_BOOLEAN_WORDS.has(flags[index].toLowerCase()))) {
                return false;
            }

            positional = true;
            index += 1;
        } else {
            index = next;
        }
    }

    return true;
};

const importMayRunNatively = (platform, environment, args, interactive) => {
    if (platform === "win32" || interactive || !inCi(environment) || nodeWarnsAboutColour(environment) || !outputSettingsAreDefault(environment)) {
        return false;
    }

    return importShapeIsNative(args.slice(1));
};

// Whether `vis migrate verify` can pass the binary's native gate (`answer` in `migrate/verify.rs`): exactly `migrate verify`, at the root of a pnpm workspace in a CI
// context off a terminal. The handler prints through the plain `console` of the cerebro toolbox, not through pail, so the colour, the `TERM` and the width of the
// environment change nothing in its output; only the Node runtime's own colour warning does. The binary re-checks everything, including the config and the
// files it reads, and hands the shapes it cannot reproduce to Node before it prints anything; this only skips the extra process when it would delegate anyway.
// The tool flows follow below (`MIGRATE_TOOL_FLOWS`); every other `migrate` subcommand, and bare `migrate` (the terminal UI), stays in Node. Windows stays in Node.
const migrateVerifyMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && args.length === 2 && args[0] === "migrate" && args[1] === "verify";
};

// The `migrate <tool>` flows that read and rewrite `package.json`, the hooks and the tool's own files (`migrate/tool.rs` and the module of each tool). They take
// `--dry-run` and `--yes` (`-y`), each once, and nothing else; without `--yes` and `--dry-run` Node asks first on a terminal, so a terminal stays in Node. The binary
// re-checks everything, including every file it reads and writes, and hands the shapes it cannot reproduce byte for byte to Node before it prints or writes anything.
const MIGRATE_TOOL_FLOWS = new Set(["gitleaks", "kingfisher", "lint-staged", "nano-staged", "secretlint", "sherif"]);

const migrateToolMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    const flags = args.slice(2);
    const yes = flags.filter((flag) => flag === "--yes" || flag === "-y").length;

    return outputSettingsAreDefault(environment) && args[0] === "migrate" && MIGRATE_TOOL_FLOWS.has(args[1]) && flags.every((flag) => flag === "--dry-run" || flag === "--yes" || flag === "-y") && flags.filter((flag) => flag === "--dry-run").length <= 1 && yes <= 1;
};

// Whether `vis migrate turborepo` can pass the binary's native gate (`parse` and `answer` in `migrate/turborepo.rs`): `--dry-run`, `--yes` and `-y`, each spelled exactly
// and given once, at the root of a pnpm workspace in a CI context off a terminal. The handler prints through the plain `console` of the cerebro toolbox, not through pail, so the
// colour, the `TERM` and the width of the environment change nothing in its output; only the Node runtime's own colour warning does. The binary also hands the run to Node when
// stdin is a terminal (Node then asks), and re-checks everything else (the config, `turbo.json`, `vis.config.ts`, `.gitignore`) before it prints or writes anything; this only skips
// the extra process when it would delegate anyway. `--force` is no option of this command. Windows stays in Node.
const MIGRATE_TURBOREPO_FLAGS = new Set(["--dry-run", "--yes", "-y"]);

const migrateTurborepoArgsAreNative = (args) => {
    const flags = args.slice(2);

    const yesTwice = flags.includes("-y") && flags.includes("--yes");

    return args[0] === "migrate" && args[1] === "turborepo" && flags.every((flag) => MIGRATE_TURBOREPO_FLAGS.has(flag)) && !yesTwice && new Set(flags).size === flags.length;
};

const migrateTurborepoMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (platform === "win32" || interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    return outputSettingsAreDefault(environment) && migrateTurborepoArgsAreNative(args);
};

// The lint selectors of `vis deps`, `--quiet` and `--format`: the flags `deps::parse` (`native/cli/src/deps/mod.rs`) answers, each at most once.
const DEPS_SELECTORS = new Set([
    "--banned-deps",
    "--custom-types",
    "--dead-workspace-patterns",
    "--empty-deps",
    "--missing-package-json",
    "--redefine-root",
    "--root-deps",
    "--root-package-manager",
    "--root-private",
    "--similar-deps",
    "--types-in-deps",
    "--workspace-protocol",
    "--workspace-versions",
]);

const DEPS_FORMATS = new Set(["human", "json", "minimal"]);

// The `--format` option at `flags[index]`: the format it names and where the flags continue, or `undefined` when it is another argument, or `false` when it is not one the binary answers.
const depsFormat = (flags, index) => {
    const flag = flags[index];

    if (flag === "--format") {
        return DEPS_FORMATS.has(flags[index + 1]) ? [flags[index + 1], index + 2] : false;
    }

    if (flag.startsWith("--format=")) {
        return DEPS_FORMATS.has(flag.slice("--format=".length)) ? [flag.slice("--format=".length), index + 1] : false;
    }

    return undefined;
};

// The shape of the arguments after `deps`: `{ format, quiet }`, or `undefined` when the binary would delegate them.
const depsShape = (flags) => {
    const seen = new Set();
    let format;
    let index = 0;

    while (index < flags.length) {
        const given = depsFormat(flags, index);

        if (given === false || (given !== undefined && format !== undefined)) {
            return undefined;
        }

        if (given === undefined && ((!DEPS_SELECTORS.has(flags[index]) && flags[index] !== "--quiet") || seen.has(flags[index]))) {
            return undefined;
        }

        if (given === undefined) {
            seen.add(flags[index]);
            index += 1;
        } else {
            [format, index] = given;
        }
    }

    // Node warns on stderr that there is no `policy.bannedDeps` to check.
    return seen.has("--banned-deps") && !seen.has("--quiet") ? undefined : { format: format ?? "human", quiet: seen.has("--quiet") };
};

// Whether `vis deps` can pass the binary's native gate (`parse` and `answer` in `deps/mod.rs`): the lint selectors, `--quiet` and `--format`,
// at the root of a pnpm workspace in a CI context off a terminal, with a colour the binary can tell when it prints the human format. The binary
// re-checks everything, including the manifests and any drift between packages, so this only skips the extra process when it would delegate
// anyway. `--fix` and every flag that takes a policy stay in Node.
const depsMayRunNatively = (platform, environment, args, cwd, interactive, holdsMarker) => {
    if (interactive || !inCi(environment) || !cwdIsRoot(environment, cwd, holdsMarker) || nodeWarnsAboutColour(environment)) {
        return false;
    }

    const shape = depsShape(args.slice(1));

    if (shape === undefined || !outputSettingsAreDefault(environment)) {
        return false;
    }

    return shape.format !== "human" || shape.quiet || colourIsDecidable(environment, args);
};

// Commands with a native gate answer help through the binary on every platform (it enables
// virtual-terminal processing on a Windows console), and otherwise follow the gate.
// `mayRunNatively` is only called when the help surface is not asked for.
const helpOrNative = (args, mayRunNatively) => {
    if (asksForHelp(args)) {
        return true;
    }

    return mayRunNatively();
};

// Commands whose routing needs no flag check here, because the binary decides every shape itself: the
// native command set, `hook run` (the other `hook` subcommands - install, migrate, ... - are not native,
// so routing them through the binary would only add a second Node boot; `hook list` has its own gate) and `advisories bloom status`.
// The binary answers that one natively only for `--format json --cache-dir <dir>` and hands every other
// shape to Node, as it does for `hook run`; the launcher does not check those flags.
// The ones that print no logger output of their own still trace under `DEBUG` and `CEREBRO_*` in Node, so a run with either
// goes to Node (`--help` is the binary's whatever the environment is); `x` runs a file through a lean entry that traces nothing.
const TRACED_NATIVE_COMMANDS = new Set(["dedupe", "exec", "link", "pm", "remove", "unlink", "why"]);

const alwaysNative = (command, subcommand, args, environment) => {
    const traced
        = TRACED_NATIVE_COMMANDS.has(command) || (command === "hook" && subcommand === "run") || (command === "advisories" && subcommand === "bloom" && args[2] === "status");

    return traced ? asksForHelp(args) || debugOutputIsDefault(environment) : NATIVE_COMMANDS.has(command);
};

// The commands with a native shape, by the name they are typed with, each with the gate that decides it. A gate
// answers `undefined` for a subcommand that is not one of them; the binary re-checks everything, so a gate only
// skips the extra process when the binary would delegate anyway, and any other run is delegated by the binary,
// which costs a second Node boot. The notes name the binary's module for each command.
const NATIVE_SHAPE_GATES = new Map([
    ["add", ({ args, environment, interactive, platform }) => helpOrNative(args, () => addMayRunNatively(platform, environment, args, interactive))],
    // `advisories prune --db <path>` (`advisories_prune.rs`), `advisories status --db <path>` (`advisories_status.rs`), `advisories sync --db <path> --format json`
    // (`advisories_sync.rs`) and `advisories bloom sync --format json --cache-dir <dir>` (`advisories_bloom_sync/`); `advisories bloom status` is routed by
    // `alwaysNative` and the other `advisories` subcommands are Node's.
    [
        "advisories",
        ({ args, cwd, environment, holdsMarker, interactive, platform, subcommand }) => {
            if (subcommand === "bloom" && args[2] === "sync") {
                return helpOrNative(args, () => advisoriesBloomSyncMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
            }

            if (subcommand === "prune") {
                return helpOrNative(args, () => advisoriesPruneMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
            }

            if (subcommand === "status") {
                return helpOrNative(args, () => advisoriesStatusMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
            }

            if (subcommand === "sync") {
                return helpOrNative(args, () => advisoriesSyncMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
            }

            return undefined;
        },
    ],
    // `affected <target> --sparse-checkout`.
    ["affected", ({ args, environment, interactive, platform }) => helpOrNative(args, () => affectedMayRunNatively(platform, environment, args, interactive))],
    // `attest <subject>` for a run with no OIDC token (Node skips signing); `attest verify` stays in Node.
    ["attest", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => attestMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // `audit --format json`, answered only when the scan finds nothing.
    ["audit", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => auditMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // `check` and its aliases (`c`, `outdated`): see `check` below.
    ["c", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => checkMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // `cache list`, `cache size` (`cache.rs`), `cache clean` (`cache_clean.rs`), `cache prune` (`cache_prune.rs`), `cache hash` (`cache_hash.rs`), `cache why` (`cache_why.rs`) and `cache verify` (`cache_verify.rs`); the binary hands every other shape to Node itself.
    [
        "cache",
        ({ args, environment, interactive, platform, subcommand }) => {
            if (!CACHE_NATIVE_SUBCOMMANDS.has(subcommand)) {
                return undefined;
            }

            return helpOrNative(args, () => cacheMayRunNatively(subcommand, platform, environment, args, interactive));
        },
    ],
    // The outdated check, typed `check`, `c` or `outdated`: the table, JSON and minimal formats of a workspace of plain version ranges; `--ai`, `--security-config` and the rest stay in Node.
    ["check", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => checkMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // No flags, `--dry-run` and `--lockfile`; a terminal stdout stays in Node, where pail colours its output and the binary does not.
    ["clean", ({ args, environment, interactive, platform }) => helpOrNative(args, () => cleanMayRunNatively(platform, environment, args, interactive))],
    // `completion`, `completion <shell>`, `completion --shell <shell>` and `completion --shell=<shell>`: the script `@bomb.sh/tab` generates, embedded.
    ["completion", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => completionMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // `create --list`, and the local built-in templates (`vis:library`, `vis:lib`, `vis:monorepo`, `vis:generator`) in a project whose config turns the install off; `vis:app`, remote templates and the prompts are Node's.
    ["create", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => createMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // The dependency-policy lints: the selectors, `--quiet` and `--format`.
    ["deps", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => depsMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    ["dlx", ({ args, environment, platform }) => helpOrNative(args, () => dlxMayRunNatively(platform, environment, args))],
    // `docker init` (the Dockerfile template), `docker prune`, `docker lint` (which runs `hadolint` and prints its report) and `docker scaffold` (the lockfile is copied with `--no-prune-lockfile` and pruned when it is a plain pnpm one; any other pruner is Node's).
    [
        "docker",
        ({ args, environment, interactive, platform, subcommand }) => {
            if (subcommand === "scaffold") {
                return helpOrNative(args, () => dockerScaffoldMayRunNatively(platform, environment, args, interactive));
            }

            if (subcommand !== "init" && subcommand !== "prune" && subcommand !== "lint") {
                return undefined;
            }

            return helpOrNative(args, () => dockerMayRunNatively(subcommand, platform, environment, args, interactive));
        },
    ],
    // The ASCII, DOT and JSON graph; `html`, `--output` and the interactive viewer stay in Node.
    ["graph", ({ args, environment, interactive, platform }) => helpOrNative(args, () => graphMayRunNatively(platform, environment, args, interactive))],
    // `hook list`, `hook validate` (which the binary answers only when it has nothing to report), `hook install` and `hook uninstall` (one checkout, nothing else
    // claiming the hooks; the binary hands the rest to Node before it writes anything); `hook run` is native for every shape (`alwaysNative`) and the other `hook`
    // subcommands are Node's. `hook add` (`hook/add.rs`) answers its two user mistakes, the notices and the one write of the hook file, and `hook migrate` (`hook/migrate.rs`, `hook/prek/`) the husky and the prek branch.
    [
        "hook",
        ({ args, cwd, environment, holdsMarker, interactive, platform, subcommand }) => {
            if (subcommand === "add") {
                return helpOrNative(args, () => hookAddMayRunNatively(platform, environment, args, interactive));
            }

            if (subcommand === "migrate") {
                return helpOrNative(args, () => hookMigrateMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
            }

            if (subcommand !== "list" && subcommand !== "validate" && subcommand !== "install" && subcommand !== "uninstall") {
                return undefined;
            }

            return helpOrNative(args, () => hookMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
        },
    ],
    ["i", ({ args, environment, interactive, platform }) => helpOrNative(args, () => installMayRunNatively(platform, environment, args, interactive))],
    ["ignore", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => ignoreMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // The self-uninstall: `--yes`, or nothing to remove.
    ["implode", ({ args, environment, interactive, platform }) => helpOrNative(args, () => implodeMayRunNatively(platform, environment, args, interactive))],
    // The `--dry-run` plan and what an import refuses before git (`import.rs`); the import itself runs `git subtree add` and is Node's.
    ["import", ({ args, environment, interactive, platform }) => helpOrNative(args, () => importMayRunNatively(platform, environment, args, interactive))],
    // The registry view, typed `info` or `view`.
    ["info", ({ args, environment, interactive, platform }) => helpOrNative(args, () => infoMayRunNatively(platform, environment, args, interactive))],
    // `init`'s flags that ask nothing (`--force`, `--agent`, `--editor vscode`, `--sync-native`, `--schema`, `--no-interactive`): the binary writes the config and hands every other shape to Node.
    ["init", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => initMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // The JSON report of the marshalls `--only` names, or the default set less the ones `MARSHALL_DISABLE_*` turns off.
    ["inspect", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => inspectMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    ["install", ({ args, environment, interactive, platform }) => helpOrNative(args, () => installMayRunNatively(platform, environment, args, interactive))],
    ["list", ({ args, environment, interactive, platform }) => helpOrNative(args, () => listMayRunNatively(platform, environment, args, interactive))],
    // `migrate verify`, `migrate turborepo` and the tool flows of `MIGRATE_TOOL_FLOWS`; every other `migrate` subcommand edits files, loads user JavaScript or opens the terminal UI, and stays in Node.
    [
        "migrate",
        ({ args, cwd, environment, holdsMarker, interactive, platform, subcommand }) => {
            if (MIGRATE_TOOL_FLOWS.has(subcommand)) {
                return helpOrNative(args, () => migrateToolMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
            }

            if (subcommand === "verify") {
                return helpOrNative(args, () => migrateVerifyMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
            }

            if (subcommand === "turborepo") {
                return helpOrNative(args, () => migrateTurborepoMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
            }

            return undefined;
        },
    ],
    // The report without a terminal (`--dry-run`, `--format`, `--pin`, `--prod`); a terminal is the interactive picker, which stays in Node.
    ["optimize", ({ args, environment, interactive, platform }) => helpOrNative(args, () => optimizeMayRunNatively(platform, environment, args, interactive))],
    // `outdated` is an alias of `check` (the manifest and the Node command say so), so it takes the same gate.
    ["outdated", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => checkMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // `release next-version` (`release/next_version.rs`), `release status`, `release plan` (`release/status.rs`), `release check`
    // without `--strict` (`release/check.rs`), `release ci plan` (`release/ci_plan.rs`), `release changelog` for the default formatter
    // (`release/changelog/command.rs`) and bare `release`, which is its help; every other `release` subcommand publishes, writes files or runs
    // user code, and follows the help rule below.
    [
        "release",
        ({ args, environment, interactive, platform, subcommand }) => {
            if (subcommand === "next-version") {
                return helpOrNative(args, () => releaseNextVersionMayRunNatively(platform, environment, args, interactive));
            }

            if (subcommand === "status") {
                return helpOrNative(args, () => releasePlanMayRunNatively(platform, environment, args, interactive, releasePlanShapeIsNative(args.slice(2), ["--bump", "--channel", "--filter"], true)));
            }

            if (subcommand === "plan") {
                return helpOrNative(args, () => releasePlanMayRunNatively(platform, environment, args, interactive, releasePlanShapeIsNative(args.slice(2), ["--channel", "--filter"], false)));
            }

            if (subcommand === "check") {
                return helpOrNative(args, () => releaseCheckMayRunNatively(platform, environment, args, interactive));
            }

            if (subcommand === "changelog") {
                return helpOrNative(args, () => releaseChangelogMayRunNatively(platform, environment, args, interactive));
            }

            if (subcommand === "ci" && args[2] === "plan") {
                return helpOrNative(args, () => releasePlanMayRunNatively(platform, environment, args, interactive, args.length === 3));
            }

            // The help of any `release` subcommand is the binary's (it hands the odd flag spellings to Node itself).
            return helpOrNative(args, () => (releaseIsBare(args) && !interactive) || undefined);
        },
    ],
    // A recorded run, a task of it, or the list of runs.
    ["replay", ({ args, environment, interactive, platform }) => helpOrNative(args, () => replayMayRunNatively(platform, environment, args, interactive))],
    // `run <target>`, answered only when every task is a cache hit; the binary hands every other run to Node.
    ["run", ({ args, cacheMayExist, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => runMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker, cacheMayExist))],
    // The JSON BOM of a pnpm workspace: `--format json`, `--output`, `--focus`, `--include-dev`.
    ["sbom", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => sbomMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // The plain working-tree scan.
    ["secrets", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => secretsMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // `security list --json`, `security keys-refresh`, `security sync` and `security verify-lockfile`; `run` and `tripwire` run scripts or install, and follow the help rule below.
    [
        "security",
        ({ args, cwd, environment, holdsMarker, interactive, platform, subcommand }) => {
            if (subcommand === "list") {
                return helpOrNative(args, () => securityListMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
            }

            if (subcommand === "keys-refresh") {
                return helpOrNative(args, () => keysRefreshMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
            }

            if (subcommand === "sync") {
                return helpOrNative(args, () => securitySyncMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
            }

            if (subcommand === "verify-lockfile") {
                return helpOrNative(args, () => securityVerifyLockfileMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
            }

            return undefined;
        },
    ],
    // `--check` and the up-to-date verdicts; an install is handed to Node before anything is printed.
    ["self-update", ({ args, environment, interactive, platform }) => helpOrNative(args, () => selfUpdateMayRunNatively(platform, environment, args, interactive))],
    // `shim status`; the other `shim` subcommands install and remove files and are Node's.
    [
        "shim",
        ({ args, cwd, environment, holdsMarker, interactive, platform, subcommand }) => {
            if (subcommand !== "status") {
                return undefined;
            }

            return helpOrNative(args, () => shimStatusMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
        },
    ],
    // Every flag, for a pnpm workspace in CI; the binary hands every file or setting it cannot reproduce to Node.
    ["sort-package-json", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => sortPackageJsonMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // The staged `--dry-run` plan of `split`: the git commands a real run would execute, printed from a package that resolves in the workspace, and what a real run refuses before git (`split.rs`); the real run is Node's.
    ["split", ({ args, environment, interactive, platform }) => helpOrNative(args, () => splitMayRunNatively(platform, environment, args, interactive))],
    // The plain-command `staged` block over a git range (`--diff <range>`) or under `--quiet`; every other run is Node's.
    ["staged", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => stagedMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // The generator and its `--check`; the other `sync` kinds are Node's and follow the help rule below.
    // The overview and its `--json`; a Node pin the binary cannot check (no `node` on PATH) or run summaries of an unexpected shape stay in Node.
    ["status", ({ args, environment, interactive, platform }) => helpOrNative(args, () => statusMayRunNatively(platform, environment, args, interactive))],
    [
        "sync",
        ({ args, cwd, environment, holdsMarker, interactive, platform, subcommand }) => {
            if (subcommand !== "ci-workflow") {
                return undefined;
            }

            return helpOrNative(args, () => syncCiWorkflowMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker));
        },
    ],
    // A task of a script-only workspace, answered when it exists; every error stays in Node.
    ["task-why", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => taskWhyMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    // `toolchain detect`, `which`, `status`, `use` and `install` (`toolchain_cmd.rs`, `toolchain_status.rs`, `toolchain_use.rs`, `toolchain_install.rs`).
    [
        "toolchain",
        ({ args, environment, interactive, platform, subcommand }) => {
            if (!["detect", "install", "status", "use", "which"].includes(subcommand)) {
                return undefined;
            }

            return helpOrNative(args, () => toolchainMayRunNatively(subcommand, platform, environment, args, interactive));
        },
    ],
    // The preview of the manager's own update: `<packages> --dry-run --no-catalog`.
    ["up", ({ args, environment, interactive, platform }) => helpOrNative(args, () => updateMayRunNatively(platform, environment, args, interactive))],
    ["update", ({ args, environment, interactive, platform }) => helpOrNative(args, () => updateMayRunNatively(platform, environment, args, interactive))],
    // `version`, typed `version`, `v` or `V` (the name and its two aliases in cerebro): the word alone. `--version` and `-V` are `NATIVE_COMMANDS`.
    ["V", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => versionMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    ["v", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => versionMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    ["version", ({ args, cwd, environment, holdsMarker, interactive, platform }) => helpOrNative(args, () => versionMayRunNatively(platform, environment, args, cwd, interactive, holdsMarker))],
    ["view", ({ args, environment, interactive, platform }) => helpOrNative(args, () => infoMayRunNatively(platform, environment, args, interactive))],
]);

// The routing of a bare command group and of `complete`: `true` or `false` when they decide,
// `undefined` when the command is neither.
const routesListingOrCompletionToNative = (args, command, subcommand) => {
    // A bare command group lists its subcommands, which the binary answers like `<group> --help` (any
    // other shape is Node's, which prints the same listing). The binary enables virtual-terminal
    // processing, so Windows answers it natively too.
    if (GROUP_LISTINGS.includes(command) && args.length === 1) {
        return true;
    }

    // `complete --` is the dynamic endpoint the generated completion scripts call on
    // every <TAB>; any other `complete` shape is not a native command, so it stays
    // in-process. Script generation, `vis completion --shell=<shell>`, is its own command
    // with its own gate (`completionMayRunNatively`).
    if (command === "complete") {
        return subcommand === "--";
    }

    return undefined;
};

// The routing of the commands that have their own native shapes: `true` or `false` when the
// command decides, `undefined` when it is left to the help-surface rule in `routesToNative`.
const routesCommandToNative = (args, platform, environment, cwd, interactive, holdsMarker = holdsRootMarker, cacheMayExist = taskCacheMayExist) => {
    const [command = "", subcommand] = args;

    if (alwaysNative(command, subcommand, args, environment)) {
        return true;
    }

    const gated = NATIVE_SHAPE_GATES.get(command)?.({ args, cacheMayExist, cwd, environment, holdsMarker, interactive, platform, subcommand });

    if (gated !== undefined) {
        return gated;
    }

    return routesListingOrCompletionToNative(args, command, subcommand);
};

// Whether the binary should get this invocation: `args` is `process.argv.slice(2)`. The other
// parameters default to the running process; tests pass their own.
const routesToNative = (
    args,
    platform = process.platform,
    environment = process.env,
    cwd = process.cwd(),
    interactive = Boolean(process.stdout.isTTY || process.stderr.isTTY),
    holdsMarker = holdsRootMarker,
    cacheMayExist = taskCacheMayExist,
) => {
    const decided = routesCommandToNative(args, platform, environment, cwd, interactive, holdsMarker, cacheMayExist);

    if (decided !== undefined) {
        return decided;
    }

    // The binary also renders the help surface from its generated manifest: bare
    // `vis`, `help …`, and `--help` / `-h` anywhere before a `--` separator. It
    // delegates whatever it cannot answer to `dist/bin.js` itself (never back through
    // the launcher), so these are safe to hand over.
    return args.length === 0 || args[0] === "help" || asksForHelp(args);
};

// eslint-disable-next-line import/prefer-default-export -- named like `resolve-binary.mjs`; more routing helpers will join it
export { routesToNative };
