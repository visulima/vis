/**
 * `vis add --save-types`: after the main add succeeded, save the DefinitelyTyped
 * package of every added registry package whose installed version ships no types.
 *
 * Every step that cannot be completed is reported as a "skipped" line naming the types
 * package and the reason; nothing here may fail the add that already ran.
 */

import { realpathSync } from "node:fs";

import { isAccessibleSync, readJsonSync } from "@visulima/fs";
import { isAbsolute, join, relative, resolve } from "@visulima/path";
import { coerce, major, minor, prerelease, rcompare, valid } from "semver";

import { pail } from "../../io/logger";
import { findInstalledPackage } from "../../pm/pm-runner";
import type { Packument } from "../../security/marshalls/packument";
import { getPackument } from "../../security/marshalls/packument";
import { matchesPattern } from "../../util/catalog/patterns";
import { parsePackageArgument } from "../../util/utils";

const DEP_SECTIONS = ["dependencies", "devDependencies", "optionalDependencies", "peerDependencies"] as const;
const MS_PER_MINUTE = 60_000;
const TYPES_SCOPE = "@types/";

/** The parts of an installed `package.json` that decide whether it ships its own types. */
export interface InstalledTypesManifest {
    exports?: unknown;
    main?: string;
    types?: string;
    typings?: string;
    version?: string;
}

/** A release-age gate: versions published less than `minutes` ago are not eligible, except for names matching `excludes`. */
export interface ReleaseAgeWindow {
    excludes?: string[];
    minutes?: number;
}

export type TypesPick = { reason: string } | { version: string };

/**
 * `react` → `@types/react`, `@scope/name` → `@types/scope__name`. `undefined` for an
 * `@types/*` package, which has no typings package of its own.
 */
export const typesPackageName = (name: string): string | undefined => {
    if (name.startsWith(TYPES_SCOPE)) {
        return undefined;
    }

    if (name.startsWith("@")) {
        const slash = name.indexOf("/");

        return slash === -1 ? undefined : `${TYPES_SCOPE}${name.slice(1, slash)}__${name.slice(slash + 1)}`;
    }

    return `${TYPES_SCOPE}${name}`;
};

/**
 * Whether a spec names a registry release (a version, range or dist-tag, or a catalog entry),
 * as opposed to a git/file/tarball/workspace/alias source that has no DefinitelyTyped twin.
 */
export const isRegistrySpec = (spec: string | undefined): boolean => spec === undefined || spec.startsWith("catalog:") || /^[\w.^~<>=*|+, -]*$/.test(spec);

const hasTypesCondition = (value: unknown): boolean => {
    if (value === null || typeof value !== "object") {
        return false;
    }

    if (Array.isArray(value)) {
        return value.some((item) => hasTypesCondition(item));
    }

    return Object.entries(value).some(([key, inner]) => key === "types" || key.startsWith("types@") || hasTypesCondition(inner));
};

const entryFiles = (value: unknown): string[] => {
    if (typeof value === "string") {
        return [value];
    }

    if (Array.isArray(value)) {
        return value.flatMap((item) => entryFiles(item));
    }

    if (value !== null && typeof value === "object") {
        return Object.values(value).flatMap((item) => entryFiles(item));
    }

    return [];
};

const DECLARATION_FILE = /\.d\.[cm]?ts$/;
const SCRIPT_EXTENSION = /\.[cm]?[jt]sx?$/;

const declarationCandidates = (file: string): string[] => {
    if (DECLARATION_FILE.test(file)) {
        return [file];
    }

    // `main: "lib"` and `main: "./lib/"` name a directory, which TypeScript resolves to its `index.d.ts`.
    const entry = file.replace(/\/+$/, "");
    const base = entry.replace(SCRIPT_EXTENSION, "");
    const candidates = [`${base}.d.ts`, `${base}.d.mts`, `${base}.d.cts`];

    return SCRIPT_EXTENSION.test(entry) ? candidates : [...candidates, `${entry}/index.d.ts`, `${entry}/index.d.mts`, `${entry}/index.d.cts`];
};

/** The absolute path of `relativePath` inside `directory`, or `undefined` when it points outside the package. */
const insidePackage = (directory: string, relativePath: string): string | undefined => {
    const inside = relative(directory, resolve(directory, relativePath));

    return inside === ".." || inside.startsWith("../") || isAbsolute(inside) ? undefined : join(directory, inside);
};

/** Whether the installed copy is linked from outside any `node_modules`: a workspace package or a `link:` source, which has no registry release. */
const isLocalPackage = (directory: string): boolean => {
    try {
        return !realpathSync(directory).replaceAll("\\", "/").split("/").includes("node_modules");
    } catch {
        return false;
    }
};

/**
 * Whether an installed package ships its own types: a `types`/`typings` field, a `types`
 * condition anywhere in `exports`, or a `.d.ts`/`.d.mts`/`.d.cts` next to its `main` (default
 * `index.js`) or any `exports` entry. `hasFile` answers for a path relative to the package.
 */
export const shipsTypes = (manifest: InstalledTypesManifest, hasFile: (relativePath: string) => boolean): boolean => {
    if (typeof manifest.types === "string" || typeof manifest.typings === "string" || hasTypesCondition(manifest.exports)) {
        return true;
    }

    const entries = [manifest.main ?? "index.js", ...entryFiles(manifest.exports)];

    return entries.some((entry) => declarationCandidates(entry).some((candidate) => hasFile(candidate)));
};

/** The release line of an installed package that its typings follow. */
export interface InstalledLine {
    major: number;
    minor: number;
}

/**
 * The release of `typesName` to save for an installed package on `installed`: the newest stable
 * release on its major that has left the release-age window. On major 0 every minor is a breaking
 * line, so only releases of the same `0.minor` count. When that release is deprecated (a stub
 * published after the package began shipping its own types) nothing is saved, rather than falling back
 * to an older typings release that describes a different API.
 */
export const pickTypesVersion = (typesName: string, packument: Packument, installed: InstalledLine, window: ReleaseAgeWindow = {}, now: number = Date.now()): TypesPick => {
    const line = installed.major === 0 ? `0.${String(installed.minor)}` : `major ${String(installed.major)}`;
    const onLine = Object.keys(packument.versions).filter(
        (version) => valid(version) !== null && prerelease(version) === null && major(version) === installed.major && (installed.major !== 0 || minor(version) === installed.minor),
    );

    if (onLine.length === 0) {
        return { reason: `no stable release on ${line}` };
    }

    const minutes = window.minutes ?? 0;
    const gated = minutes > 0 && !window.excludes?.some((pattern) => matchesPattern(typesName, pattern));
    // A version with no usable publish time passes, as it does in the `firstSeen` policy.
    const eligible = gated
        ? onLine.filter((version) => {
            const published = Date.parse(packument.time?.[version] ?? "");

            return Number.isNaN(published) || now - published >= minutes * MS_PER_MINUTE;
        })
        : onLine;

    if (eligible.length === 0) {
        return { reason: `every release on ${line} is younger than the ${String(minutes)}-minute release-age window` };
    }

    const [newest] = [...eligible].sort(rcompare) as [string];
    const deprecated = packument.versions[newest]?.deprecated;

    if (deprecated) {
        return { reason: `${typesName}@${newest} is deprecated (${deprecated.replaceAll(/\s+/g, " ").trim()})` };
    }

    return { version: newest };
};

const listedDependencies = (directory: string): Set<string> => {
    const listed = new Set<string>();

    try {
        const manifest = readJsonSync(join(directory, "package.json")) as Record<string, Record<string, string> | undefined>;

        for (const section of DEP_SECTIONS) {
            for (const name of Object.keys(manifest[section] ?? {})) {
                listed.add(name);
            }
        }
    } catch {
        // No readable package.json: nothing is listed.
    }

    return listed;
};

export interface SaveTypesArguments {
    /** The pre-add checks (typosquat, marshalls, Socket) for one `name@version` spec: the specs to go on with, or `undefined` to stop. */
    checks: (specs: string[]) => Promise<string[] | undefined>;
    /** Saves the specs to `devDependencies` with the package manager; returns its exit code. */
    install: (specs: string[]) => number;
    /** The packages as typed on the command line. */
    packages: string[];
    /** The directory whose `package.json` received the added packages; its `node_modules` is searched first. */
    targetDirectory: string;
    /** The release-age gate the version pick honours. */
    window?: ReleaseAgeWindow;
    /** The workspace root, for the registry and credentials of `.npmrc`. */
    workspaceRoot: string | undefined;
}

const skip = (typesName: string, reason: string): void => {
    pail.info(`skipped ${typesName}: ${reason}`);
};

/**
 * Saves the typings of the added packages. Never throws and never changes the exit code of the
 * add: whatever cannot be done is printed as a `skipped` line.
 */
export const saveTypes = async ({ checks, install, packages, targetDirectory, window, workspaceRoot }: SaveTypesArguments): Promise<void> => {
    const listed = listedDependencies(targetDirectory);
    const seen = new Set<string>();
    const planned: string[] = [];
    const plannedNames: string[] = [];

    for (const argument of packages) {
        const { name, versionSpec } = parsePackageArgument(argument);
        const typesName = name ? typesPackageName(name) : undefined;

        if (typesName === undefined || !isRegistrySpec(versionSpec) || seen.has(typesName)) {
            continue;
        }

        seen.add(typesName);

        // A types package the project already lists, in any dependency field, is kept as it is.
        if (listed.has(typesName)) {
            continue;
        }

        try {
            const installed = findInstalledPackage(targetDirectory, name);

            if (installed === undefined) {
                skip(typesName, `${name} is not installed under node_modules, so its typings cannot be checked`);

                continue;
            }

            if (isLocalPackage(installed.directory)) {
                skip(typesName, `${name} is a local package, not a registry release`);

                continue;
            }

            const shipped = shipsTypes(installed.manifest, (relativePath) => {
                const path = insidePackage(installed.directory, relativePath);

                return path !== undefined && isAccessibleSync(path);
            });

            if (shipped) {
                continue;
            }

            const installedVersion = coerce(installed.manifest.version ?? "");

            if (installedVersion === null) {
                skip(typesName, `the installed version of ${name} is not readable`);

                continue;
            }

            const packument = await getPackument(typesName, { workspaceRoot });

            if (packument === undefined) {
                skip(typesName, "no such package on the registry");

                continue;
            }

            const pick = pickTypesVersion(typesName, packument, { major: installedVersion.major, minor: installedVersion.minor }, window);

            if ("reason" in pick) {
                skip(typesName, pick.reason);

                continue;
            }

            const spec = `${typesName}@${pick.version}`;
            const checked = await checks([spec]);

            if (checked?.[0] !== spec) {
                skip(typesName, "a pre-add check did not let it through");

                continue;
            }

            planned.push(spec);
            plannedNames.push(typesName);
        } catch (error) {
            skip(typesName, `lookup failed (${error instanceof Error ? error.message : String(error)})`);
        }
    }

    if (planned.length === 0) {
        return;
    }

    let code: number;

    try {
        code = install(planned);
    } catch (error) {
        code = 1;
        pail.debug(`save-types: the package manager could not run (${error instanceof Error ? error.message : String(error)})`);
    }

    if (code !== 0) {
        for (const typesName of plannedNames) {
            skip(typesName, `the package manager exited with code ${String(code)}`);
        }
    }
};
