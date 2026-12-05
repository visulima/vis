import { spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { chmodSync, closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { resolveNativeBinary } from "../../bin/resolve-binary.mjs";
import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import { corepackStubSource } from "./corepack-stub";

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
// an exit code. The knobs come from the environment the case passes to both sides.
const stubSource = (name: string): string =>
    [
        "#!/bin/sh",
        `echo "${name}:$*"`,
        'if [ -n "$STUB_STDERR" ]; then echo "$STUB_STDERR" >&2; fi',
        'if [ -n "$STUB_STDOUT" ]; then echo "$STUB_STDOUT"; fi',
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
];

/**
 * `--offline` is what lets the native side answer: without it Node checks the lockfile against the release-age and trust
 * policies around the manager, which asks the registry and may refuse the install, so the native side hands the run to
 * Node (see "hands an install that checks the lockfile to Node" below). Every case that is about something else adds it.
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
        [["install"], ["install", "--no-frozen-lockfile"], ["install", "--prod", "--silent"]].map((args): ParityCase => {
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
        ["install", "--ci"],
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
        // A colour flag is read from the arguments by Node's detection.
        ["install", "--no-color"],
        ["install", "--color"],
    ].map((args) => { return { args, fixture: "pnpm-single", label: `vis ${args.join(" ")}` }; }),
    // Contexts: outside CI, colour, Node's output settings, the environment that picks the installer.
    { args: ["install"], ci: false, fixture: "pnpm-single", label: "outside CI" },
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

    it.each([["install"], ["install", "--frozen-lockfile"]])("hands a pinned `vis %s` that checks the lockfile to Node before Corepack starts", (...args: string[]) => {
        expect.assertions(3);

        const setup = project("pnpm-single", withPin("pnpm-single", "pnpm@9.0.0"));

        addCorepack(setup);

        const native = runNative(setup, args);

        expect(native.stdout).toBe(`${marker}\n`);
        expect(native.stderr).toBe("");
        expect(native.stdout).not.toMatch(COREPACK_LINE);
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

    it.each(SHAPES.filter((args) => !args.includes("--offline")).map((args) => [`vis ${args.join(" ")}`, args] as const))("hands an install that checks the lockfile to Node: %s", (_label: string, args: string[]) => {
        expect.assertions(3);

        const setup = project("pnpm-root");
        const native = runNative(setup, args);

        // Before anything is printed or run: no manager line, no notice, only the stub Node's marker.
        expect(native.stdout).toBe(`${marker}\n`);
        expect(native.stderr).toBe("");
        expect(native.stdout).not.toMatch(PACKAGE_MANAGER_LINE);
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
});
