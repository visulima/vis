import type { ChildProcess } from "node:child_process";
import { spawn, spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { chmodSync, closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { resolveNativeBinary } from "../../bin/resolve-binary.mjs";
import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import { corepackStubSource } from "./corepack-stub";
import { hasPython, runWithTerminalStdin } from "./stdin-terminal";

/**
 * `vis install` (no packages) exists twice: the Node handler (`src/commands/install/handler.ts`, with the
 * plugins that run around it) and the native path (`native/cli/src/install.rs`). For every fixture below the
 * two get the same arguments and the same environment, with stub package managers on `PATH` that print their
 * name and arguments. The package manager's arguments, stdout, stderr (up to the clock in pail's header) and the
 * exit code must match. The native run's Node is a stub that prints a marker and fails, so a run that quietly
 * delegated is caught: the marker must be absent exactly when the native path is expected to answer, and
 * present for every shape it must leave to Node.
 *
 * The environment is built from scratch, not filtered from the parent's: the runner's colour, CI and
 * package-manager variables (`GITHUB_ACTIONS`, `FORCE_COLOR`, `TERM`, `npm_config_user_agent`, ...) change
 * which path answers and what Node prints, so none of them may reach either side.
 *
 * Needs the native `vis` binary, the built CLI (`dist/bin.js`) and the NAPI addon; skipped otherwise.
 */

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const binary = resolveNativeBinary(packageRoot);
const nodeEntry = join(packageRoot, "dist", "bin.js");
const addonPath = join(packageRoot, "index.js");
const marker = "NATIVE-DELEGATED";
const { version } = JSON.parse(readFileSync(join(packageRoot, "package.json"), "utf8")) as { version: string };

const addonLoads = (): boolean =>
    existsSync(addonPath) && spawnSync(process.execPath, ["--input-type=module", "-e", `await import(${JSON.stringify(pathToFileURL(addonPath).href)});`], { cwd: packageRoot }).status === 0;

const ready = Boolean(binary) && process.platform !== "win32" && existsSync(nodeEntry) && addonLoads();

type Kind = "bun" | "npm" | "pnpm" | "yarn";

const PACKAGE = { name: "app", version: "1.0.0" };

/** Fixtures: a lockfile of one manager, and a workspace marker (a root) or not. */
const FIXTURES: Record<string, { files: Record<string, string>; kind: Kind }> = {
    "bun-root": { files: { "bun.lock": "{}\n", "package.json": JSON.stringify({ ...PACKAGE, workspaces: ["packages/*"] }) }, kind: "bun" },
    "bun-single": { files: { "bun.lock": "{}\n", "package.json": JSON.stringify(PACKAGE) }, kind: "bun" },
    "npm-root": { files: { "package-lock.json": "{}\n", "package.json": JSON.stringify({ ...PACKAGE, workspaces: ["packages/*"] }) }, kind: "npm" },
    "npm-single": { files: { "package-lock.json": "{}\n", "package.json": JSON.stringify(PACKAGE) }, kind: "npm" },
    "pnpm-bare": { files: { "package.json": JSON.stringify(PACKAGE) }, kind: "pnpm" },
    "pnpm-root": { files: { "package.json": JSON.stringify(PACKAGE), "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages: []\n" }, kind: "pnpm" },
    "pnpm-single": { files: { "package.json": JSON.stringify(PACKAGE), "pnpm-lock.yaml": "lockfileVersion: 9\n" }, kind: "pnpm" },
    "yarn-berry-root": {
        files: { ".yarnrc.yml": "nodeLinker: node-modules\n", "package.json": JSON.stringify({ ...PACKAGE, workspaces: ["packages/*"] }), "yarn.lock": "# yarn lockfile\n" },
        kind: "yarn",
    },
    "yarn-root": { files: { "package.json": JSON.stringify({ ...PACKAGE, workspaces: ["packages/*"] }), "yarn.lock": "# yarn lockfile\n" }, kind: "yarn" },
    "yarn-single": { files: { "package.json": JSON.stringify(PACKAGE), "yarn.lock": "# yarn lockfile\n" }, kind: "yarn" },
};

let scratch: string;
let nativeBinary: string;
let counter: number;

const STUBS = ["bun", "npm", "pnpm", "yarn"] as const;

// Prints `<name>:<arguments>` on stdout, then whatever the case asks for: a line on stderr, a line on stdout,
// an exit code, a lockfile written over the project's (`STUB_LOCKFILE`, a file to copy). The knobs come from the
// environment the case passes to both sides.
const stubSource = (name: string): string =>
    [
        "#!/bin/sh",
        `echo "${name}:$*"`,
        'if [ -n "$STUB_LOCKFILE" ]; then cp "$STUB_LOCKFILE" pnpm-lock.yaml; fi',
        'if [ -n "$STUB_STDERR" ]; then echo "$STUB_STDERR" >&2; fi',
        'if [ -n "$STUB_STDOUT" ]; then echo "$STUB_STDOUT"; fi',
        'if [ -n "$STUB_KILL" ]; then kill -"$STUB_KILL" $$; fi',
        'if [ -n "$STUB_ENV" ]; then env | grep -E "^(CEREBRO_|VIS_MONOREPO_ROOT|FORCE_COLOR|NO_COLOR)" | sort; fi',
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

/** A value that takes the variable out of the environment altogether. */
const UNSET = "\0unset";

/** Environment without the variables a case unsets. */
const withoutUnset = (env: Record<string, string>): Record<string, string> => Object.fromEntries(Object.entries(env).filter(([, value]) => value !== UNSET));

/** The clock in pail's header and the process id in the Node runtime's own warnings differ between runs. */
const normalize = (text: string): string => text.replaceAll(/\d{2}:\d{2}:\d{2}/g, "HH:MM:SS").replaceAll(/\(node:\d+\)/g, "(node:PID)");

interface Run {
    status: number | null;
    stderr: string;
    stdout: string;
}

const capture = (command: string, args: string[], cwd: string, env: Record<string, string>): Run => {
    const name = randomUUID();
    const out = join(scratch, `${name}.out`);
    const err = join(scratch, `${name}.err`);
    const outFd = openSync(out, "w");
    const errFd = openSync(err, "w");

    try {
        const { status } = spawnSync(command, args, { cwd, env, stdio: ["ignore", outFd, errFd] });

        return { status, stderr: normalize(readFileSync(err, "utf8")), stdout: normalize(readFileSync(out, "utf8")) };
    } finally {
        closeSync(outFd);
        closeSync(errFd);
    }
};

const runNode = (setup: Setup, args: string[], extra: Record<string, string> = {}, ci = true): Run =>
    capture(process.execPath, [nodeEntry, ...args], setup.cwd, withoutUnset(environment(setup, extra, ci)));

const runNative = (setup: Setup, args: string[], extra: Record<string, string> = {}, ci = true): Run =>
    capture(nativeBinary, args, setup.cwd, {
        ...withoutUnset(environment(setup, extra, ci)),
        VIS_FALLBACK_ENTRY: join(scratch, "no-such-entry.js"),
        VIS_NODE: join(setup.bindir, "node"),
        VIS_VERSION: version,
    });

/** Both sides run the same call. */
const both = (setup: Setup, args: string[], extra: Record<string, string> = {}): { native: Run; node: Run } => {
    return { native: runNative(setup, args, extra), node: runNode(setup, args, extra) };
};

const PEER_WARNING = "WARN  unmet peer react@18.0.0";

/** What Node prints on stderr, outside CI, for a workspace root that has no `vis.config` (`config-loader.ts`); the binary leaves it out. */
const FIRST_RUN_WARNING = "No vis.config.ts found. Run 'vis init' to create one with best-practice security defaults.\n";

/**
 * What Node prints outside CI, or in it too, that the binary does not: the summary of the security config that comes before `install`, `add`
 * and `update` at a monorepo root (outside CI only), and the notice about a config found where Node finds no workspace. A run whose Node
 * output holds one of them must be handed to Node.
 */
const NODE_ONLY_OUTPUT = ["security.policies.installScripts.strict", "No workspace found, so vis is ignoring"];
const PACKAGE_MANAGER_LINE = /^(bun|npm|pnpm|yarn):/m;
const COREPACK_LINE = /^corepack:(npm|pnpm|yarn) /m;

/** A stub `corepack` that writes its arguments, working directory and environment (see `corepack-stub.ts`). */
const addCorepack = (setup: Setup): void => {
    writeFileSync(join(setup.bindir, "corepack"), corepackStubSource("stdout"));
    chmodSync(join(setup.bindir, "corepack"), 0o755);
};

/** The `package.json` of a fixture with a `packageManager` field of the given value. */
const withPin = (fixture: string, pin: unknown): Record<string, string> => {
    const base = JSON.parse((FIXTURES[fixture] as (typeof FIXTURES)[string]).files["package.json"] as string) as Record<string, unknown>;

    return { "package.json": JSON.stringify({ ...base, packageManager: pin }) };
};

/** A case the native side must answer with exactly what Node prints. */
interface ParityCase {
    args: string[];
    /** A stub `corepack` is on PATH of both sides: the run goes through it (`used`) or starts the manager itself (`idle`). */
    corepack?: "idle" | "used";
    /** Environment added to both sides. */
    env?: Record<string, string>;
    /** Files written over the fixture's. */
    files?: Record<string, string>;
    fixture: string;
    label?: string;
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
    /** Files without an execute bit added to the bin directory. */
    plain?: string[];
}

const SHAPES: string[][] = [
    ["install"],
    ["i"],
    ["install", "--no-frozen-lockfile"],
    ["install", "--frozen-lockfile", "-D"],
    ["install", "--prod", "--offline"],
    ["install", "-P", "-f", "--lockfile-only"],
    ["install", "--no-optional", "--silent"],
    ["install", "-s", "-r"],
    ["install", "-r", "-w", "-F", "app"],
    ["install", "--filter=a", "--filter=b", "--dev"],
    ["install", "--run-scripts"],
    ["install", "--no-frozen-lockfile", "--lockfile-only"],
    ["install", "--force", "--no-frozen-lockfile", "--offline"],
    ["install", "--ci"],
    ["install", "--ci", "--no-frozen-lockfile", "--silent"],
];

/**
 * Without `--offline` both sides check the lockfile against the release-age and trust policies around the manager, which
 * asks the registry (see "the lockfile check" below, with a stub registry). Every case that is about something else adds
 * `--offline`, so it neither asks a registry nor writes a ledger, and both sides can share one project.
 */
const offline = (args: string[]): string[] => (args.includes("--offline") ? args : [...args, "--offline"]);

const DEFINE_CONFIG = 'import { defineConfig } from "@visulima/vis/config";\n\nexport default defineConfig({ update: { target: "minor" } });\n';

/** An installed `@visulima/vis` that exports `./config`, as the package does. */
const INSTALLED_VIS: Record<string, string> = {
    "node_modules/@visulima/vis/dist/config.js": "export const defineConfig = (config) => config;\n",
    "node_modules/@visulima/vis/package.json": JSON.stringify({ exports: { "./config": "./dist/config.js" }, name: "@visulima/vis", type: "module" }),
};

const manifest = (dependencies: Record<string, unknown>, field = "dependencies"): Record<string, string> => {
    return { "package.json": JSON.stringify({ ...PACKAGE, [field]: dependencies }) };
};

const INTEGRITY = {
    sha256: `sha256.${"ab12".repeat(16)}`,
    sha512: `sha512.${"0f9e".repeat(32)}`,
};

/**
 * A `packageManager` pin that names the detected manager: Node starts the manager through `corepack`, with the manager as its first argument, where a
 * `corepack` is on PATH, and the manager itself where none is. The stub `corepack` writes its arguments, working directory
 * and whole environment to stdout, so the comparison covers what the child is started with and not only what it prints.
 */
const COREPACK_CASES: ParityCase[] = [
    // Each manager at versions on either side of the ones the resolvers branch on, in a root and not.
    ...(
        [
            ["pnpm-single", "pnpm@9.0.0"],
            ["pnpm-single", "pnpm@10.0.0-rc.1"],
            ["pnpm-root", "pnpm@12.15.0"],
            ["pnpm-bare", "pnpm@11.28.2"],
            ["yarn-single", "yarn@1.22.22"],
            ["yarn-berry-root", "yarn@4.1.0"],
            ["yarn-single", "yarn@4.1.0"],
            ["npm-single", "npm@10.9.0"],
            ["npm-root", "npm@11.0.0"],
        ] as const
    ).flatMap(([fixture, pin]) =>
        [["install"], ["install", "--no-frozen-lockfile"], ["install", "--prod", "--silent"], ["install", "--ci"]].map((args): ParityCase => {
            return { args, corepack: "used", files: withPin(fixture, pin), fixture, label: `${pin}: vis ${args.join(" ")}` };
        }),
    ),
    // Every flag shape the native side parses, with a pin.
    ...SHAPES.map((args): ParityCase => {
        return { args, corepack: "used", files: withPin("pnpm-single", "pnpm@9.0.0"), fixture: "pnpm-single", label: `pnpm@9.0.0, shape: vis ${args.join(" ")}` };
    }),
    // A pin with `workspaces` and no lockfile makes the directory a root for npm and yarn too.
    ...(["npm@10.9.0", "yarn@4.1.0"] as const).map((pin): ParityCase => {
        return { args: ["install"], corepack: "used", files: { "package.json": JSON.stringify({ ...PACKAGE, packageManager: pin, workspaces: ["packages/*"] }) }, fixture: "pnpm-bare", label: `${pin} with workspaces and no lockfile` };
    }),
    // A pin and a workspace file without a lockfile makes the directory a root, and the security notice follows.
    { args: ["install"], corepack: "used", files: { ...withPin("pnpm-bare", "pnpm@9.0.0"), "pnpm-workspace.yaml": "packages: []\n" }, fixture: "pnpm-bare", label: "a pin and a workspace file without a lockfile" },
    { args: ["i"], corepack: "used", files: { ...withPin("pnpm-bare", "pnpm@9.0.0"), "pnpm-workspace.yaml": "packages: []\n" }, fixture: "pnpm-bare", label: "the same, typed as the alias" },
    // An integrity suffix is Corepack's to check.
    { args: ["install"], corepack: "used", files: withPin("pnpm-single", `pnpm@9.0.0+${INTEGRITY.sha512}`), fixture: "pnpm-single", label: "a pin with a sha512 integrity hash" },
    { args: ["install"], corepack: "used", files: withPin("yarn-berry-root", `yarn@4.1.0+${INTEGRITY.sha256}`), fixture: "yarn-berry-root", label: "a pin with a sha256 integrity hash" },
    // The environment goes to Corepack untouched: it reads the `COREPACK_*` variables itself, and vis neither sets nor removes any.
    ...[
        { COREPACK_ENABLE_STRICT: "0" },
        { COREPACK_ENABLE_DOWNLOAD_PROMPT: "1", COREPACK_HOME: "/corepack-home", COREPACK_NPM_REGISTRY: "https://registry.example.test" },
        { COREPACK_DEFAULT_TO_LATEST: "0", COREPACK_ENABLE_AUTO_PIN: "0", COREPACK_ENABLE_NETWORK: "0", COREPACK_ENABLE_PROJECT_SPEC: "0", COREPACK_INTEGRITY_KEYS: "0" },
        { COREPACK_ENABLE_UNSAFE_CUSTOM_URLS: "1", COREPACK_ON_UNVERIFIED_DOWNLOAD: "warn" },
    ].map((env): ParityCase => {
        return { args: ["install"], corepack: "used", env, files: withPin("pnpm-single", "pnpm@9.0.0"), fixture: "pnpm-single", label: `with ${Object.keys(env).join(", ")}` };
    }),
    // What Corepack prints and how it ends are the run's.
    { args: ["install"], corepack: "used", env: { STUB_STDERR: PEER_WARNING }, files: withPin("pnpm-single", "pnpm@9.0.0"), fixture: "pnpm-single", label: "a pin, peer warning from Corepack" },
    { args: ["install"], corepack: "used", env: { STUB_EXIT: "1", STUB_STDERR: "Error: This project is configured to use yarn" }, files: withPin("pnpm-single", "pnpm@9.0.0"), fixture: "pnpm-single", label: "a pin, Corepack refuses" },
    { args: ["install"], corepack: "used", env: { STUB_EXIT: "130" }, files: withPin("pnpm-single", "pnpm@9.0.0"), fixture: "pnpm-single", label: "a pin, exit code 130" },
    // Colour environments change the header of the peer hint and the output level the child gets.
    ...COLOUR_ENVIRONMENTS.map((colour): ParityCase => {
        return { args: ["install"], corepack: "used", env: { ...colour, STUB_STDERR: PEER_WARNING }, files: withPin("pnpm-root", "pnpm@9.0.0"), fixture: "pnpm-root", label: `a pin in ${JSON.stringify(colour)}` };
    }),
    // Outside a monorepo root Node loads no config, so `install.corepack: false` there changes nothing.
    { args: ["install"], corepack: "used", files: { ...withPin("pnpm-single", "pnpm@9.0.0"), "vis.config.ts": "export default { install: { corepack: false } };\n" }, fixture: "pnpm-single", label: "a pin and install.corepack off in a config Node ignores" },
    // `corepack` on PATH starts nothing when no pin names a manager.
    { args: ["install"], corepack: "idle", fixture: "pnpm-single", label: "no pin, corepack on PATH" },
    // No `corepack` on PATH: Node starts the pinned manager itself.
    { args: ["install"], files: withPin("pnpm-single", "pnpm@9.0.0"), fixture: "pnpm-single", label: "a pin, no corepack on PATH" },
    { args: ["install"], files: withPin("yarn-berry-root", "yarn@4.1.0"), fixture: "yarn-berry-root", label: "a yarn pin, no corepack on PATH" },
];

const PARITY_CASES: ParityCase[] = [
    ...Object.keys(FIXTURES).flatMap((fixture) => SHAPES.map((args) => { return { args, fixture }; })),
    ...COREPACK_CASES,
    // The security notice is printed for each manager's default setup in a root, and not for the alias.
    { args: ["install"], files: { ".npmrc": "registry=https://registry.example.test/\n" }, fixture: "npm-root", label: "an .npmrc without ignore-scripts" },
    // A config literal in the root that holds no key Node evaluates.
    { args: ["install"], files: { "vis.config.ts": 'export default { update: { target: "minor" } };\n' }, fixture: "pnpm-root", label: "a config literal" },
    { args: ["install"], files: { "vis.config.json": "{}\n" }, fixture: "pnpm-root", label: "a json config, which Node never loads" },
    { args: ["install"], files: { "vis.config.ts": "export default {};\n" }, fixture: "pnpm-single", label: "a config outside a root, which Node ignores" },
    { args: ["install"], files: { ...INSTALLED_VIS, "vis.config.ts": DEFINE_CONFIG }, fixture: "pnpm-root", label: "a defineConfig config with @visulima/vis installed" },
    // A yarn.lock with the classic header names yarn 1, so neither side picks berry's `--immutable`.
    { args: ["install"], files: { "yarn.lock": "# THIS IS AN AUTOGENERATED FILE. DO NOT EDIT THIS FILE DIRECTLY.\n# yarn lockfile v1\n" }, fixture: "yarn-single", label: "a yarn classic lockfile" },
    // The peer-dependency hint, wrapped to COLUMNS.
    ...["pnpm-single", "pnpm-root", "npm-single", "yarn-single"].flatMap((fixture) =>
        ["80", "50", "100"].map((columns) => { return { args: ["install"], env: { COLUMNS: columns, STUB_STDERR: PEER_WARNING }, fixture, label: `peer warning at ${columns} columns` }; }),
    ),
    { args: ["install"], env: { COLUMNS: UNSET, STUB_STDERR: PEER_WARNING }, fixture: "pnpm-single", label: "peer warning with COLUMNS unset, as in CI" },
    { args: ["install"], env: { STUB_STDOUT: "Issues with peer dependencies found" }, fixture: "pnpm-single", label: "peer warning on stdout" },
    ...["npm ERR! code ERESOLVE", "warning pkg has unmet peer dependency x", "YN0060: incompatible peer", "bun: incorrect peer dependency"].map((text) => {
        return {
            args: ["install"],
            env: { STUB_STDERR: text },
            fixture: "pnpm-single",
            label: `peer pattern ${text}`,
        };
    }),
    { args: ["install", "--silent"], env: { STUB_STDERR: PEER_WARNING }, fixture: "pnpm-single", label: "peer warning, --silent" },
    { args: ["install"], env: { STUB_EXIT: "3", STUB_STDERR: PEER_WARNING }, fixture: "pnpm-single", label: "peer warning, failing manager" },
    { args: ["install"], env: { STUB_STDERR: "unmet_peer is no warning" }, fixture: "pnpm-single", label: "text that is no peer warning" },
    // In a colour environment: the peer hint's header, the security notice of a root, and the environment the manager runs in.
    ...COLOUR_ENVIRONMENTS.flatMap((colour): ParityCase[] => [
        { args: ["install"], env: { ...colour, STUB_STDERR: PEER_WARNING }, fixture: "pnpm-single", label: `peer warning in ${JSON.stringify(colour)}` },
        { args: ["install"], env: { ...colour, STUB_STDERR: PEER_WARNING }, fixture: "pnpm-root", label: `peer warning and security notice in ${JSON.stringify(colour)}` },
        { args: ["install", "--silent"], env: { ...colour, STUB_ENV: "1" }, fixture: "npm-root", label: `the manager's environment in ${JSON.stringify(colour)}` },
    ]),
    // What Node's startup adds to the environment the package manager runs in.
    ...["pnpm-root", "pnpm-single"].map((fixture) => { return { args: ["install"], env: { STUB_ENV: "1" }, fixture, label: "the environment the manager runs in" }; }),
    // The exit code is the package manager's.
    ...["1", "2", "130"].map((code) => { return { args: ["install"], env: { STUB_EXIT: code }, fixture: "pnpm-single", label: `exit code ${code}` }; }),
    // A scan that finds nothing, for scoped and aliased names too.
    { args: ["install"], files: manifest({ "@scope/pkg": "1.0.0", alias: "npm:real-package@^1", react: "18.0.0" }), fixture: "pnpm-single", label: "names that match no typosquat" },
    { args: ["install"], files: manifest({ "zzz-not-a-package-name": "1.0.0" }, "peerDependencies"), fixture: "pnpm-single", label: "a clean peer dependency" },
];

const DELEGATED_CASES: DelegatedCase[] = [
    // Typosquat hits in each of the four maps, by name, by scoped name and by alias.
    ...["dependencies", "devDependencies", "optionalDependencies", "peerDependencies"].flatMap((field) => [
        { args: ["install"], files: manifest({ lodas: "1.0.0" }, field), fixture: "pnpm-single", label: `a typosquat in ${field}` },
        { args: ["install"], files: manifest({ ok: "npm:lodas@1.0.0" }, field), fixture: "pnpm-single", label: `an alias to a typosquat in ${field}` },
        { args: ["install"], files: manifest({ "@scope/lodas": "1.0.0" }, field), fixture: "pnpm-single", label: `a scoped typosquat in ${field}` },
    ]),
    { args: ["install"], files: { "package.json": "{ not json" }, fixture: "pnpm-single", label: "an unparsable package.json" },
    { args: ["install"], files: manifest({ a: 1 }), fixture: "pnpm-single", label: "a dependency that is no string" },
    { args: ["install"], files: { "package.json": JSON.stringify({ ...PACKAGE, dependencies: "lodash" }) }, fixture: "pnpm-single", label: "dependencies that are no map" },
    // Shapes of the command line.
    ...[
        ["install", "react"],
        ["install", "--ci", "--ci"],
        ["install", "--prefer-offline"],
        ["install", "--installer", "npm"],
        ["install", "--no-aube"],
        ["install", "--no-typosquat-check"],
        ["install", "--no-marshall-check"],
        ["install", "--cwd", "."],
        ["install", "--config", "x.ts"],
        ["install", "--runtime", "node"],
        ["install", "--force", "--force"],
        ["install", "-D", "--dev"],
        ["install", "-D", "--prod"],
        ["install", "--frozen-lockfile", "--no-frozen-lockfile"],
        ["install", "-F"],
        ["install", "--filter", "-D"],
        ["install", "-Df"],
        ["install", "--force=true"],
        ["install", "--", "x"],
        // A token the command does not declare is its handler's (it takes a positional), whatever it looks like.
        ["install", "--frobnicate"],
        ["install", "--forse"],
        ["install", "-x"],
        ["install", "-5"],
        ["install", "--exact"],
        ["install", "--optional"],
        ["install", "--silent", "extra"],
        ["install", "--filter", "app", "extra"],
        ["install", "--filter", "app", "--frobnicate"],
        // A colour flag is read from the arguments by Node's detection.
        ["install", "--no-color"],
        ["install", "--color"],
    ].map((args) => { return { args, fixture: "pnpm-single", label: `vis ${args.join(" ")}` }; }),
    // Contexts: colour, Node's output settings, the environment that picks the installer.
    ...[
        ...DELEGATED_COLOUR_ENVIRONMENTS,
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
        { COLUMNS: "20" },
    ].map((env) => { return { args: ["install"], env, fixture: "pnpm-single", label: `environment ${JSON.stringify(env)}` }; }),
    // Configs, pins and markers Node reads.
    ...[
        "export default { security: {} };\n",
        'export default { install: { backend: "npm" } };\n',
        'export default { runtime: "node" };\n',
        'export default { update: { target: ["m", "inor"].join("") } };\n',
    ].map((config) => { return { args: ["install"], files: { "vis.config.ts": config }, fixture: "pnpm-root", label: `the config ${config.trim()}` }; }),
    { args: ["install"], files: { "vis.config.ts": DEFINE_CONFIG }, fixture: "pnpm-root", label: "a defineConfig config before @visulima/vis is installed" },
    { args: ["install"], files: { ".npmrc": "ignore-scripts=true\n" }, fixture: "npm-root", label: "an .npmrc that mentions ignore-scripts" },
    { args: ["install"], files: { ".yarnrc.yml": "enableScripts: false\n" }, fixture: "yarn-berry-root", label: "a .yarnrc.yml that mentions enableScripts" },
    // A pin Corepack, or the native side, cannot run the way Node does.
    ...[
        ["pnpm@^9.0.0", "pnpm-single", "a range"],
        ["pnpm@9", "pnpm-single", "a major version only"],
        ["pnpm", "pnpm-single", "no version"],
        ["pnpm@9.0.0+sha512.XYZ", "pnpm-single", "an integrity suffix that is no hex"],
        ["pnpm@9.0.0+md5.ab12", "pnpm-single", "an integrity algorithm Corepack does not know"],
        ["bun@1.1.0", "bun-single", "a manager Corepack does not run"],
        ["deno@1.0.0", "pnpm-single", "a manager vis does not know"],
        ["npm@10.0.0", "pnpm-single", "a pin of another manager than the lockfile's"],
        ["yarn@4.1.0", "npm-single", "a yarn pin beside an npm lockfile"],
        [9, "pnpm-single", "a pin that is no string"],
    ].map(([pin, fixture, what]): DelegatedCase => {
        return { args: ["install"], bin: ["corepack"], files: withPin(fixture as string, pin), fixture: fixture as string, label: `a pin of ${what} (${String(pin)})` };
    }),
    { args: ["install"], bin: ["corepack"], files: { ...withPin("pnpm-root", "pnpm@9.0.0"), "vis.config.ts": "export default { install: { corepack: false } };\n" }, fixture: "pnpm-root", label: "a pin and install.corepack off" },
    { args: ["install"], bin: ["corepack"], files: { ...withPin("pnpm-root", "pnpm@9.0.0"), "vis.config.ts": "export default { install: { corepack: true } };\n" }, fixture: "pnpm-root", label: "a pin and install.corepack true" },
    { args: ["install"], bin: ["corepack"], files: { ...withPin("pnpm-root", "pnpm@9.0.0"), "vis.config.ts": 'export default { install: { corepack: "auto" } };\n' }, fixture: "pnpm-root", label: "a pin and install.corepack auto" },
    { args: ["install"], bin: ["aube", "corepack"], files: withPin("pnpm-single", "pnpm@9.0.0"), fixture: "pnpm-single", label: "a pin and aube on PATH" },
    { args: ["install"], bin: ["corepack"], env: { VIS_INSTALLER: "pnpm" }, files: withPin("pnpm-single", "pnpm@9.0.0"), fixture: "pnpm-single", label: "a pin and VIS_INSTALLER" },
    { args: ["install"], bin: ["corepack"], directory: "packages/app", files: { ...withPin("pnpm-root", "pnpm@9.0.0"), "packages/app/package.json": JSON.stringify({ name: "app" }) }, fixture: "pnpm-root", label: "a pin in an ancestor" },
    { args: ["install"], files: withPin("pnpm-single", "pnpm@9.0.0"), fixture: "pnpm-single", label: "a pin, corepack on PATH but the file has no execute bit", plain: ["corepack"] },
    { args: ["install"], files: { "bun.lock": "{}\n" }, fixture: "pnpm-single", label: "a bun lockfile beside another manager" },
    { args: ["install"], files: { "pnpm-lock.yaml": "lockfileVersion: 9\n" }, fixture: "npm-single", label: "two lockfile managers" },
    { args: ["install"], bin: ["aube"], fixture: "pnpm-single", label: "aube on PATH" },
    { args: ["install"], directory: "packages/app", fixture: "pnpm-root", label: "a directory below the monorepo root" },
    { args: ["install"], files: { "lerna.json": '{ "packages": [] }\n' }, fixture: "pnpm-single", label: "lerna.json" },
    { args: ["install"], files: { "turbo.json": "{}\n" }, fixture: "pnpm-single", label: "turbo.json" },
    { args: ["install"], files: { "deno.json": "{}\n" }, fixture: "pnpm-single", label: "a deno file" },
];

describe.skipIf(!ready)("vis install: native vs Node", () => {
    beforeAll(() => {
        counter = 0;
        scratch = realpathSync(mkdtempSync(join(tmpdir(), "vis-install-parity-")));
        nativeBinary = join(scratch, "vis");

        // A binary inside the package reads its own location and delegates to `dist/bin.js` itself, which
        // would make a delegation look like a native answer; a copy outside it keeps the stub in charge.
        writeFileSync(nativeBinary, readFileSync(binary as string), { mode: 0o755 });
    });

    afterAll(() => {
        rmSync(scratch, { force: true, recursive: true });
    });

    it.each(PARITY_CASES.map((parity) => [`${parity.fixture}: ${parity.label ?? `vis ${parity.args.join(" ")}`}`, parity] as const))("%s", (_label: string, parity: ParityCase) => {
        expect.assertions(3);

        const setup = project(parity.fixture, parity.files);

        if (parity.corepack !== undefined) {
            addCorepack(setup);
        }

        const { native, node } = both(setup, offline(parity.args), parity.env);

        // The native side answered, with what Node prints, and the comparison is about a manager that ran: Corepack when the
        // case expects the run to go through it, the manager itself otherwise.
        expect(native.stdout).not.toContain(marker);
        expect(native).toStrictEqual(node);
        expect(node.stdout).toMatch(parity.corepack === "used" ? COREPACK_LINE : PACKAGE_MANAGER_LINE);
    });

    it.each(DELEGATED_CASES.map((delegated) => [`${delegated.fixture}: ${delegated.label}`, delegated] as const))("hands %s to Node", (_label: string, delegated: DelegatedCase) => {
        expect.assertions(2);

        const setup = project(delegated.fixture, delegated.files, delegated.directory);

        for (const name of delegated.bin ?? []) {
            writeFileSync(join(setup.bindir, name), "#!/bin/sh\nexit 0\n");
            chmodSync(join(setup.bindir, name), 0o755);
        }

        for (const name of delegated.plain ?? []) {
            writeFileSync(join(setup.bindir, name), "#!/bin/sh\nexit 0\n", { mode: 0o644 });
        }

        const native = runNative(setup, offline(delegated.args), delegated.env, delegated.ci ?? true);

        expect(native.stdout).toContain(marker);
        expect(native.stdout).not.toMatch(PACKAGE_MANAGER_LINE);
    });

    it("lets Node start the pinned manager itself when install.corepack is off, which the native side hands to Node", () => {
        expect.assertions(3);

        const setup = project("pnpm-root", { ...withPin("pnpm-root", "pnpm@9.0.0"), "vis.config.ts": "export default { install: { corepack: false } };\n" });

        addCorepack(setup);

        const node = runNode(setup, offline(["install"]));

        // Node reads the config at the root and runs the manager without Corepack.
        expect(node.stdout).toMatch(PACKAGE_MANAGER_LINE);
        expect(node.stdout).not.toMatch(COREPACK_LINE);
        expect(runNative(setup, offline(["install"])).stdout).toBe(`${marker}\n`);
    });

    /**
     * Outside CI, with no terminal on stdout and stderr (plan 025, decision 1b): Node prints what it prints in CI, plus the first-run
     * warning for a root with no config (which the binary leaves out), plus, at a monorepo root and for the typed name only, the security
     * summary (an error block for the defaults `vis` merges into every config), which the binary hands to Node. Every case of the CI
     * matrices runs again with `CI` unset: the native side must hand the run to Node exactly where Node printed text of its own, and
     * otherwise print what Node printed but for the first-run warning, with the same manager, arguments, working directory,
     * environment (the stubs print it) and exit code.
     */
    describe("outside CI", () => {
        const answered = (native: Run, node: Run): void => {
            expect(native.stdout).not.toContain(marker);
            expect(native).toStrictEqual({ ...node, stderr: node.stderr.replace(FIRST_RUN_WARNING, "") });
        };

        const ranNoManager = (native: Run): void => {
            expect(native.stdout).not.toMatch(PACKAGE_MANAGER_LINE);
            expect(native.stdout).not.toMatch(COREPACK_LINE);
        };

        const handedOver = (native: Run): void => {
            expect(native.stdout).toContain(marker);
            ranNoManager(native);
        };

        it.each(PARITY_CASES.map((parity) => [`${parity.fixture}: ${parity.label ?? `vis ${parity.args.join(" ")}`}`, parity] as const))("%s", (_label: string, parity: ParityCase) => {
            expect.assertions(5);

            const setup = project(parity.fixture, parity.files);

            if (parity.corepack !== undefined) {
                addCorepack(setup);
            }

            const node = runNode(setup, offline(parity.args), parity.env, false);
            const native = runNative(setup, offline(parity.args), parity.env, false);
            const nodeOnly = NODE_ONLY_OUTPUT.some((text) => node.stderr.includes(text));

            // The binary hands over exactly where Node printed text of its own, and anywhere else Node prints no security summary.
            expect(native.stdout.includes(marker)).toBe(nodeOnly);
            expect(nodeOnly || !node.stderr.includes("security.policies")).toBe(true);

            if (nodeOnly) {
                ranNoManager(native);
            } else {
                answered(native, node);
            }

            expect(node.stdout).toMatch(parity.corepack === "used" ? COREPACK_LINE : PACKAGE_MANAGER_LINE);
        });

        // Where Node finds no monorepo root it loads no config and runs no plugin, so outside CI it prints what it prints in CI.
        it.each(["pnpm-single", "pnpm-bare", "npm-single", "yarn-single", "bun-single"].flatMap((fixture) => SHAPES.map((args) => [fixture, args] as const)))("%s: answers `vis %j` where Node finds no root", (fixture: string, args: string[]) => {
            expect.assertions(4);

            const setup = project(fixture);
            const node = runNode(setup, offline(args), {}, false);
            const native = runNative(setup, offline(args), {}, false);

            answered(native, node);
            expect(node.stderr).not.toContain("No vis.config.ts found");
            expect(node.stdout).toMatch(PACKAGE_MANAGER_LINE);
        });

        it.each(["npm-single", "pnpm-single", "pnpm-bare"])("%s: leaves the same files behind as Node, in the project and in HOME", (fixture: string) => {
            expect.assertions(2);

            // Each side in a project and a home of its own, so one cannot see what the other wrote.
            const tree = (setup: Setup): string[] => [...readdirSync(dirname(setup.cwd), { recursive: true }).map(String)].filter((path) => !path.startsWith("bin")).toSorted();
            const nodeSide = project(fixture);
            const nativeSide = project(fixture);
            const before = tree(nodeSide);

            runNode(nodeSide, offline(["install"]), {}, false);
            runNative(nativeSide, offline(["install"]), {}, false);

            expect(tree(nativeSide)).toStrictEqual(tree(nodeSide));
            expect(tree(nodeSide)).toStrictEqual(before);
        });

        // The lockfile check of a run without `--offline` asks the registry (Node reads the `.npmrc` of a root, and outside one asks
        // `registry.npmjs.org`); outside CI only the runs with `--offline` have been compared with Node's, so the others stay in Node.
        it.each([["install"], ["i"], ["install", "--ci"], ["install", "--no-frozen-lockfile"]])("hands `vis %j`, which checks the lockfile online, to Node before the manager runs", (...args: string[]) => {
            expect.assertions(3);

            const native = runNative(project("pnpm-single"), args, {}, false);

            expect(native.stdout).toContain(marker);
            expect(native.stdout).not.toMatch(PACKAGE_MANAGER_LINE);
            expect(native.status).toBe(99);
        });

        // A manager that ends on a signal ends the run with status 1 (Node reports a child without an exit code as 1), and a code it exits with
        // is passed on; both outside CI as in it.
        it.each([["TERM"], ["KILL"], ["INT"]])("ends as Node does when the manager is killed by SIG%s", (signal: string) => {
            expect.assertions(3);

            const setup = project("pnpm-single");
            const node = runNode(setup, offline(["install"]), { STUB_KILL: signal }, false);
            const native = runNative(setup, offline(["install"]), { STUB_KILL: signal }, false);

            answered(native, node);
            expect(node.status).toBe(1);
        });

        // At a monorepo root the typed `install` is Node's; the alias `i` is no command the security plugin acts on.
        it.each(["pnpm-root", "npm-root", "yarn-root", "yarn-berry-root"])("%s: hands `vis install` to Node, and answers `vis i`", (fixture: string) => {
            expect.assertions(8);

            const setup = project(fixture);
            const typed = runNode(setup, offline(["install"]), {}, false);

            expect(typed.stderr).toContain("security.policies.installScripts.strict");
            handedOver(runNative(setup, offline(["install"]), {}, false));

            const alias = runNode(setup, offline(["i"]), {}, false);
            const native = runNative(setup, offline(["i"]), {}, false);

            expect(alias.stderr).not.toContain("security.policies");
            answered(native, alias);
            expect(alias.stdout).toMatch(PACKAGE_MANAGER_LINE);
        });

        it("answers `vis i` at a root that has a config, where Node prints nothing of its own", () => {
            expect.assertions(3);

            const setup = project("pnpm-root", { "vis.config.ts": 'export default { update: { target: "minor" } };\n' });
            const node = runNode(setup, offline(["i"]), {}, false);

            expect(node.stderr).toBe("");
            answered(runNative(setup, offline(["i"]), {}, false), node);
        });

        // A config where Node finds no workspace is a notice of Node's, which the binary does not print.
        it("hands a config outside a root to Node", () => {
            expect.assertions(4);

            const setup = project("pnpm-single", { "vis.config.ts": "export default {};\n" });
            const node = runNode(setup, offline(["install"]), {}, false);

            expect(node.stderr).toContain("No workspace found, so vis is ignoring");
            handedOver(runNative(setup, offline(["install"]), {}, false));
        });

        // A terminal on stdin: Node asks to create a config at a root that has none (the alias is where the binary could answer), and
        // never asks where it finds no root.
        describe.skipIf(!hasPython)("with a terminal on stdin", () => {
            const nativeEnvironment = (setup: Setup): Record<string, string> => {
                return { ...withoutUnset(environment(setup, {}, false)), VIS_FALLBACK_ENTRY: join(scratch, "no-such-entry.js"), VIS_NODE: join(setup.bindir, "node"), VIS_VERSION: version };
            };

            it("hands `vis i` at a root with no config to Node, and answers where there is no root", () => {
                expect.assertions(3);

                const root = project("pnpm-root");
                const single = project("pnpm-single");

                expect(runWithTerminalStdin([nativeBinary, ...offline(["i"])], root.cwd, nativeEnvironment(root)).stdout).toContain(marker);

                const answer = runWithTerminalStdin([nativeBinary, ...offline(["install"])], single.cwd, nativeEnvironment(single));
                const node = runWithTerminalStdin([process.execPath, nodeEntry, ...offline(["install"])], single.cwd, withoutUnset(environment(single, {}, false)));

                expect(answer.stdout).not.toContain(marker);
                expect({ ...answer, stderr: normalize(answer.stderr), stdout: normalize(answer.stdout) }).toStrictEqual({ ...node, stderr: normalize(node.stderr), stdout: normalize(node.stdout) });
            });
        });
    });

    it("prints the security line of each manager's enforcement in a monorepo root, and none outside one", () => {
        expect.assertions(6);

        expect(runNative(project("pnpm-root"), offline(["install"])).stderr).toContain("security: pnpm blocks build scripts by default.");
        expect(runNative(project("npm-root"), offline(["install"])).stderr).toContain("security: npm does not block lifecycle scripts.");
        expect(runNative(project("yarn-root"), offline(["install"])).stderr).toContain("security: yarn classic does not support blocking lifecycle scripts.");
        expect(runNative(project("yarn-berry-root"), offline(["install"])).stderr).toContain("security: yarn berry supports enableScripts.");
        expect(runNative(project("pnpm-single"), offline(["install"])).stderr).toBe("");
        expect(runNative(project("pnpm-root"), offline(["i"])).stderr).toBe("");
    });

    it("prints the peer-dependency hint after the package manager's own output, and not with --silent or a failure", () => {
        expect.assertions(4);

        const setup = project("pnpm-single");
        const hint = runNative(setup, offline(["install"]), { STUB_STDERR: PEER_WARNING });

        expect(hint.stdout).toMatch(/^pnpm:install[^\n]*\n(\d\d:\d\d:\d\d|HH:MM:SS) INFO \.+\n\nPeer dependency issues detected\./);
        expect(runNative(setup, offline(["install", "--silent"]), { STUB_STDERR: PEER_WARNING }).stdout).not.toContain("Peer dependency");
        expect(runNative(setup, offline(["install"]), { STUB_EXIT: "3", STUB_STDERR: PEER_WARNING }).stdout).not.toContain("Peer dependency");
        expect(runNative(setup, offline(["install"]), { STUB_EXIT: "3" }).status).toBe(3);
    });

    it.each(["npm-root", "pnpm-root", "pnpm-single"])("%s: leaves the same files behind as Node, in the project and in HOME", (fixture: string) => {
        expect.assertions(2);

        // Each side in a project and a home of its own, so one cannot see what the other wrote.
        const tree = (setup: Setup): string[] => [...readdirSync(dirname(setup.cwd), { recursive: true }).map(String)].filter((path) => !path.startsWith("bin")).toSorted();
        const nodeSide = project(fixture);
        const nativeSide = project(fixture);
        const before = tree(nodeSide);

        runNode(nodeSide, offline(["install"]));
        runNative(nativeSide, offline(["install"]));

        expect(tree(nativeSide)).toStrictEqual(tree(nodeSide));
        expect(tree(nodeSide)).toStrictEqual(before);
    });

    it("hands the call to Node when the package manager is not on PATH, where Node reports the failure", () => {
        expect.assertions(1);

        const setup = project("pnpm-single");

        rmSync(join(setup.bindir, "pnpm"));

        expect(runNative(setup, offline(["install"])).stdout).toContain(marker);
    });

    /**
     * The lockfile check, which runs without `--offline`: before the manager when a lockfile exists, and after it when the
     * install created or changed the lockfile. A stub registry in a separate process (the runs block this one) answers both
     * sides through the `.npmrc` of each project, so nothing reaches the network. The ledger is keyed by the project's path,
     * so each side runs in a project and a home of its own; the paths of the two are masked to `&lt;ROOT>`, the ledger's file
     * name to `&lt;KEY>`, the `createdAt` of a fresh packument cache entry, and the age of a version published minutes before.
     */
    describe("the lockfile check", () => {
        const MINUTE = 60_000;
        const T0 = Date.now();
        const ago = (minutes: number): string => new Date(T0 - minutes * MINUTE).toISOString();
        const PROVENANCE = { attestations: { provenance: { predicateType: "https://slsa.dev/provenance/v1" } } };

        interface Release {
            provenance?: boolean;
            time?: string;
        }

        const packument = (name: string, releases: Record<string, Release>): Record<string, unknown> => {
            return {
                "dist-tags": { latest: Object.keys(releases).at(-1) },
                name,
                time: Object.fromEntries(Object.entries(releases).flatMap(([release, { time }]) => (time === undefined ? [] : [[release, time]]))),
                versions: Object.fromEntries(
                    Object.entries(releases).map(([release, { provenance }]) => [release, { dist: { integrity: `sha512-${release}`, tarball: `https://registry.example.test/${name}-${release}.tgz`, ...(provenance ? PROVENANCE : {}) }, name, version: release }]),
                ),
            };
        };

        /** Every package the cases use, by registry path. A package that is not here is a 404. */
        /** A body with a lone surrogate escape in a field the policies do not read: `JSON.parse` takes it, this crate's parser does not. */
        const withLoneSurrogate = (name: string): string => JSON.stringify({ ...packument(name, { "1.0.0": { provenance: true, time: ago(9000) } }), description: "LONE" }).replace('"LONE"', String.raw`"x\ud800y"`);

        const ANSWERS: Record<string, { body: string; headers?: Record<string, string>; status?: number }> = {
            "/@scope%2fclean": { body: JSON.stringify(packument("@scope/clean", { "1.0.0": { provenance: true, time: ago(5000) } })) },
            "/also-broken": { body: "{}", status: 503 },
            "/bom-old": { body: `\uFEFF${JSON.stringify(packument("bom-old", { "1.0.0": { provenance: true, time: ago(9000) } }))}` },
            "/broken": { body: "{}", status: 500 },
            "/clean": { body: JSON.stringify(packument("clean", { "1.0.0": { provenance: true, time: ago(9000) }, "1.1.0": { provenance: true, time: ago(3000) } })) },
            "/downgraded": { body: JSON.stringify(packument("downgraded", { "1.0.0": { provenance: true, time: ago(9000) }, "2.0.0": { time: ago(2000) } })) },
            "/fresh": { body: JSON.stringify(packument("fresh", { "1.0.0": { time: ago(5) } })) },
            "/not-json": { body: "<html></html>" },
            "/offset-time": { body: JSON.stringify(packument("offset-time", { "1.0.0": { provenance: true, time: "2020-01-01T00:00:00.000+01:00" } })) },
            "/other": { body: JSON.stringify(packument("other", { "2.0.0": { time: ago(9000) } })) },
            "/redirect-young": { body: "", headers: { location: "/young-target" }, status: 302 },
            "/surrogate-old": { body: withLoneSurrogate("surrogate-old") },
            "/time-without-milliseconds": { body: JSON.stringify(packument("time-without-milliseconds", { "1.0.0": { provenance: true, time: "2020-01-01T00:00:00Z" } })) },
            "/timeless": { body: JSON.stringify(packument("timeless", { "1.0.0": {} })) },
            "/young-target": { body: JSON.stringify(packument("redirect-young", { "1.0.0": { time: ago(5) } })) },
        };

        const STUB = String.raw`
const http = require("node:http");
const answers = JSON.parse(require("node:fs").readFileSync(process.env.ANSWERS_FILE, "utf8"));
let log = [];
const server = http.createServer((req, res) => {
    const path = req.url.split("?")[0];
    if (path === "/__log") { res.setHeader("connection", "close"); res.end(JSON.stringify(log)); log = []; return; }
    log.push({ path, ua: req.headers["user-agent"] ?? null });
    const found = answers[path];
    if (found === undefined) { res.statusCode = 404; res.end("{}"); return; }
    res.statusCode = found.status ?? 200;
    for (const [name, value] of Object.entries(found.headers ?? {})) res.setHeader(name, value);
    res.setHeader("content-type", "application/json");
    res.end(found.body);
});
server.listen(0, "127.0.0.1", () => process.stdout.write(String(server.address().port) + "\n"));
`;

        let stub: ChildProcess;
        let base: string;

        beforeAll(async () => {
            const answersFile = join(scratch, "answers.json");

            writeFileSync(answersFile, JSON.stringify(ANSWERS));
            // `FORCE_COLOR` keeps the port plain digits whatever the colour settings of the runner are.
            stub = spawn(process.execPath, ["-e", STUB], { env: { ANSWERS_FILE: answersFile, FORCE_COLOR: "0", PATH: process.env["PATH"] ?? "" }, stdio: ["ignore", "pipe", "inherit"] });
            base = await new Promise<string>((_resolve) => {
                stub.stdout?.once("data", (chunk: Buffer) => {
                    _resolve(`http://127.0.0.1:${chunk.toString().trim()}`);
                });
            });
        });

        afterAll(() => {
            stub.kill();
        });

        /** The paths the registry was asked for since the last call, by the binary (its user agent starts with `vis/`) and by Node. */
        const requests = async (): Promise<{ native: string[]; node: string[] }> => {
            const response = await fetch(`${base}/__log`);
            const log = (await response.json()) as { path: string; ua: string | null }[];
            const of = (native: boolean): string[] => log.filter((entry) => (entry.ua?.startsWith("vis/") ?? false) === native).map((entry) => entry.path).toSorted();

            return { native: of(true), node: of(false) };
        };

        /** A pnpm lockfile (version 9) that lists these `name@version` entries. */
        const lockfile = (entries: string[]): string => {
            const key = (entry: string): string => (entry.startsWith("@") ? `'${entry}'` : entry);
            const packages = entries.map((entry) => `  ${key(entry)}:\n    resolution: {integrity: sha512-${Buffer.from(entry).toString("base64")}}\n`).join("\n");
            const snapshots = entries.map((entry) => `  ${key(entry)}: {}\n`).join("\n");

            return `lockfileVersion: '9.0'\n\nsettings:\n  autoInstallPeers: true\n  excludeLinksFromLockfile: false\n\nimporters:\n\n  .: {}\n\npackages:\n\n${packages}\nsnapshots:\n\n${snapshots}`;
        };

        /** The files of a project whose lockfile lists `entries` and whose `.npmrc` names the stub registry. */
        const checked = (entries: string[], more: Record<string, string> = {}): Record<string, string> => {
            return { ".npmrc": `registry=${base}/\n`, "pnpm-lock.yaml": lockfile(entries), ...more };
        };

        /** Every file under `directory`, with the paths of the run masked as in the outputs. */
        const tree = (directory: string, root: string): Record<string, string> => {
            const files: Record<string, string> = {};

            if (!existsSync(directory)) {
                return files;
            }

            for (const entry of readdirSync(directory, { recursive: true, withFileTypes: true })) {
                if (entry.isFile()) {
                    const path = join(entry.parentPath, entry.name);
                    const name = relative(directory, path).replace(/^(\.vis\/cache\/lockfile-verified\/)[0-9a-f]{24}\.json$/, "$1<KEY>.json");

                    const text = readFileSync(path, "utf8").replace(/"createdAt":(\d+)/, (whole, stamp: string) => (Math.abs(Date.now() - Number(stamp)) < 120_000 ? '"createdAt":"NOW"' : whole));

                    files[name] = root === "" ? text : text.replaceAll(root, "<ROOT>");
                }
            }

            return files;
        };

        /** A report with pail's line breaks taken out, for the assertions that read a sentence of it. */
        const flat = (text: string): string => text.replaceAll(/\s+/g, " ");

        const mask = (run: Run, root: string): Run => {
            const text = (value: string): string => value.replaceAll(root, "<ROOT>").replaceAll(/published \d+ min ago/g, "published <AGE> min ago");

            return { ...run, stderr: text(run.stderr), stdout: text(run.stdout) };
        };

        interface Sides {
            native: Run;
            nativeSide: Setup;
            node: Run;
            nodeSide: Setup;
        }

        interface Options {
            corepack?: boolean;
            env?: Record<string, string>;
            fixture?: string;
            /** Files the homes start with, by path below the home. */
            home?: Record<string, string>;
        }

        const sides = (files: Record<string, string>, args: string[], { corepack = false, env = {}, fixture = "pnpm-single", home = {} }: Options = {}): Sides => {
            const nodeSide = project(fixture, files);
            const nativeSide = project(fixture, files);

            for (const setup of [nodeSide, nativeSide]) {
                if (corepack) {
                    addCorepack(setup);
                }

                for (const [name, text] of Object.entries(home)) {
                    mkdirSync(dirname(join(setup.home, name)), { recursive: true });
                    writeFileSync(join(setup.home, name), text);
                }
            }

            return { native: runNative(nativeSide, args, env), nativeSide, node: runNode(nodeSide, args, env), nodeSide };
        };

        /** Both sides on projects of their own: the binary must answer, with what Node prints and leaves, in the project and in HOME. */
        const answered = (files: Record<string, string>, args: string[], options: Options = {}): Sides => {
            const result = sides(files, args, options);
            const { native, nativeSide, node, nodeSide } = result;
            const rootOf = (setup: Setup): string => dirname(setup.home);

            expect(native.stdout, native.stderr).not.toContain(marker);
            expect(mask(native, rootOf(nativeSide))).toStrictEqual(mask(node, rootOf(nodeSide)));
            expect(tree(nativeSide.home, rootOf(nativeSide))).toStrictEqual(tree(nodeSide.home, rootOf(nodeSide)));
            expect(tree(nativeSide.cwd, rootOf(nativeSide))).toStrictEqual(tree(nodeSide.cwd, rootOf(nodeSide)));

            return result;
        };

        /** The binary hands the run to Node before it prints, runs or writes anything. */
        const declined = (files: Record<string, string>, args: string[], { env = {}, fixture = "pnpm-single", home = {} }: Options = {}): void => {
            const setup = project(fixture, files);

            for (const [name, text] of Object.entries(home)) {
                mkdirSync(dirname(join(setup.home, name)), { recursive: true });
                writeFileSync(join(setup.home, name), text);
            }

            const before = { home: tree(setup.home, ""), project: tree(setup.cwd, "") };
            const native = runNative(setup, args, env);

            expect(native.stdout).toBe(`${marker}\n`);
            expect(native.stderr).toBe("");
            expect({ home: tree(setup.home, ""), project: tree(setup.cwd, "") }).toStrictEqual(before);
        };

        const CLEAN = ["clean@1.1.0", "other@2.0.0", "@scope/clean@1.0.0", "unknown@1.0.0"];
        const LEDGER = ".vis/cache/lockfile-verified";

        it("prints the pass line, asks for every package once, and records what passed", async () => {
            expect.hasAssertions();

            await requests();

            const { native, nativeSide } = answered(checked(CLEAN), ["install"]);
            const asked = await requests();

            expect(native.stdout).toContain("Lockfile passes supply-chain policies (4 new entries checked).");
            expect(native.stdout).toMatch(/^pnpm:install --frozen-lockfile --ignore-scripts$/m);
            expect(native.status).toBe(0);
            expect(asked.native).toStrictEqual(["/@scope%2fclean", "/clean", "/other", "/unknown"]);
            // The package the registry does not know is asked about again next time: it is not on record.
            expect(Object.values(tree(nativeSide.home, ""))).toContain('{"entries":["@scope/clean@1.0.0","clean@1.1.0","other@2.0.0"]}');
        });

        /** The flags that let the manager write the lockfile, whose check after the install is Node's. */
        const writesLockfile = (args: string[]): boolean => (args.includes("--no-frozen-lockfile") && !args.includes("--ci")) || args.includes("--lockfile-only");

        it.each(
            [["install", "--frozen-lockfile"], ["install", "--silent"], ...SHAPES.filter((args) => !args.includes("--offline") && !writesLockfile(args))].map((args) => [args]),
        )("answers `vis %j` with the check", (args: string[]) => {
            expect.hasAssertions();

            answered(checked(CLEAN), args);
            answered(checked(CLEAN), args, { fixture: "pnpm-root" });
        });

        it.each(["50", "80", "100"])("refuses a young locked version and a provenance downgrade before the manager starts, at %s columns", (columns: string) => {
            expect.hasAssertions();

            const { native } = answered(checked(["clean@1.1.0", "fresh@1.0.0", "downgraded@2.0.0"]), ["install"], { env: { COLUMNS: columns } });

            expect(native.status).toBe(1);
            expect(native.stdout).toBe("");
            expect(flat(native.stderr)).toContain("\u2717 Lockfile failed supply-chain policy check (2 of 3 entries checked). Nothing was installed.");
            expect(flat(native.stderr)).toContain("[firstSeen] fresh@1.0.0 was published");
            expect(flat(native.stderr)).toContain("[publisherChange] downgraded@2.0.0 dropped the provenance attestation");
        });

        it("refuses before the security notice of a root is followed by anything, and before --ci removes node_modules", () => {
            expect.hasAssertions();

            const files = checked(["fresh@1.0.0"], { "node_modules/kept/package.json": "{}" });
            const { native, nativeSide } = answered(files, ["install", "--ci"], { fixture: "pnpm-root" });

            expect(native.status).toBe(1);
            expect(native.stderr).toMatch(/^security: pnpm blocks build scripts by default/);
            expect(existsSync(join(nativeSide.cwd, "node_modules", "kept", "package.json"))).toBe(true);
        });

        it("checks, removes node_modules and runs a frozen install for --ci", () => {
            expect.hasAssertions();

            const files = checked(CLEAN, { "node_modules/old/package.json": "{}" });

            for (const args of [["install", "--ci"], ["install", "--ci", "--silent"], ["install", "--ci", "--no-frozen-lockfile"]]) {
                const { native, nativeSide } = answered(files, args);

                expect(native.stdout).toContain("Clean install: removing node_modules...");
                expect(existsSync(join(nativeSide.cwd, "node_modules"))).toBe(false);
            }

            answered({ ...checked(CLEAN), node_modules: "a file\n" }, ["install", "--ci"]);
        });

        it.each([
            [{ MARSHALL_DISABLE_MIN_RELEASE_AGE: "1" }, 1],
            [{ MARSHALL_DISABLE_MIN_RELEASE_AGE: "0" }, 1],
            [{ MARSHALL_DISABLE_MIN_RELEASE_AGE: "false" }, 1],
            [{ MARSHALL_DISABLE_PROVENANCE: "yes" }, 1],
            [{ MARSHALL_DISABLE_MIN_RELEASE_AGE: "1", MARSHALL_DISABLE_PROVENANCE: "1" }, 0],
        ])("turns a policy off for the run with %j", (env: Record<string, string>, status: number) => {
            expect.hasAssertions();

            const { native } = answered(checked(["fresh@1.0.0", "downgraded@2.0.0"]), ["install"], { env });

            expect(native.status).toBe(status);
        });

        it("asks nothing with both policies off or with --offline", async () => {
            expect.hasAssertions();

            await requests();

            answered(checked(CLEAN), ["install"], { env: { MARSHALL_DISABLE_MIN_RELEASE_AGE: "1", MARSHALL_DISABLE_PROVENANCE: "1" } });
            answered(checked(CLEAN), ["install", "--offline"]);

            await expect(requests()).resolves.toStrictEqual({ native: [], node: [] });
        });

        it("asks only about the entries the ledger does not hold, and takes a ledger Node wrote in its own words", async () => {
            expect.hasAssertions();

            // The key of a workspace is its path, so the ledger is written by a first run in the same project and home.
            const setup = project("pnpm-single", checked(CLEAN));

            await requests();
            runNode(setup, ["install"]);

            const warmed = await requests();

            expect(warmed.node).toHaveLength(5);

            writeFileSync(join(setup.cwd, "pnpm-lock.yaml"), lockfile([...CLEAN, "fresh@1.0.0"]));

            const native = runNative(setup, ["install"]);

            expect(native.status).toBe(1);
            expect(native.stderr).toContain("(1 of 2 entries checked)");
            await expect(requests()).resolves.toStrictEqual({ native: ["/fresh", "/unknown"], node: [] });
        });

        it.each([
            ["node", "native", {}],
            ["native", "node", {}],
            ["node", "node", {}],
            ["native", "native", {}],
            ["node", "native", { MARSHALL_DISABLE_PROVENANCE: "1" }],
            ["native", "node", { MARSHALL_DISABLE_MIN_RELEASE_AGE: "1" }],
        ])("warms the ledger for the other side: %s first, then %s asks nothing, with %j", async (first: string, second: string, env: Record<string, string>) => {
            expect.hasAssertions();

            for (const fixture of ["pnpm-single", "pnpm-root"]) {
                const setup = project(fixture, checked(["clean@1.1.0", "other@2.0.0"]));
                const run = (side: string): Run => (side === "node" ? runNode(setup, ["install"], env) : runNative(setup, ["install"], env));

                await requests();

                const warm = run(first);

                expect(warm.stdout).toContain("Lockfile passes supply-chain policies (2 new entries checked).");

                // Without the packument cache, only the ledger can answer.
                rmSync(join(setup.home, ".vis", "cache", "packuments"), { force: true, recursive: true });
                await requests();

                const repeat = run(second);

                expect(repeat.stdout).not.toContain(marker);
                expect(repeat.stdout).not.toContain("Lockfile passes");
                expect(repeat.status).toBe(0);
                await expect(requests()).resolves.toStrictEqual({ native: [], node: [] });
                expect(readdirSync(join(setup.home, LEDGER))).toHaveLength(1);
            }
        });

        it("keeps a ledger written under other settings apart: an opt-out is another key", () => {
            expect.hasAssertions();

            const setup = project("pnpm-single", checked(["clean@1.1.0"]));

            runNode(setup, ["install"]);

            // The packument cache answers, but the entry is asked about again under the other key.
            expect(runNative(setup, ["install"], { MARSHALL_DISABLE_PROVENANCE: "1" }).stdout).toContain("Lockfile passes supply-chain policies (1 new entry checked).");
            expect(readdirSync(join(setup.home, LEDGER))).toHaveLength(2);
        });

        it("takes the forms of a ledger Node reads, and treats one it reads as empty the same way", () => {
            expect.hasAssertions();

            for (const text of ["﻿{\"entries\":[\"clean@1.1.0\"]}", "null", "[]", "{\"entries\":\"clean@1.1.0\"}", "{\"entries\":[1,\"x@1.0.0\"]}"]) {
                const setup = project("pnpm-single", checked(["clean@1.1.0"]));

                // The key of the project: what the first run writes.
                runNode(setup, ["install", "--silent"]);

                const [file] = readdirSync(join(setup.home, LEDGER));

                writeFileSync(join(setup.home, LEDGER, file as string), text);

                const node = runNode(setup, ["install"]);

                writeFileSync(join(setup.home, LEDGER, file as string), text);

                const native = runNative(setup, ["install"]);

                expect(native).toStrictEqual(node);
            }
        });

        it("hands a ledger it does not parse as JSON.parse does to Node", () => {
            expect.hasAssertions();

            const setup = project("pnpm-single", checked(["clean@1.1.0"]));

            runNode(setup, ["install", "--silent"]);

            const [file] = readdirSync(join(setup.home, LEDGER));

            writeFileSync(join(setup.home, LEDGER, file as string), "{not json");

            const native = runNative(setup, ["install"]);

            expect(native.stdout).toBe(`${marker}\n`);
        });

        it("fails open when the registry answers one package with an error status while one policy runs: a warning, nothing recorded, the install goes on", () => {
            expect.hasAssertions();

            for (const env of [{ MARSHALL_DISABLE_MIN_RELEASE_AGE: "1" }, { MARSHALL_DISABLE_PROVENANCE: "1" }]) {
                const { native, nativeSide } = answered(checked(["clean@1.1.0", "broken@1.0.0"]), ["install"], { env });

                expect(flat(native.stderr)).toContain("Registry returned 500 for broken The check was skipped;");
                expect(native.stdout).toMatch(/^pnpm:install/m);
                expect(native.status).toBe(0);
                expect(existsSync(join(nativeSide.home, LEDGER))).toBe(false);
            }
        });

        it("hands a refusal while both policies run to Node, which asks again for the second policy", () => {
            expect.hasAssertions();

            declined(checked(["clean@1.1.0", "broken@1.0.0"]), ["install"]);
        });

        it("hands the check to Node when the registry cannot be reached, refuses several packages, or answers with what it does not read", async () => {
            expect.hasAssertions();

            const port = await new Promise<number>((_resolve) => {
                const server = createServer();

                server.listen(0, "127.0.0.1", () => {
                    const { port: free } = server.address() as { port: number };

                    server.close(() => {
                        _resolve(free);
                    });
                });
            });

            declined({ ...checked(["clean@1.1.0"]), ".npmrc": `registry=http://127.0.0.1:${String(port)}/\n` }, ["install"]);
            declined(checked(["broken@1.0.0", "also-broken@1.0.0"]), ["install"]);
            declined(checked(["not-json@1.0.0"]), ["install"]);
        });

        it("hands to Node what the check before the manager does not reproduce", () => {
            expect.hasAssertions();

            declined(checked(CLEAN, { ".npmrc": `registry=${base}/\n//${base.replace("http://", "")}/:_authToken=secret\n` }), ["install"]);
            declined(checked(CLEAN, { ".npmrc": "registry=${REGISTRY}\n" }), ["install"], { env: { REGISTRY: `${base}/` } });
            declined(checked(CLEAN), ["install"], { env: { HTTPS_PROXY: "http://proxy.example.test:3128" } });
            declined(checked(CLEAN), ["install"], { env: { NODE_EXTRA_CA_CERTS: "/nonexistent.pem" } });
            declined(checked(CLEAN, { "pnpm-workspace.yaml": "minimumReleaseAgeExclude:\n  - fresh\n" }), ["install"]);
            declined(checked(["loose@1.0"]), ["install"]);

            // Any `security` key in the config of a root, the policy settings among them, is Node's to read.
            for (const policies of [{ firstSeen: { minutes: 0 } }, { firstSeen: { exclude: ["fresh"] } }, { publisherChange: { mode: "off" } }]) {
                declined(checked(["fresh@1.0.0"], { "vis.config.ts": `export default { security: { policies: ${JSON.stringify(policies)} } };\n` }), ["install"], { fixture: "pnpm-root" });
            }

            declined(checked(CLEAN), ["install"], { env: { MARSHALL_DISABLE_ALL: "1" } });
        });

        it("checks with the defaults outside a root, where Node loads no config, whatever the config turns off", () => {
            expect.hasAssertions();

            const config = { "vis.config.ts": "export default { security: { policies: { firstSeen: { minutes: 0 }, publisherChange: { mode: \"off\" } } } };\n" };

            expect(answered(checked(["fresh@1.0.0"], config), ["install"]).native.status).toBe(1);
        });

        it("reads a lockfile key with a peer suffix as the lockfile reader of Node does", () => {
            expect.hasAssertions();

            answered(checked(["clean@1.1.0(react@18.0.0)", "other@2.0.0"]), ["install"]);
        });

        it.each([["npm-single"], ["yarn-single"], ["yarn-berry-root"], ["bun-single"]])("hands the check of a %s lockfile, which the binary does not read, to Node, and answers when both policies are off", (fixture: string) => {
            expect.hasAssertions();

            declined({}, ["install"], { fixture });
            answered({}, ["install"], { env: { MARSHALL_DISABLE_MIN_RELEASE_AGE: "1", MARSHALL_DISABLE_PROVENANCE: "1" }, fixture });
        });

        it("hands bun's binary lockfile to Node, which warns that it cannot read it", () => {
            expect.hasAssertions();

            const setup = project("bun-single");

            rmSync(join(setup.cwd, "bun.lock"));
            writeFileSync(join(setup.cwd, "bun.lockb"), "binary\n");

            expect(runNative(setup, ["install"]).stdout).toBe(`${marker}\n`);
            expect(runNode(setup, ["install"]).stderr).toContain("The lockfile is bun.lockb, a binary format vis cannot read");
        });

        it.each(
            [...SHAPES.filter((args) => !args.includes("--offline") && writesLockfile(args)), ["install", "--lockfile-only"], ["install", "--no-frozen-lockfile", "--frozen-lockfile"]].map((args) => [args]),
        )("hands `vis %j`, which lets the manager write the lockfile, to Node before anything runs", (args: string[]) => {
            expect.hasAssertions();

            const setup = project("pnpm-single", checked(CLEAN));
            const native = runNative(setup, args);

            // A pair of flags Node rejects is handed over by the flag parser, the others by the lockfile check.
            expect(native.stdout).toBe(`${marker}\n`);
            expect(native.stderr).toBe("");
        });

        /**
         * Registry answers `fetch` reads and this crate does not read the same way: a redirect (to a version published minutes
         * ago), a byte-order mark, a lone surrogate escape, and publish times in forms `Date.parse` takes besides the one
         * registries write.
         */
        const UNREAD = ["redirect-young@1.0.0", "bom-old@1.0.0", "surrogate-old@1.0.0", "time-without-milliseconds@1.0.0", "offset-time@1.0.0"];

        it.each(UNREAD.map((entry) => [entry]))("hands an install whose lockfile holds %s to Node: before the manager, and with any flag that writes the lockfile", (entry: string) => {
            expect.hasAssertions();

            for (const args of [["install"], ["install", "--frozen-lockfile"], ["install", "--ci"], ["install", "--no-frozen-lockfile"], ["install", "--lockfile-only"]]) {
                declined(checked(["clean@1.1.0", entry]), args);
            }
        });

        it("checks a lockfile the manager created or changed in a frozen install after it ran, and refuses it there with the packages installed", () => {
            expect.hasAssertions();

            const changed = join(scratch, "changed-lock.yaml");

            writeFileSync(changed, lockfile(["clean@1.1.0", "fresh@1.0.0"]));

            // pnpm does not write the lockfile of a frozen install; a stub that does stands for one that would. A young entry:
            // the run fails after the manager, and no peer hint follows.
            const rejected = answered(checked(["clean@1.1.0"]), ["install"], { env: { STUB_LOCKFILE: changed, STUB_STDERR: PEER_WARNING } });

            expect(rejected.native.status).toBe(1);
            expect(flat(rejected.native.stderr)).toContain("(1 of 1 entries checked). The packages are already in node_modules.");
            expect(rejected.native.stdout).not.toContain("Peer dependency");

            // A lockfile created by the install: no check before, one after.
            const created = answered({ ".npmrc": `registry=${base}/\n` }, ["install"], { env: { STUB_LOCKFILE: changed, STUB_STDERR: PEER_WARNING }, fixture: "pnpm-bare" });

            expect(created.native.stderr).toContain("(1 of 2 entries checked)");

            // A changed lockfile that passes: the pass line follows the manager's output.
            writeFileSync(changed, lockfile(["clean@1.1.0", "other@2.0.0"]));

            const passed = answered(checked(["clean@1.1.0"]), ["install", "--frozen-lockfile"], { env: { STUB_LOCKFILE: changed, STUB_STDERR: PEER_WARNING } });

            expect(passed.native.stdout).toMatch(/pnpm:install --frozen-lockfile --ignore-scripts\n[^\n]*SUCCESS[^\n]*\n\nLockfile passes supply-chain policies \(1 new entry checked\)\.\n[^\n]*INFO/);
            expect(passed.native.status).toBe(0);

            // One package refused while one policy runs: the warning Node prints, and the manager's exit code.
            writeFileSync(changed, lockfile(["clean@1.1.0", "broken@1.0.0"]));
            answered(checked(["clean@1.1.0"]), ["install"], { env: { MARSHALL_DISABLE_PROVENANCE: "1", STUB_LOCKFILE: changed } });

            // A manager that fails runs no check after it.
            writeFileSync(changed, lockfile(["fresh@1.0.0"]));

            expect(answered(checked(["clean@1.1.0"]), ["install"], { env: { STUB_EXIT: "2", STUB_LOCKFILE: changed } }).native.status).toBe(2);
        });

        it.each([...UNREAD, "broken@1.0.0 also-broken@1.0.0", "broken@1.0.0"].map((entries) => [entries]))(
            "rejects a lockfile changed in a frozen install to hold %s, which it cannot check as Node does, where Node may pass it",
            (entries: string) => {
                expect.hasAssertions();

                const changed = join(scratch, `changed-${entries.replaceAll(/\W/g, "-")}.yaml`);

                writeFileSync(changed, lockfile(["clean@1.1.0", ...entries.split(" ")]));

                const { native, node } = sides(checked(["clean@1.1.0"]), ["install"], { env: { STUB_LOCKFILE: changed } });

                // Never a skip: the binary refuses what it cannot read, with the packages installed.
                expect(native.stdout).not.toContain(marker);
                expect(native.status).toBe(1);
                expect(flat(native.stderr)).toContain("Lockfile could not be checked against supply-chain policies after the install:");
                expect(flat(native.stderr)).toContain("The packages are already in node_modules.");
                // Node follows the redirect to a version published minutes ago and refuses it too.
                expect(node.status).toBe(entries.startsWith("redirect-young") ? 1 : 0);
            },
        );

        it.each([["pnpm@9.0.0"], ["pnpm@10.0.0-rc.1"]])("checks before Corepack starts a pinned %s", (pin: string) => {
            expect.hasAssertions();

            const files = { ...checked(CLEAN), ...withPin("pnpm-single", pin) };

            expect(answered(files, ["install"], { corepack: true }).native.stdout).toMatch(COREPACK_LINE);
            expect(answered({ ...files, "pnpm-lock.yaml": lockfile(["fresh@1.0.0"]) }, ["install"], { corepack: true }).native.stdout).not.toMatch(COREPACK_LINE);

            answered(files, ["install", "--ci"], { corepack: true });
        });
    });
});
