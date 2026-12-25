import { spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { chmodSync, closeSync, existsSync, lstatSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { resolveNativeBinary } from "../../bin/resolve-binary.mjs";
import { hasPython, runWithTerminalStdin } from "./stdin-terminal";

/**
 * `vis update` with package names, `--dry-run` and `--no-catalog` exists twice: the Node handler (`src/commands/update/handler.ts`,
 * with the plugins that run around it) and the native path (`native/cli/src/update.rs`). For every fixture below the
 * two get the same arguments and the same environment, with stub package managers on `PATH` that write their name,
 * arguments and working directory to a log. The log (which holds the `--version` call both sides make), vis's own
 * stdout and stderr and the exit code must match. The native run's Node is a stub that prints a marker and fails,
 * so a run that quietly delegated is caught: the marker must be absent exactly when the native path is expected to
 * answer, and present, with no package-manager command run, for every shape it must leave to Node.
 *
 * The environment is built from scratch, not filtered from the parent's: the runner's colour, CI and
 * package-manager variables change which path answers and what Node prints, so none of them may reach either side.
 * Nothing here reaches the network or a real package manager: the dry run asks only the stub for its version.
 *
 * Needs the native `vis` binary and the built CLI (`dist/bin.js`); skipped otherwise.
 */

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const binary = resolveNativeBinary(packageRoot);
const nodeEntry = join(packageRoot, "dist", "bin.js");
const marker = "NATIVE-DELEGATED";
const { version } = JSON.parse(readFileSync(join(packageRoot, "package.json"), "utf8")) as { version: string };

const ready = Boolean(binary) && process.platform !== "win32" && existsSync(nodeEntry);

const PACKAGE = { name: "app", version: "1.0.0" };

/** Fixtures: a lockfile of one manager, and a workspace marker (a root) or not. */
const FIXTURES: Record<string, { files: Record<string, string> }> = {
    "bun-root": { files: { "bun.lock": "{}\n", "package.json": JSON.stringify({ ...PACKAGE, workspaces: ["packages/*"] }) } },
    "npm-root": { files: { "package-lock.json": "{}\n", "package.json": JSON.stringify({ ...PACKAGE, workspaces: ["packages/*"] }) } },
    "npm-single": { files: { "package-lock.json": "{}\n", "package.json": JSON.stringify(PACKAGE) } },
    "pnpm-bare": { files: { "package.json": JSON.stringify(PACKAGE) } },
    "pnpm-root": { files: { "package.json": JSON.stringify(PACKAGE), "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages: []\n" } },
    "pnpm-single": { files: { "package.json": JSON.stringify(PACKAGE), "pnpm-lock.yaml": "lockfileVersion: 9\n" } },
    "yarn-berry-root": {
        files: { ".yarnrc.yml": "nodeLinker: node-modules\n", "package.json": JSON.stringify({ ...PACKAGE, workspaces: ["packages/*"] }), "yarn.lock": "# yarn lockfile\n" },
    },
    "yarn-root": { files: { "package.json": JSON.stringify({ ...PACKAGE, workspaces: ["packages/*"] }), "yarn.lock": "# yarn lockfile\n" } },
};

let scratch = "";
let nativeBinary = "";
let counter = 0;

const STUBS = ["bun", "npm", "pnpm", "yarn"] as const;

// Appends `<name>:<arguments>` and the working directory to the log the case names. Asked for its version, it prints
// `STUB_VERSION` (9.9.9 by default), writes `STUB_STDERR` on stderr when set and exits with `STUB_EXIT`; the
// environment Node's startup adds is logged when `STUB_ENV` is set.
const stubSource = (name: string): string =>
    [
        "#!/bin/sh",
        `echo "${name}:$*" >> "$STUB_LOG"`,
        'echo "cwd:$PWD" >> "$STUB_LOG"',
        'if [ -n "$STUB_ENV" ]; then env | grep -E "^(CEREBRO_|VIS_MONOREPO_ROOT)" | sort >> "$STUB_LOG"; fi',
        'if [ -n "$STUB_STDERR" ]; then echo "$STUB_STDERR" >&2; fi',
        'if [ "$1" = "--version" ]; then echo "${STUB_VERSION:-9.9.9}"; fi',
        'exit "${STUB_EXIT:-0}"',
        "",
    ].join("\n");

interface Setup {
    bindir: string;
    cwd: string;
    home: string;
}

/** A fresh project from a fixture, plus a bin directory with a stub for each manager. */
const project = (fixture: string, extra: Record<string, string> = {}, directory?: string): Setup => {
    const root = join(scratch, `${fixture}-${String(counter++)}`);
    const base = join(root, "project");
    const bindir = join(root, "bin");
    const home = join(root, "home");
    const cwd = directory === undefined ? base : join(base, directory);

    for (const folder of [base, bindir, home, cwd]) {
        mkdirSync(folder, { recursive: true });
    }

    for (const [name, content] of Object.entries({ ...(FIXTURES[fixture] as (typeof FIXTURES)[string]).files, ...extra })) {
        mkdirSync(dirname(join(base, name)), { recursive: true });
        writeFileSync(join(base, name), content);
    }

    for (const name of STUBS) {
        writeFileSync(join(bindir, name), stubSource(name));
        chmodSync(join(bindir, name), 0o755);
    }

    // The native side hands what it declines to this one.
    writeFileSync(join(bindir, "node"), `#!/bin/sh\necho ${marker}\nexit 99\n`);
    chmodSync(join(bindir, "node"), 0o755);

    return { bindir, cwd, home };
};

/** The whole environment of a run: nothing is inherited. */
const environment = (setup: Setup, extra: Record<string, string> = {}, ci = true): Record<string, string> => {
    return {
        COLUMNS: "80",
        HOME: setup.home,
        PATH: `${setup.bindir}:/usr/bin:/bin`,
        VIS_NO_UPDATE_CHECK: "1",
        ...(ci ? { CI: "1" } : {}),
        ...extra,
    };
};

/** The clock in pail's header differs between runs. */
const normalize = (text: string): string => text.replaceAll(/\d{2}:\d{2}:\d{2}/g, "HH:MM:SS");

/** Every path of a run's directory but the stubs, with the type and mode of each (a directory the run creates carries the process's umask). */
const projectFiles = (setup: Setup): string[] => {
    const root = dirname(setup.cwd);

    return readdirSync(root, { recursive: true, withFileTypes: true })
        .map((entry) => join(entry.parentPath, entry.name))
        .filter((path) => !path.startsWith(join(root, "bin")))
        .map((path) => `${path.slice(root.length)} ${lstatSync(path).isDirectory() ? "dir" : "file"} ${(lstatSync(path).mode % 0o1000).toString(8)}`)
        .toSorted();
};

interface Run {
    /** What the stub package managers logged: one `name:arguments` line and one `cwd:` line per run. */
    log: string;
    status: number | null;
    stderr: string;
    stdout: string;
}

const capture = (command: string, args: string[], cwd: string, env: Record<string, string>): Run => {
    const name = randomUUID();
    const out = join(scratch, `${name}.out`);
    const err = join(scratch, `${name}.err`);
    const log = join(scratch, `${name}.log`);
    const outFd = openSync(out, "w");
    const errFd = openSync(err, "w");

    try {
        const { status } = spawnSync(command, args, { cwd, env: { ...env, STUB_LOG: log }, stdio: ["ignore", outFd, errFd] });

        return { log: existsSync(log) ? readFileSync(log, "utf8") : "", status, stderr: normalize(readFileSync(err, "utf8")), stdout: normalize(readFileSync(out, "utf8")) };
    } finally {
        closeSync(outFd);
        closeSync(errFd);
    }
};

const runNode = (setup: Setup, args: string[], extra: Record<string, string> = {}, ci = true): Run => capture(process.execPath, [nodeEntry, ...args], setup.cwd, environment(setup, extra, ci));

const runNative = (setup: Setup, args: string[], extra: Record<string, string> = {}, ci = true): Run =>
    capture(nativeBinary, args, setup.cwd, {
        ...environment(setup, extra, ci),
        VIS_FALLBACK_ENTRY: join(scratch, "no-such-entry.js"),
        VIS_NODE: join(setup.bindir, "node"),
        VIS_VERSION: version,
    });

/** Both sides run the same call. */
const both = (setup: Setup, args: string[], extra: Record<string, string> = {}): { native: Run; node: Run } => {
    return { native: runNative(setup, args, extra), node: runNode(setup, args, extra) };
};

const PREVIEW = ["--dry-run", "--no-catalog"];

/** What Node prints on stderr, outside CI, for a workspace root that has no `vis.config` (`config-loader.ts`); the binary leaves it out. */
const FIRST_RUN_WARNING = "No vis.config.ts found. Run 'vis init' to create one with best-practice security defaults.\n";

/**
 * What Node prints outside CI that the binary does not: the summary of the security config that comes before `install`, `add` and `update`
 * as typed (not `up`) at a monorepo root. A run whose Node output holds it must be handed to Node.
 */
const NODE_ONLY_OUTPUT = ["security.policies.installScripts.strict"];

/** The shapes the native side answers, typed `update` and `up`. */
const SHAPES: string[][] = [
    ["react", ...PREVIEW],
    [...PREVIEW, "react", "lodash@4.17.21"],
    ["react", "-d", "--no-catalog"],
    ["react", ...PREVIEW, "-L"],
    ["react", ...PREVIEW, "--latest"],
    ["react", ...PREVIEW, "-r"],
    ["react", ...PREVIEW, "-w"],
    ["react", ...PREVIEW, "-D"],
    ["react", ...PREVIEW, "--prod"],
    ["react", ...PREVIEW, "-g"],
    ["react", ...PREVIEW, "--no-optional", "--no-save"],
    ["react", ...PREVIEW, "--filter", "app"],
    ["react", ...PREVIEW, "--filter=app"],
    ["--filter", "app", "react", ...PREVIEW, "lodash"],
    ["react", ...PREVIEW, "-L", "-r", "-w", "-D", "--no-optional", "--no-save", "--filter", "@scope/app"],
    ["@scope/pkg@^1.2.0", "alias@npm:real@1", "tag@latest", "range@>=1.0.0", ...PREVIEW],
    ["react", ...PREVIEW, "--no-typosquat-check"],
    ["react", ...PREVIEW, "-g", "-L", "-r", "-w", "-P", "--filter", "app"],
    ["react", "lodash", "@scope/some-long-package-name-here@^1.2.3", "another-very-long-package-name-here", ...PREVIEW, "-L", "-r", "-w", "-D", "--no-save"],
    // Options the manager's own update never reads, and `--target`, which only `latest` changes.
    ["react", ...PREVIEW, "--format", "json"],
    ["react", ...PREVIEW, "--format=minimal"],
    ["react", ...PREVIEW, "--format", "table", "-y"],
    ["react", ...PREVIEW, "--yes"],
    ["react", ...PREVIEW, "--install"],
    ["react", ...PREVIEW, "--no-install"],
    ["react", ...PREVIEW, "--security"],
    ["react", ...PREVIEW, "--no-security"],
    ["react", ...PREVIEW, "--peer", "--changelog", "--prerelease", "-l"],
    ["react", ...PREVIEW, "--include-locked", "--no-marshall-check", "--no-actions", "--no-docker", "--no-gitlab"],
    ["react", ...PREVIEW, "--target", "latest"],
    ["react", ...PREVIEW, "--target=latest", "-r"],
    ["react", ...PREVIEW, "-t", "latest", "--filter", "app"],
    ["react", ...PREVIEW, "--target", "minor"],
    ["react", ...PREVIEW, "--target=patch"],
    ["react", ...PREVIEW, "-t", "minor", "--format", "json", "-y", "--no-install"],
];

/** A case the native side must answer with exactly what Node prints. */
interface ParityCase {
    args: string[];
    /** Environment added to both sides. */
    env?: Record<string, string>;
    /** Files written over the fixture's. */
    files?: Record<string, string>;
    fixture: string;
    label?: string;
    /** Directories (relative to the project, `""` for the project itself) made read-only for both sides. */
    locked?: string[];
}

/** A case the native side must hand to Node. */
interface DelegatedCase {
    args: string[];
    /** Executables added to the bin directory, which is first on PATH. */
    bin?: string[];
    ci?: boolean;
    directory?: string;
    env?: Record<string, string>;
    files?: Record<string, string>;
    fixture: string;
    label: string;
}

const ROOTS = ["npm-root", "pnpm-root", "yarn-berry-root", "yarn-root"];

/** Without a package Node scans the ecosystems, unless all three are switched off. */
const ECOSYSTEMS_OFF = ["--no-actions", "--no-docker", "--no-gitlab"];

/** The preview of a blanket update: no package names, every ecosystem off. */
const BLANKET_SHAPES: string[][] = [
    [...PREVIEW, ...ECOSYSTEMS_OFF],
    ["-d", "--no-catalog", "--no-gitlab", "--no-docker", "--no-actions"],
    [...PREVIEW, ...ECOSYSTEMS_OFF, "-L"],
    [...PREVIEW, ...ECOSYSTEMS_OFF, "--target", "latest"],
    [...PREVIEW, ...ECOSYSTEMS_OFF, "--target=minor"],
    [...PREVIEW, ...ECOSYSTEMS_OFF, "-r"],
    [...PREVIEW, ...ECOSYSTEMS_OFF, "-w", "-g"],
    [...PREVIEW, ...ECOSYSTEMS_OFF, "-D"],
    [...PREVIEW, ...ECOSYSTEMS_OFF, "-P", "--no-optional", "--no-save"],
    [...PREVIEW, ...ECOSYSTEMS_OFF, "--filter", "app"],
    [...PREVIEW, ...ECOSYSTEMS_OFF, "-L", "-r", "-w", "--filter=@scope/app"],
    [...PREVIEW, ...ECOSYSTEMS_OFF, "-y", "--format", "json", "--no-install", "--security", "--peer", "--changelog", "--prerelease", "-l", "--no-marshall-check"],
    [...PREVIEW, ...ECOSYSTEMS_OFF, "--no-typosquat-check"],
];

/** Files the ecosystem scan would read, which the switched-off scan never opens. */
const ECOSYSTEM_FILES = {
    ".github/workflows/ci.yml": "jobs:\n  build:\n    steps:\n      - uses: actions/checkout@v3\n",
    ".gitlab-ci.yml": "image: node:18\n",
    Dockerfile: "FROM node:18\n",
    "renovate.json": "{ not json",
};

const PARITY_CASES: ParityCase[] = [
    ...ROOTS.flatMap((fixture) => ["update", "up"].flatMap((command) => BLANKET_SHAPES.map((shape) => { return { args: [command, ...shape], fixture }; }))),
    // yarn tells classic from berry by the version it prints, with and without packages.
    ...["1.22.19", "4.1.0"].flatMap((stubVersion) =>
        [
            [...PREVIEW, ...ECOSYSTEMS_OFF],
            [...PREVIEW, ...ECOSYSTEMS_OFF, "-L"],
            [...PREVIEW, ...ECOSYSTEMS_OFF, "-r", "--filter", "app"],
        ].map((shape) => { return { args: ["update", ...shape], env: { STUB_VERSION: stubVersion }, fixture: "yarn-root", label: `vis update ${shape.join(" ")} with yarn ${stubVersion}` }; }),
    ),
    { args: ["update", ...PREVIEW, ...ECOSYSTEMS_OFF], files: ECOSYSTEM_FILES, fixture: "pnpm-root", label: "ecosystem files that are never read" },
    { args: ["update", ...PREVIEW, ...ECOSYSTEMS_OFF], files: { "package.json": JSON.stringify({ ...PACKAGE, dependencies: { react: "^18.0.0" }, workspaces: ["packages/*"] }) }, fixture: "npm-root", label: "dependencies that match no typosquat" },
    { args: ["update", ...PREVIEW, ...ECOSYSTEMS_OFF, "--no-typosquat-check"], files: { "package.json": JSON.stringify({ ...PACKAGE, dependencies: { lodas: "1.0.0" }, workspaces: ["packages/*"] }) }, fixture: "pnpm-root", label: "a typosquat already in package.json with --no-typosquat-check" },
    { args: ["update", ...PREVIEW, ...ECOSYSTEMS_OFF], files: { "vis.config.ts": 'export default { update: { target: "minor" } };\n' }, fixture: "pnpm-root", label: "a config literal" },
    { args: ["up", ...PREVIEW, ...ECOSYSTEMS_OFF, "-L"], env: { FORCE_COLOR: "1" }, fixture: "npm-root", label: "FORCE_COLOR" },
    ...ROOTS.flatMap((fixture) => ["update", "up"].flatMap((command) => SHAPES.map((shape) => { return { args: [command, ...shape], fixture }; }))),
    // yarn tells classic from berry by the version it prints.
    ...["update", "up"].flatMap((command) =>
        ["yarn-root", "yarn-berry-root"].flatMap((fixture) =>
            ["1.22.19", "1.0.0", "2.4.3", "4.1.0", "x.y"].flatMap((stubVersion) =>
                [
                    ["react", ...PREVIEW, "-L"],
                    ["react", ...PREVIEW, "-r", "--filter", "app"],
                    ["react", ...PREVIEW, "--filter", "app"],
                ].map((shape) => { return { args: [command, ...shape], env: { STUB_VERSION: stubVersion }, fixture, label: `vis ${command} ${shape.join(" ")} with yarn ${stubVersion}` }; }),
            ),
        ),
    ),
    // The version is read as `execFileSync(...).trim()`.
    { args: ["update", "react", ...PREVIEW], env: { STUB_VERSION: "  1.22.19  " }, fixture: "yarn-root", label: "a version with surrounding whitespace" },
    // What Node's startup adds to the environment the manager runs in.
    ...["update", "up"].map((command) => { return { args: [command, "react", ...PREVIEW], env: { STUB_ENV: "1" }, fixture: "pnpm-root", label: `the environment the manager runs in (${command})` }; }),
    // A config literal in the root that holds no key Node evaluates, and the config keys the dry run never reads.
    { args: ["update", "react", ...PREVIEW], files: { "vis.config.ts": 'export default { update: { target: "minor" } };\n' }, fixture: "pnpm-root", label: "a config literal" },
    { args: ["update", "react", ...PREVIEW], files: { "vis.config.json": "{}\n" }, fixture: "pnpm-root", label: "a json config, which Node never loads" },
    { args: ["update", "react", ...PREVIEW], files: { ".npmrc": "registry=https://registry.example.test/\n" }, fixture: "npm-root", label: "an .npmrc without ignore-scripts" },
    // Settings the manager reads from its own config: the plugin's drift check only runs against a `security` block of vis's config.
    {
        args: ["update", "react", ...PREVIEW],
        files: { "pnpm-workspace.yaml": "packages: []\nminimumReleaseAge: 1440\nonlyBuiltDependencies:\n  - esbuild\n" },
        fixture: "pnpm-root",
        label: "pnpm-workspace.yaml settings",
    },
    // A user agent in the environment names a manager without a version; neither side lets it pick the manager.
    { args: ["update", "react", ...PREVIEW], env: { npm_config_user_agent: "yarn/1.22.19 npm/? node/v22.23.4 darwin arm64" }, fixture: "pnpm-root", label: "a yarn user agent" },
    // A yarn.lock with the classic header names yarn 1, but the manager's own answer decides.
    {
        args: ["update", "react", ...PREVIEW, "--filter", "a"],
        env: { STUB_VERSION: "4.1.0" },
        files: { "yarn.lock": "# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.\n# yarn lockfile v1\n" },
        fixture: "yarn-root",
        label: "a yarn classic lockfile with a berry yarn",
    },
    // `--no-typosquat-check` lets a typosquat through, in the native path as in Node.
    { args: ["update", "lodas", ...PREVIEW, "--no-typosquat-check"], fixture: "pnpm-root", label: "a typosquat with --no-typosquat-check" },
    { args: ["update", "@scope/pkg@1.0.0", "react@18.0.0", "zzz-not-a-package-name", ...PREVIEW], fixture: "pnpm-root", label: "names that match no typosquat" },
    // A package.json the dry run does not read for its dependencies: the typosquat scan only runs without package names.
    { args: ["update", "react", ...PREVIEW], files: { "package.json": JSON.stringify({ ...PACKAGE, dependencies: { lodas: "1.0.0" }, workspaces: ["packages/*"] }) }, fixture: "pnpm-root", label: "a typosquat already in package.json" },
    // Output that is no pail block does not change with the colour environment.
    ...[{ FORCE_COLOR: "1" }, { GITHUB_ACTIONS: "true" }, { TERM: "xterm-256color" }].map((env) => {
        return { args: ["update", "react", "-L", ...PREVIEW], env, fixture: "npm-root", label: `environment ${JSON.stringify(env)}` };
    }),
];

/** A blanket `--latest` without a preview or `--yes`: Node refuses it, with exit 1, before it asks the manager anything. */
const REFUSAL_SHAPES: string[][] = [
    ["-L"],
    ["--latest"],
    ["--target", "latest"],
    ["--target=latest"],
    ["-t", "latest"],
    ["-L", "--no-catalog"],
    ["-L", "-r", "-g", "-w", "-D", "--no-optional", "--no-save", "--filter", "app"],
    ["-L", "-P"],
    ["-L", "--format", "json", "--no-install", "--security", "--peer"],
    ["-L", "--no-typosquat-check"],
    ["--no-actions", "--no-docker", "--no-gitlab", "-L"],
];

const REFUSAL_CASES: ParityCase[] = [
    ...ROOTS.flatMap((fixture) => ["update", "up"].flatMap((command) => REFUSAL_SHAPES.map((shape) => { return { args: [command, ...shape], fixture }; }))),
    // The scan of `package.json` finds nothing to stop on, or is skipped.
    { args: ["update", "-L"], files: { "package.json": JSON.stringify({ ...PACKAGE, dependencies: { react: "^18.0.0" }, devDependencies: { vitest: "^3.0.0" }, workspaces: ["packages/*"] }) }, fixture: "pnpm-root", label: "dependencies that match no typosquat" },
    { args: ["update", "-L", "--no-typosquat-check"], files: { "package.json": JSON.stringify({ ...PACKAGE, dependencies: { lodas: "1.0.0" }, workspaces: ["packages/*"] }) }, fixture: "pnpm-root", label: "a typosquat already in package.json with --no-typosquat-check" },
    { args: ["update", "-L"], files: { "package.json": JSON.stringify({ ...PACKAGE, workspaces: ["packages/*"] }) }, fixture: "npm-root", label: "a package.json without dependencies" },
    { args: ["update", "-L"], files: { "vis.config.ts": 'export default { update: { target: "minor" } };\n' }, fixture: "pnpm-root", label: "a config literal" },
    { args: ["update", "-L"], files: { ".npmrc": "registry=https://registry.example.test/\n" }, fixture: "npm-root", label: "an .npmrc without ignore-scripts" },
    { args: ["update", "-L"], env: { COLUMNS: "120" }, fixture: "pnpm-root", label: "a wide terminal" },
    { args: ["update", "-L"], env: { TERM: "dumb" }, fixture: "pnpm-root", label: "TERM=dumb" },
    { args: ["update", "-L"], env: { NO_COLOR: "1" }, fixture: "pnpm-root", label: "NO_COLOR" },
    // Variables that name a colour level without a terminal: Node prints no colour, and neither does the binary (the launcher keeps them in Node).
    { args: ["update", "-L"], env: { COLORTERM: "truecolor" }, fixture: "npm-root", label: "COLORTERM" },
    { args: ["update", "-L"], env: { CLICOLOR_FORCE: "1" }, fixture: "npm-root", label: "CLICOLOR_FORCE" },
];

/** `--rollback` where no backup was made. */
const ROLLBACK_SHAPES: string[][] = [["--rollback"], ["--rollback", "-r"], ["--rollback", "--dry-run", "-L", "-y"], ["-L", "--rollback"], ["--rollback", "--no-typosquat-check"], ["--rollback", "--target", "minor", "--format", "json", "--filter", "app"]];

const ROLLBACK_CASES: ParityCase[] = [
    ...ROOTS.flatMap((fixture) => ["update", "up"].flatMap((command) => ROLLBACK_SHAPES.map((shape) => { return { args: [command, ...shape], fixture }; }))),
    // The cache directory exists, or something stands where it would go.
    { args: ["update", "--rollback"], files: { "node_modules/.cache/vis/other": "x" }, fixture: "pnpm-root", label: "an existing cache directory" },
    { args: ["update", "--rollback"], files: { "node_modules/.cache/other/x": "x" }, fixture: "npm-root", label: "a cache directory next to another one" },
    { args: ["update", "--rollback"], files: { node_modules: "a file" }, fixture: "npm-root", label: "a file where node_modules would be" },
    { args: ["update", "--rollback"], files: { "node_modules/.cache": "a file" }, fixture: "pnpm-root", label: "a file where .cache would be" },
    { args: ["update", "--rollback"], files: { "node_modules/.cache/vis/backup/package.json.bak": "x" }, fixture: "pnpm-root", label: "a bun backup that pnpm does not read" },
    { args: ["update", "--rollback"], files: { "package.json": JSON.stringify({ ...PACKAGE, dependencies: { react: "^18.0.0" }, workspaces: ["packages/*"] }) }, fixture: "pnpm-root", label: "dependencies that match no typosquat" },
    { args: ["update", "--rollback", "--no-typosquat-check"], files: { "package.json": JSON.stringify({ ...PACKAGE, dependencies: { lodas: "1.0.0" }, workspaces: ["packages/*"] }) }, fixture: "pnpm-root", label: "a typosquat already in package.json with --no-typosquat-check" },
    { args: ["update", "--rollback"], env: { FORCE_COLOR: "1" }, fixture: "npm-root", label: "FORCE_COLOR" },
    { args: ["update", "--rollback"], files: { "vis.config.ts": 'export default { update: { target: "minor" } };\n' }, fixture: "pnpm-root", label: "a config literal" },
    // What Node's search for a cache directory does where something on the way cannot be written: it makes nothing.
    ...[
        { files: { "node_modules/.cache/other/x": "x" }, label: "an unwritable node_modules with a writable .cache", locked: ["node_modules"] },
        { files: { "node_modules/.cache/other/x": "x" }, label: "an unwritable .cache", locked: ["node_modules/.cache"] },
        { files: { "node_modules/.cache/vis/x": "x" }, label: "an unwritable vis directory", locked: ["node_modules/.cache/vis"] },
        { files: { "node_modules/x": "x" }, label: "an unwritable node_modules without .cache", locked: ["node_modules"] },
        { files: {}, label: "an unwritable root without node_modules", locked: [""] },
    ].map(({ files, label, locked }) => { return { args: ["update", "--rollback"], files, fixture: "pnpm-root", label, locked }; }),
];

const DELEGATED_CASES: DelegatedCase[] = [
    // Typosquat hits by bare, scoped and versioned name, in each position: Node asks, or aborts without a terminal.
    ...[
        ["update", "lodas", ...PREVIEW],
        ["update", "@scope/lodas", ...PREVIEW],
        ["update", "lodas@1.0.0", ...PREVIEW],
        ["update", "react", "lodas", ...PREVIEW],
        ["up", "reaact@^18", ...PREVIEW],
    ].map((args) => { return { args, fixture: "pnpm-root", label: `vis ${args.join(" ")}` }; }),
    // Shapes of the command line.
    ...[
        ["update", ...PREVIEW],
        ["update"],
        ["update", "react"],
        ["update", "react", "--dry-run"],
        ["update", "react", "--no-catalog"],
        ["update", "react", "--dry-run", "--no-catalog", "-i"],
        ["update", "react", "--dry-run", "--no-catalog", "--interactive"],
        ["update", "react", "--dry-run", "--no-catalog", "-D", "-P"],
        ["update", "react", "--dry-run", "--no-catalog", "-L", "-L"],
        ["update", "react", "--dry-run", "--no-catalog", "-L", "--latest"],
        ["update", "react", "--dry-run", "--no-catalog", "--filter", "a", "--filter=b"],
        ["update", "react", "--dry-run", "--no-catalog", "-F", "app"],
        ["update", "react", "--dry-run", "--no-catalog", "--filter"],
        ["update", "react", "--dry-run", "--no-catalog", "--filter", "-D"],
        ["update", "react", "--dry-run", "--no-catalog", "--filter="],
        ["update", "react", "--dry-run", "--no-catalog", "--target", "major"],
        ["update", "react", "--dry-run", "--no-catalog", "--target"],
        ["update", "react", "--dry-run", "--no-catalog", "--target", "minor", "-L"],
        ["update", "react", "--dry-run", "--no-catalog", "--target=minor", "--target", "patch"],
        ["update", "react", "--dry-run", "--no-catalog", "--format", "yaml"],
        ["update", "react", "--dry-run", "--no-catalog", "--format"],
        ["update", "react", "--dry-run", "--no-catalog", "--format", "json", "--format=table"],
        ["update", "react", "--dry-run", "--no-catalog", "--install", "--no-install"],
        ["update", "react", "--dry-run", "--no-catalog", "-y", "--yes"],
        ["update", "react", "--dry-run", "--no-catalog", "--style", "preserve"],
        ["update", "react", "--dry-run", "--no-catalog", "--rollback"],
        ["update", "react", "--dry-run", "--no-catalog", "--ignore-release-age"],
        ["update", "react", "--dry-run", "--no-catalog", "--"],
        ["update", "react", "--dry-run", "--no-catalog", "-Dg"],
        ["update", "react", "--dry-run", "--no-catalog", "--latest=true"],
        ["update", "react", "--dry-run", "--no-catalog", "--runtime", "node"],
        ["update", "./local", ...PREVIEW],
        ["update", "react@", ...PREVIEW],
        ["update", "@scope", ...PREVIEW],
        ["update", "git+https://example.test/a.git", ...PREVIEW],
        ["update", "réact", ...PREVIEW],
        ["install", "react", ...PREVIEW],
        // The plugin acts on the typed command name, and a leading flag is no command to either side.
        ["--no-color", "update", "react", ...PREVIEW],
        ["update", "react", ...PREVIEW, "--no-color"],
        ["--cwd", ".", "update", "react", ...PREVIEW],
    ].map((args) => { return { args, fixture: "pnpm-root", label: `vis ${args.join(" ")}` }; }),
    // The blanket preview with an ecosystem left on (Node scans and asks the registries), repeated flags, and a typosquat dependency.
    ...[
        [...PREVIEW, "--no-actions", "--no-docker"],
        [...PREVIEW, "--no-docker", "--no-gitlab"],
        [...PREVIEW, "--no-actions"],
        [...PREVIEW, "--no-actions", "--no-actions", "--no-docker", "--no-gitlab"],
        ["--dry-run", ...ECOSYSTEMS_OFF],
        [...PREVIEW, ...ECOSYSTEMS_OFF, "-i"],
        [...PREVIEW, ...ECOSYSTEMS_OFF, "--style", "preserve"],
        [...PREVIEW, ...ECOSYSTEMS_OFF, "--include", "react"],
        [...PREVIEW, ...ECOSYSTEMS_OFF, "-D", "-P"],
        [...PREVIEW, ...ECOSYSTEMS_OFF, "--target", "major"],
        [...PREVIEW, ...ECOSYSTEMS_OFF, "--target", "minor", "-L"],
        [...PREVIEW, ...ECOSYSTEMS_OFF, "--ignore-release-age"],
    ].map((shape) => { return { args: ["update", ...shape], fixture: "pnpm-root", label: `vis update ${shape.join(" ")}` }; }),
    { args: ["update", ...PREVIEW, ...ECOSYSTEMS_OFF], files: { "package.json": JSON.stringify({ ...PACKAGE, dependencies: { lodas: "1.0.0" }, workspaces: ["packages/*"] }) }, fixture: "pnpm-root", label: "a typosquat already in package.json, blanket preview" },
    { args: ["update", ...PREVIEW, ...ECOSYSTEMS_OFF], files: { "package.json": '{ "name": "app", ' }, fixture: "pnpm-root", label: "a package.json Node cannot parse, blanket preview" },
    { args: ["update", ...PREVIEW, ...ECOSYSTEMS_OFF], ci: false, files: ECOSYSTEM_FILES, fixture: "pnpm-root", label: "the blanket preview outside CI, where Node prints the security summary of the typed name" },
    // `--rollback` with a backup to restore, a package, a typosquat, an environment that moves the cache directory, and
    // the flags this port does not read.
    ...[
        { files: { "node_modules/.cache/vis/backup/pnpm-workspace.yaml.bak": "packages: []\n" }, fixture: "pnpm-root", label: "a pnpm backup" },
        { files: { "node_modules/.cache/vis/backup/package.json": "{}\n" }, fixture: "npm-root", label: "an npm backup" },
        { files: { "node_modules/.cache/vis/backup/packages/a/package.json": "{}\n" }, fixture: "yarn-root", label: "a yarn backup" },
        { files: { "node_modules/.cache/vis/backup": "a file" }, fixture: "yarn-berry-root", label: "a file where the backup directory would be" },
    ].map(({ files, fixture, label }) => { return { args: ["update", "--rollback"], files, fixture, label: `--rollback with ${label}` }; }),
    ...[
        ["update", "--rollback", "react"],
        ["update", "--rollback", "--rollback"],
        ["update", "--rollback", "-D", "-P"],
        ["update", "--rollback", "-L", "--target", "latest"],
        ["update", "--rollback", "-i"],
        ["update", "--rollback=true"],
        ["update", "--rollback", "--target", "major"],
    ].map((args) => { return { args, fixture: "pnpm-root", label: `vis ${args.join(" ")}` }; }),
    { args: ["update", "--rollback"], env: { CACHE_DIR: "/tmp/elsewhere" }, fixture: "pnpm-root", label: "--rollback with CACHE_DIR set" },
    { args: ["update", "--rollback"], files: { "package.json": JSON.stringify({ ...PACKAGE, dependencies: { lodas: "1.0.0" }, workspaces: ["packages/*"] }) }, fixture: "pnpm-root", label: "--rollback with a typosquat already in package.json" },
    { args: ["update", "--rollback"], ci: false, fixture: "pnpm-root", label: "--rollback outside CI, where Node prints the security summary of the typed name" },
    // A blanket `--latest` that leads elsewhere: a package, the preview (which scans the ecosystems), `--yes`, the picker,
    // a target other than `latest`, a conflict, or no flag at all.
    ...[
        ["update", "react", "-L"],
        ["update", "-L", "--dry-run"],
        ["update", "-L", "--dry-run", "--no-catalog"],
        ["update", "-L", "-y"],
        ["update", "-L", "--yes"],
        ["update", "-L", "-i"],
        ["update", "-L", "--ignore-release-age"],
        ["update", "--target", "minor"],
        ["update", "-t", "patch"],
        ["update", "--target", "major"],
        ["update", "--target", "latest", "-L"],
        ["update", "-L", "-D", "-P"],
        ["update", "-L", "-L"],
        ["update", "-r"],
        ["update", "--no-catalog"],
        ["update", "-L", "--filter"],
        ["update", "-L", "--style", "preserve"],
        ["up", "-L", "-F", "app"],
    ].map((args) => { return { args, fixture: "pnpm-root", label: `vis ${args.join(" ")}` }; }),
    // The refusal is coloured, and Node scans `package.json` first: a typosquat dependency, a file Node cannot read, and
    // the colour environments.
    { args: ["update", "-L"], files: { "package.json": JSON.stringify({ ...PACKAGE, dependencies: { lodas: "1.0.0" }, workspaces: ["packages/*"] }) }, fixture: "pnpm-root", label: "a typosquat already in package.json" },
    { args: ["update", "-L"], files: { "package.json": JSON.stringify({ ...PACKAGE, devDependencies: { "my-alias": "npm:reaact@^18" }, workspaces: ["packages/*"] }) }, fixture: "pnpm-root", label: "a typosquat behind an alias in package.json" },
    { args: ["update", "-L"], files: { "package.json": '{ "name": "app", ' }, fixture: "pnpm-root", label: "a package.json Node cannot parse" },
    ...[{ FORCE_COLOR: "1" }, { GITHUB_ACTIONS: "true" }, { TERM: "xterm-256color" }].map((env) => {
        return { args: ["update", "-L"], env, fixture: "npm-root", label: `the refusal under ${JSON.stringify(env)}` };
    }),
    { args: ["update", "-L"], ci: false, fixture: "pnpm-root", label: "the refusal outside CI, where Node prints the security summary of the typed name" },
    // Where Node finds no monorepo root it stops with an error. Bun workspaces are no root for Node without a `lerna.json`,
    // which the binary leaves to Node as well, so bun never gets a native answer.
    ...["pnpm-single", "npm-single", "pnpm-bare", "bun-root"].flatMap((fixture) => [
        { args: ["update", "react", ...PREVIEW], fixture, label: "no monorepo root" },
        { args: ["update", "-L"], fixture, label: "no monorepo root for a blanket --latest" },
    ]),
    // Contexts: outside CI, Node's output settings, the environment that picks the installer.
    { args: ["update", "react", ...PREVIEW], ci: false, fixture: "pnpm-root", label: "outside CI, where Node prints the security summary of the typed name" },
    ...[
        { NODE_ENV: "test" },
        { DEBUG: "*" },
        { PAIL_LOG_LEVEL: "error" },
        { CEREBRO_OUTPUT_LEVEL: "1" },
        { MARSHALL_DISABLE_ALL: "1" },
        { MARSHALL_DISABLE_TYPOSQUATS: "1" },
        { VIS_SECURITY_WARNINGS: "1" },
        { VIS_INSTALLER: "npm" },
        { VIS_RUNTIME: "node" },
        { VIS_MONOREPO_ROOT: "/elsewhere" },
        // A width below pail's header: the binary does not read what Node would print there.
        { COLUMNS: "20" },
    ].map((env) => { return { args: ["update", "react", ...PREVIEW], env, fixture: "pnpm-root", label: `environment ${JSON.stringify(env)}` }; }),
    // Configs, pins and markers Node reads.
    ...[
        "export default { security: {} };\n",
        'export default { security: { typosquatAllowlist: ["lodas"] } };\n',
        'export default { install: { backend: "npm" } };\n',
        'export default { runtime: "node" };\n',
    ].map((config) => { return { args: ["update", "react", ...PREVIEW], files: { "vis.config.ts": config }, fixture: "pnpm-root", label: `the config ${config.trim()}` }; }),
    { args: ["update", "react", ...PREVIEW], files: { ".npmrc": "ignore-scripts=true\n" }, fixture: "npm-root", label: "an .npmrc that mentions ignore-scripts" },
    { args: ["update", "react", ...PREVIEW], files: { "package.json": JSON.stringify({ ...PACKAGE, packageManager: "pnpm@9.0.0", workspaces: ["packages/*"] }) }, fixture: "pnpm-root", label: "a packageManager pin" },
    { args: ["update", "react", ...PREVIEW], files: { "bun.lock": "{}\n" }, fixture: "pnpm-root", label: "a bun lockfile beside another manager" },
    { args: ["update", "react", ...PREVIEW], files: { "package-lock.json": "{}\n" }, fixture: "pnpm-root", label: "two lockfile managers" },
    { args: ["update", "react", ...PREVIEW], bin: ["aube"], fixture: "pnpm-root", label: "aube on PATH" },
    { args: ["update", "react", ...PREVIEW], directory: "packages/app", fixture: "pnpm-root", label: "a directory below the monorepo root" },
    { args: ["update", "react", ...PREVIEW], files: { "lerna.json": '{ "packages": [] }\n' }, fixture: "pnpm-root", label: "lerna.json" },
    { args: ["update", "react", ...PREVIEW], files: { "turbo.json": "{}\n" }, fixture: "pnpm-root", label: "turbo.json" },
    { args: ["update", "react", ...PREVIEW], files: { "deno.json": "{}\n" }, fixture: "pnpm-root", label: "a deno file" },
    // The manager's own version call fails or says something on stderr: Node's output then depends on it.
    { args: ["update", "react", ...PREVIEW], env: { STUB_EXIT: "1" }, fixture: "pnpm-root", label: "a manager whose --version fails" },
    { args: ["update", "react", ...PREVIEW], env: { STUB_STDERR: "warn" }, fixture: "pnpm-root", label: "a manager whose --version prints on stderr" },
    { args: ["update", "react", ...PREVIEW], env: { STUB_EXIT: "2", STUB_STDERR: "warn" }, fixture: "npm-root", label: "a manager whose --version prints on stderr and fails" },
];

/** What a delegating run may have left in the log: only the manager's version, which changes nothing. */
const VERSION_ONLY = /^(?:(?:bun|npm|pnpm|yarn):--version\ncwd:[^\n]*\n)?$/;

describe.skipIf(!ready)("vis update --dry-run --no-catalog: native vs Node", () => {
    beforeAll(() => {
        scratch = realpathSync(mkdtempSync(join(tmpdir(), "vis-update-parity-")));
        nativeBinary = join(scratch, "vis");

        // A binary inside the package reads its own location and delegates to `dist/bin.js` itself, which
        // would make a delegation look like a native answer; a copy outside it keeps the stub in charge.
        writeFileSync(nativeBinary, readFileSync(binary as string), { mode: 0o755 });
    });

    afterAll(() => {
        rmSync(scratch, { force: true, recursive: true });
    });

    it.each(PARITY_CASES.map((parity) => [`${parity.fixture}: ${parity.label ?? `vis ${parity.args.join(" ")}`}`, parity] as const))("%s", (_label: string, parity: ParityCase) => {
        expect.assertions(4);

        const { native, node } = both(project(parity.fixture, parity.files), parity.args, parity.env);

        // The native side answered, with what Node prints, and the comparison is about a manager that was asked its version.
        expect(native.stdout).not.toContain(marker);
        expect(native).toStrictEqual(node);
        expect(node.log).toMatch(/^(bun|npm|pnpm|yarn):--version$/m);
        expect(node.stdout).toMatch(/^Would run: /);
    });

    it.each(REFUSAL_CASES.map((parity) => [`${parity.fixture}: ${parity.label ?? `vis ${parity.args.join(" ")}`}`, parity] as const))("refuses %s as Node does", (_label: string, parity: ParityCase) => {
        expect.assertions(5);

        const { native, node } = both(project(parity.fixture, parity.files), parity.args, parity.env);

        // The native side answered with Node's exit code, stderr and (empty) stdout; the manager was never asked its version.
        expect(native.stdout).not.toContain(marker);
        expect(native).toStrictEqual(node);
        expect(node.status).toBe(1);
        expect(node.stderr).toContain("Refusing to run blanket --latest update in a non-interactive context.\n  Re-run with --yes");
        expect(node.log).toBe("");
    });

    it.each(ROLLBACK_CASES.map((parity) => [`${parity.fixture}: ${parity.label ?? `vis ${parity.args.join(" ")}`}`, parity] as const))("reports no backup for %s as Node does", (_label: string, parity: ParityCase) => {
        expect.assertions(6);

        const nodeSide = project(parity.fixture, parity.files);
        const nativeSide = project(parity.fixture, parity.files);
        const locked = (parity.locked ?? []).flatMap((directory) => [join(nodeSide.cwd, directory), join(nativeSide.cwd, directory)]);

        for (const directory of locked) {
            chmodSync(directory, 0o555);
        }

        let node: Run;
        let native: Run;

        try {
            node = runNode(nodeSide, parity.args, parity.env);
            native = runNative(nativeSide, parity.args, parity.env);
        } finally {
            // Deepest first, so that the scratch directory can be removed again.
            for (const directory of locked.toReversed()) {
                chmodSync(directory, 0o755);
            }
        }

        // The same output and exit code, no manager command, and the same files (Node leaves the cache directory behind).
        expect(native.stdout).not.toContain(marker);
        expect(native.stdout).toBe("No backup found. Run 'vis update' first to create a backup.\n");
        expect(native).toStrictEqual(node);
        expect(node.log).toBe("");
        expect(projectFiles(nativeSide)).toStrictEqual(projectFiles(nodeSide));
        expect(native.status).toBe(0);
    });

    it.each(DELEGATED_CASES.map((delegated) => [`${delegated.fixture}: ${delegated.label}`, delegated] as const))("hands %s to Node", (_label: string, delegated: DelegatedCase) => {
        expect.assertions(3);

        const setup = project(delegated.fixture, delegated.files, delegated.directory);

        for (const name of delegated.bin ?? []) {
            writeFileSync(join(setup.bindir, name), "#!/bin/sh\nexit 0\n");
            chmodSync(join(setup.bindir, name), 0o755);
        }

        const native = runNative(setup, delegated.args, delegated.env, delegated.ci ?? true);

        // Delegated before anything is printed, and before any manager command ran: only the version may have been asked.
        expect(native.stdout).toBe(`${marker}\n`);
        expect(native.stderr).toBe("");
        expect(native.log).toMatch(VERSION_ONLY);
    });

    /**
     * Outside CI, with no terminal on stdout and stderr (plan 025, decision 1b): Node prints what it prints in CI, plus the first-run
     * warning for a root with no config (which the binary leaves out), plus, for the typed name `update` (the alias `up` is no command the
     * security plugin acts on), the security summary, an error block for the defaults `vis` merges into every config, which the binary hands
     * to Node. Every case of the CI matrices runs again outside CI, typed and as `up`: where Node printed that block the native side hands the
     * run over before any manager command; anywhere else it does what it does in CI, and when it answers it prints what Node printed but for
     * the first-run warning, with the same log (manager, arguments, working directory, environment) and exit code.
     */
    describe("outside CI", () => {
        const handedOver = (run: Run): boolean => run.stdout.includes(marker);

        // A hand-over runs the stub `node` (which exits with 99) before any manager command: only the version may have been asked.
        const handsOverToNode = (run: Run): void => {
            expect(run.log).toMatch(VERSION_ONLY);
            expect(run.status).toBe(99);
        };

        const answersAsNode = (native: Run, node: Run, [nativeFiles, nodeFiles]: [string[], string[]]): void => {
            expect(native).toStrictEqual({ ...node, stderr: node.stderr.replace(FIRST_RUN_WARNING, "") });
            expect(nativeFiles).toStrictEqual(nodeFiles);
        };
        const cases = [...PARITY_CASES, ...REFUSAL_CASES, ...ROLLBACK_CASES.filter((rollback) => rollback.locked === undefined)].flatMap((parity) => {
            const alias = { ...parity, args: parity.args.map((argument, index) => (index === 0 && argument === "update" ? "up" : argument)), label: `${parity.label ?? `vis ${parity.args.join(" ")}`} (up)` };

            return parity.args[0] === "update" ? [parity, alias] : [parity];
        });

        it.each(cases.map((parity) => [`${parity.fixture}: ${parity.label ?? `vis ${parity.args.join(" ")}`}`, parity] as const))("%s", (_label: string, parity: ParityCase) => {
            expect.assertions(4);

            // A rollback leaves a cache directory behind: each run gets a project of its own, and the files are compared too.
            const apart = parity.args.includes("--rollback");
            const nodeSide = project(parity.fixture, parity.files);
            const nativeSide = apart ? project(parity.fixture, parity.files) : nodeSide;
            const ciSide = apart ? project(parity.fixture, parity.files) : nodeSide;
            const node = runNode(nodeSide, parity.args, parity.env, false);
            const native = runNative(nativeSide, parity.args, parity.env, false);
            const inCi = runNative(ciSide, parity.args, parity.env, true);

            const nodeOnly = NODE_ONLY_OUTPUT.some((text) => node.stderr.includes(text));
            const handed = handedOver(native);

            // Where Node has no text of its own the binary decides as it does in CI: it never answers what it hands over in CI, and hands over
            // more only where the case sets a variable (the colour of a run with no `CI` is read from more of them, and the binary answers
            // only where no colour is on). Where Node printed text of its own, the binary hands over, and only for the typed `update`.
            const decidesAsInCi = handed ? handedOver(inCi) || parity.env !== undefined : !handedOver(inCi);

            expect(nodeOnly ? handed : decidesAsInCi).toBe(true);
            expect(!nodeOnly || parity.args[0] === "update").toBe(true);

            if (handed) {
                handsOverToNode(native);
            } else {
                answersAsNode(native, node, apart ? [projectFiles(nativeSide), projectFiles(nodeSide)] : [[], []]);
            }
        });

        it.each(ROOTS)("%s: answers `vis up` where it hands `vis update` to Node", (fixture: string) => {
            expect.assertions(7);

            const setup = project(fixture);
            const args = ["react", ...PREVIEW];
            const typed = runNode(setup, ["update", ...args], {}, false);
            const alias = runNode(setup, ["up", ...args], {}, false);
            const native = runNative(setup, ["up", ...args], {}, false);

            expect(typed.stderr).toContain("security.policies.installScripts.strict");
            expect(handedOver(runNative(setup, ["update", ...args], {}, false))).toBe(true);
            expect(alias.stderr).not.toContain("security.policies");
            expect(handedOver(native)).toBe(false);
            expect(native).toStrictEqual({ ...alias, stderr: alias.stderr.replace(FIRST_RUN_WARNING, "") });
            expect(alias.stdout).toMatch(/^Would run: /);
            expect(native.log).toMatch(/^(bun|npm|pnpm|yarn):--version$/m);
        });

        it("answers `vis up` at a root that has a config, where Node prints nothing of its own", () => {
            expect.assertions(3);

            const setup = project("pnpm-root", { "vis.config.ts": 'export default { update: { target: "minor" } };\n' });
            const args = ["up", "react", ...PREVIEW];
            const node = runNode(setup, args, {}, false);

            expect(node.stderr).toBe("");
            expect(handedOver(runNative(setup, args, {}, false))).toBe(false);
            expect(runNative(setup, args, {}, false)).toStrictEqual(node);
        });

        // A terminal on stdin: Node asks to create a config at a root that has none, so the binary hands even the alias over.
        it.skipIf(!hasPython)("hands `vis up` at a root with no config to Node when stdin is a terminal", () => {
            expect.assertions(2);

            const setup = project("pnpm-root");
            const environmentOf = { ...environment(setup, {}, false), STUB_LOG: join(scratch, "tty.log"), VIS_FALLBACK_ENTRY: join(scratch, "no-such-entry.js"), VIS_NODE: join(setup.bindir, "node"), VIS_VERSION: version };
            const run = runWithTerminalStdin([nativeBinary, "up", "react", ...PREVIEW], setup.cwd, environmentOf);

            expect(run.stdout).toContain(marker);
            expect(existsSync(join(scratch, "tty.log"))).toBe(false);
        });
    });

    it("prints the security line of each manager's enforcement for `update`, and none for `up`", () => {
        expect.assertions(8);

        const preview = ["react", ...PREVIEW];

        expect(runNative(project("pnpm-root"), ["update", ...preview]).stderr).toContain("security: pnpm blocks build scripts by default.");
        expect(runNative(project("npm-root"), ["update", ...preview]).stderr).toContain("security: npm does not block lifecycle scripts.");
        expect(runNative(project("yarn-root"), ["update", ...preview]).stderr).toContain("security: yarn classic does not support blocking lifecycle scripts.");
        expect(runNative(project("yarn-berry-root"), ["update", ...preview]).stderr).toContain("security: yarn berry supports enableScripts.");
        expect(runNative(project("pnpm-root"), ["up", ...preview]).stderr).toBe("");
        expect(runNative(project("npm-root"), ["up", ...preview]).stderr).toBe("");
        // npm's resolver warning is a plain line after the notice.
        expect(runNative(project("npm-root"), ["up", "react", "-L", ...PREVIEW]).stderr).toBe("npm does not support --latest flag. Packages will be updated within their semver range.\n");
        expect(runNative(project("npm-root"), ["update", "react", "-L", ...PREVIEW]).stderr).toMatch(/^security: .*\nnpm does not support --latest flag\./);
    });

    it("asks the manager for its version and runs nothing else, and answers with an exit code of 0", () => {
        expect.assertions(4);

        const setup = project("pnpm-root");
        const run = runNative(setup, ["update", "react", ...PREVIEW]);

        expect(run.stdout).toBe("Would run: pnpm update react\n");
        expect(run.status).toBe(0);
        expect(run.log).toBe(`pnpm:--version\ncwd:${setup.cwd}\n`);
        expect(runNative(project("yarn-root"), ["up", "react", ...PREVIEW], { STUB_VERSION: "1.22.19" }).stdout).toBe("Would run: yarn upgrade react\n");
    });

    it("hands the call to Node when the package manager is not on PATH, where Node reports the failure", () => {
        expect.assertions(1);

        const setup = project("pnpm-root");

        rmSync(join(setup.bindir, "pnpm"));

        expect(runNative(setup, ["update", "react", ...PREVIEW]).stdout).toContain(marker);
    });

    it("leaves the same files behind as Node, in the project and in HOME", () => {
        expect.assertions(1);

        const nodeSide = project("npm-root");
        const nativeSide = project("npm-root");
        const files = (setup: Setup): string[] => spawnSync("find", [dirname(setup.cwd), "-not", "-path", "*/bin*"], { encoding: "utf8" }).stdout.split("\n").map((path) => path.replace(dirname(setup.cwd), "")).toSorted();

        runNode(nodeSide, ["update", "react", ...PREVIEW]);
        runNative(nativeSide, ["update", "react", ...PREVIEW]);

        expect(files(nativeSide)).toStrictEqual(files(nodeSide));
    });

    it("does not depend on the environment it runs in", () => {
        expect.assertions(2);

        const setup = project("pnpm-root");
        const clean = runNative(setup, ["update", "react", ...PREVIEW]);
        const parent = { ...process.env };

        // Variables of the parent that would change the answer must not reach either side: the runs are built from scratch.
        process.env["FORCE_COLOR"] = "1";
        process.env["MARSHALL_DISABLE_ALL"] = "1";
        process.env["VIS_INSTALLER"] = "npm";

        try {
            expect(runNative(setup, ["update", "react", ...PREVIEW])).toStrictEqual(clean);
            expect(runNode(setup, ["update", "react", ...PREVIEW])).toStrictEqual(clean);
        } finally {
            for (const key of ["FORCE_COLOR", "MARSHALL_DISABLE_ALL", "VIS_INSTALLER"]) {
                if (parent[key] === undefined) {
                    delete process.env[key];
                } else {
                    process.env[key] = parent[key];
                }
            }
        }
    });
});
