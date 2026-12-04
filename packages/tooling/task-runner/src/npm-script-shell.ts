/**
 * Reads the `script-shell` setting the way `npm config get script-shell` resolves it, from the
 * files and variables npm itself reads, without starting npm (a Node boot of about 0.2 s).
 *
 * npm merges these layers, lowest priority first: the built-in `npmrc` next to npm, the global
 * `npmrc`, the user `npmrc`, the project `.npmrc`, then `npm_config_*` environment variables. The
 * first layer holding the key wins, and a `null` value counts as set.
 *
 * The result is exact or absent: any file, key or value this reader is not sure to interpret the
 * way npm does (a section header, a `${VAR}` expansion, a backslash, a non-UTF-8 file, a workspace
 * root above the project, an unknown npm version, a launcher script instead of the npm package)
 * yields `undefined`, and the caller asks npm itself. Windows always yields `undefined`.
 */

import { accessSync, constants, readFileSync, realpathSync, statSync } from "node:fs";
import { homedir } from "node:os";
import { basename, delimiter, dirname, join, resolve } from "node:path";

/** A configured value (possibly empty or the word `null`), `null` for "not set", `undefined` for "not sure". */
export type ScriptShellLookup = string | null | undefined;

export interface NpmConfigContext {
    cwd: string;
    env: Record<string, string | undefined>;
    /** The node binary npm runs under (its real path): the default global prefix derives from it. */
    execPath: string;
    /** The npm package directory (the one holding `bin/npm-cli.js` and the built-in `npmrc`). */
    npmPath: string;
}

export interface NpmConfigResolution {
    /** The files npm reads, by layer; a project entry of `undefined` means npm skips it. */
    sources: { builtin: string; global: string; project: string | undefined; user: string };
    value: string | null;
}

/** npm majors whose config loader this reader mirrors. A newer major asks npm itself. */
const SUPPORTED_NPM_MAJORS = new Set([9, 10, 11]);

/** Keys that decide which files are read, plus the one this reader is after. */
const SCRIPT_SHELL = "script-shell";
const LOCATION_KEYS = new Set(["global", "globalconfig", "location", "prefix", "userconfig"]);

type Layer = Map<string, string | null>;

class NotSure extends Error {}

const notSure = (): never => {
    throw new NotSure("not sure");
};

const isFile = (path: string): boolean => statSync(path, { throwIfNoEntry: false })?.isFile() ?? false;

const isDirectory = (path: string): boolean => statSync(path, { throwIfNoEntry: false })?.isDirectory() ?? false;

const isQuoted = (value: string): boolean => (value.startsWith("\"") && value.endsWith("\"")) || (value.startsWith("'") && value.endsWith("'"));

/**
 * The value half of the `ini` package's `unsafe()`: quotes are stripped and JSON-decoded, an
 * unquoted value stops at the first `;` or `#`. A backslash escape is the one thing not mirrored.
 */
const decodeIni = (raw: string): string => {
    const value = raw.trim();

    if (isQuoted(value)) {
        const inner = value.startsWith("'") ? value.slice(1, -1) : value;
        let decoded: unknown = inner;

        try {
            decoded = JSON.parse(inner);
        } catch {
            // Not JSON: the text between the quotes is the value, as in `ini`.
        }

        return typeof decoded === "string" ? decoded : notSure();
    }

    if (value.includes("\\")) {
        return notSure();
    }

    const comment = value.search(/[#;]/);

    return (comment === -1 ? value : value.slice(0, comment)).trim();
};

const SECTION_LINE = /^\[[^\]]*\]\s*$/;
const ENTRY_LINE = /^([^=]+)(=(.*))?$/;

/** Parses the lines of an npmrc the way `ini.parse` does, keeping only the keys this reader needs. */
const parseRc = (text: string): Layer => {
    const layer: Layer = new Map();

    for (const line of text.split(/[\n\r]+/)) {
        if (!line || /^\s*[#;]/.test(line)) {
            continue;
        }

        // A section header turns the keys below it into a nested object, and `[a.b]` merges objects.
        if (SECTION_LINE.test(line)) {
            notSure();
        }

        const match = ENTRY_LINE.exec(line);

        if (!match) {
            continue;
        }

        const keyRaw = decodeIni(match[1] as string);

        // npm expands `${VAR}` in keys, so a key could turn into any other key.
        if (keyRaw.includes("${")) {
            notSure();
        }

        const isArray = keyRaw.length > 2 && keyRaw.endsWith("[]");
        const key = isArray ? keyRaw.slice(0, -2) : keyRaw;
        const normalised = key.toLowerCase().replaceAll("_", "-");

        if (normalised !== SCRIPT_SHELL && !LOCATION_KEYS.has(normalised)) {
            continue;
        }

        // `script_shell` or `Prefix` are kept as keys of their own by npm; asking npm is simpler than guessing.
        if (isArray || key !== normalised || match[2] === undefined) {
            notSure();
        }

        // npm trims the decoded value again (a quoted value keeps its inner whitespace through `ini`).
        const value = decodeIni(match[3] as string).trim();

        if (value === "true" || value === "false" || value.includes("${")) {
            notSure();
        }

        if (value === "null") {
            // `null` is a set value that shadows lower layers, which only makes sense for script-shell.
            if (normalised !== SCRIPT_SHELL) {
                notSure();
            }

            layer.set(key, null);
        } else {
            layer.set(key, value);
        }
    }

    return layer;
};

const readRc = (path: string): Layer => {
    let bytes: Buffer;

    try {
        bytes = readFileSync(path);
    } catch (error) {
        // npm treats an unreadable file as an empty layer; only a missing one is certain to be that.
        const { code } = (error as NodeJS.ErrnoException);

        return code === "ENOENT" || code === "ENOTDIR" ? new Map() : notSure();
    }

    let text: string;

    try {
        text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(bytes);
    } catch {
        return notSure();
    }

    // npm reads the file as plain UTF-8 text: a byte order mark would stay on the first key.
    return text.codePointAt(0) === 0xfe_ff ? notSure() : parseRc(text);
};

/** The `npm_config_*` variables as npm's environment layer sees them: any case, `_` read as `-`. */
const readEnvLayer = (env: NpmConfigContext["env"]): Layer => {
    const layer: Layer = new Map();

    for (const [name, raw] of Object.entries(env)) {
        if (raw === undefined || raw === "" || !/^npm_config_/i.test(name)) {
            continue;
        }

        const key = name.startsWith("//", 11) ? name.slice(11) : name.slice(11).replaceAll(/(?!^)_/g, "-").toLowerCase();

        if (key !== SCRIPT_SHELL && !LOCATION_KEYS.has(key)) {
            continue;
        }

        // Two spellings of one key: which one npm sees depends on the order of the environment block.
        if (layer.has(key) || raw.includes("${")) {
            notSure();
        }

        layer.set(key, raw.trim());
    }

    return layer;
};

const pick = (key: string, ...layers: Layer[]): string | null | undefined => {
    for (const layer of layers) {
        if (layer.has(key)) {
            return layer.get(key);
        }
    }

    return undefined;
};

/** A path-typed value: `~/` expands to the home directory, anything else resolves against the cwd. */
const toPath = (value: string | null | undefined, home: string, cwd: string): string | undefined => {
    if (value === undefined) {
        return undefined;
    }

    if (value === null) {
        return notSure();
    }

    return value.startsWith("~/") ? resolve(home, value.slice(2)) : resolve(cwd, value);
};

/**
 * The directory npm treats as the project: the nearest one holding a `package.json` or a
 * `node_modules`, unless a `package.json` above it declares workspaces (npm then checks whether
 * the project is one of them, which is not reproduced here).
 */
const findLocalPrefix = (cwd: string): string => {
    let localPrefix: string | undefined;

    for (let directory = cwd; ; directory = dirname(directory)) {
        const manifest = join(directory, "package.json");
        const hasManifest = isFile(manifest);

        if (localPrefix === undefined) {
            if (hasManifest || isDirectory(join(directory, "node_modules"))) {
                localPrefix = directory;
            }
        } else if (hasManifest) {
            const content = JSON.parse(readFileSync(manifest, "utf8")) as { workspaces?: unknown } | null;

            if (content?.workspaces) {
                notSure();
            }
        }

        if (dirname(directory) === directory) {
            break;
        }
    }

    return localPrefix ?? cwd;
};

/** Resolves the files npm reads and the winning `script-shell` value, or throws `NotSure`. */
export const resolveNpmScriptShell = ({ cwd, env, execPath, npmPath }: NpmConfigContext): NpmConfigResolution => {
    const home = env["HOME"] || homedir();
    const defaultUserConfig = resolve(home, ".npmrc");
    const environment = readEnvLayer(env);
    const builtinFile = join(npmPath, "npmrc");
    const builtin = readRc(builtinFile);

    // Global mode drops the project layer, and this reader does not follow it.
    if (["global", "location"].some((key) => environment.has(key) || builtin.has(key))) {
        notSure();
    }

    const userConfigBeforeProject = toPath(pick("userconfig", environment, builtin), home, cwd) ?? defaultUserConfig;
    const projectFile = join(findLocalPrefix(cwd), ".npmrc");

    // npm never loads a project file that is also the user file (the home directory with a node_modules).
    const project = projectFile === userConfigBeforeProject ? undefined : readRc(projectFile);
    const projectLayer = project ?? new Map();

    const userFile = toPath(pick("userconfig", environment, projectLayer, builtin), home, cwd) ?? defaultUserConfig;
    const user = readRc(userFile);

    // npm's default global prefix: `$PREFIX`, else two levels above node (below `$DESTDIR` when set).
    const nodePrefix = dirname(dirname(execPath));
    const defaultPrefix = env["PREFIX"] || (env["DESTDIR"] ? join(env["DESTDIR"], nodePrefix) : nodePrefix);
    const prefix = toPath(pick("prefix", environment, projectLayer, user, builtin), home, cwd) ?? resolve(cwd, defaultPrefix);
    const globalFile = toPath(pick("globalconfig", environment, projectLayer, user, builtin), home, cwd) ?? resolve(prefix, "etc/npmrc");

    // npm refuses to load one file as two layers, and fails the whole command.
    if (new Set([builtinFile, ...(project ? [projectFile] : []), globalFile, userFile]).size !== (project ? 4 : 3)) {
        notSure();
    }

    const global = readRc(globalFile);
    const value = pick(SCRIPT_SHELL, environment, projectLayer, user, global, builtin) ?? null;

    return { sources: { builtin: builtinFile, global: globalFile, project: project ? projectFile : undefined, user: userFile }, value };
};

/** The first executable called `name` on `PATH`, as `execvp` (and so `env node`) finds it. */
const findExecutable = (name: string, pathValue: string): string => {
    for (const directory of pathValue.split(delimiter)) {
        // An empty entry means the current directory.
        if (directory === "") {
            notSure();
        }

        const candidate = join(directory, name);

        try {
            if (statSync(candidate).isFile()) {
                accessSync(candidate, constants.X_OK);

                return candidate;
            }
        } catch {
            // Not here, or not executable: execvp moves on to the next entry.
        }
    }

    return notSure();
};

/** Finds the npm package and the node binary a plain `npm` call would run, or throws `NotSure`. */
export const locateNpm = (env: NpmConfigContext["env"]): Pick<NpmConfigContext, "execPath" | "npmPath"> => {
    const pathValue = env["PATH"] ?? notSure();
    const entry = realpathSync(findExecutable("npm", pathValue));

    // A package manager shim or a wrapper script is not the npm package: its config rules are unknown.
    if (basename(entry) !== "npm-cli.js" || basename(dirname(entry)) !== "bin") {
        notSure();
    }

    const npmPath = dirname(dirname(entry));
    const manifest = JSON.parse(readFileSync(join(npmPath, "package.json"), "utf8")) as { name?: string; version?: string };

    if (manifest.name !== "npm" || !SUPPORTED_NPM_MAJORS.has(Number.parseInt(manifest.version ?? "", 10))) {
        notSure();
    }

    // npm starts with `#!/usr/bin/env node`: the first `node` on PATH, with symlinks resolved.
    return { execPath: realpathSync(findExecutable("node", pathValue)), npmPath };
};

/**
 * What `npm config get script-shell` would print, read from the files npm reads. `undefined` means
 * this reader is not certain and the caller should run npm.
 */
export const readScriptShellFromNpmConfig = (context?: Partial<NpmConfigContext>, platform: NodeJS.Platform = process.platform): ScriptShellLookup => {
    if (platform === "win32") {
        return undefined;
    }

    try {
        const env = context?.env ?? process.env;
        const located = context?.execPath && context.npmPath ? { execPath: context.execPath, npmPath: context.npmPath } : locateNpm(env);

        return resolveNpmScriptShell({ cwd: context?.cwd ?? process.cwd(), env, ...located }).value;
    } catch {
        return undefined;
    }
};
