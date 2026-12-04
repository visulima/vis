import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { version as buildTimeVersion } from "../../package.json";

// The version literal inlined by the bundler. CI builds every package *before*
// semantic-release bumps the manifests, so in a published tarball this value is
// always one release behind (visulima/visulima#741) — it is only a last-resort
// fallback for exotic layouts where the manifest can't be located at runtime.
const BUILD_TIME_VERSION = buildTimeVersion;

const PACKAGE_NAME = "@visulima/vis";

let cachedVersion: string | undefined;

/**
 * Read the nearest `package.json` at or above `start`. A plain upward walk over `node:fs`: this runs
 * on every start, and `@visulima/package` (the usual finder) is a large module to load for a read
 * this small.
 */
const readNearestManifest = (start: string): { name?: unknown; version?: unknown } => {
    for (let directory = start; ; directory = dirname(directory)) {
        let raw: string;

        try {
            raw = readFileSync(join(directory, "package.json"), "utf8");
        } catch (error) {
            if (dirname(directory) === directory) {
                throw error;
            }

            continue;
        }

        return JSON.parse(raw) as { name?: unknown; version?: unknown };
    }
};

/**
 * Resolve vis's own version from the `package.json` that actually shipped,
 * rather than from a literal frozen at build time.
 *
 * `VIS_VERSION` wins when set — `injectVersion()` exports it so child processes
 * spawned by vis report the same version as their parent.
 * @returns The resolved semver string.
 */
const getPackageVersion = (): string => {
    if (cachedVersion !== undefined) {
        return cachedVersion;
    }

    const fromEnvironment = process.env["VIS_VERSION"];

    if (fromEnvironment) {
        cachedVersion = fromEnvironment;

        return cachedVersion;
    }

    try {
        // Walk up from this module's location, not from `process.cwd()` — the
        // nearest manifest above `dist/**` is vis's own, at whatever depth the
        // bundler happened to place the chunk.
        const packageJson = readNearestManifest(dirname(fileURLToPath(import.meta.url)));

        if (packageJson.name === PACKAGE_NAME && typeof packageJson.version === "string") {
            cachedVersion = packageJson.version;

            return cachedVersion;
        }
    } catch {
        // No manifest found (unusual bundling, a single-file build) — fall through.
    }

    cachedVersion = BUILD_TIME_VERSION;

    return cachedVersion;
};

export default getPackageVersion;
