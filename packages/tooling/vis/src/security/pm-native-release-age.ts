/**
 * The package manager's own release-age settings, read from its native config
 * (`pnpm-workspace.yaml`, `bunfig.toml`, `.npmrc`, `.yarnrc.yml`).
 */

import { isAccessibleSync, readFileSync } from "@visulima/fs";
import { readTomlSync } from "@visulima/fs/toml";
import { readYamlSync } from "@visulima/fs/yaml";
import { join } from "@visulima/path";

export interface PmNativeMinimumReleaseAge {
    /**
     * Package names/patterns exempt from the minimum-release-age check.
     * pnpm spells this `minimumReleaseAgeExclude` (singular) under
     * `pnpm-workspace.yaml`; bun spells it `minimumReleaseAgeExcludes`
     * (plural) under `bunfig.toml [install]`. We normalise to the
     * vis-internal singular shape.
     */
    excludes?: string[];
    /** Value in minutes; undefined when the PM-native config doesn't pin it. */
    minutes?: number;
}

/**
 * Parses a time string (e.g. `"2d"`, `"48h"`, `"15m"`, `"1w"`) into minutes.
 * Supports `m` (minutes), `h` (hours), `d` (days), `w` (weeks). Bare numbers
 * fall back to minutes for forgiving config (e.g. `min-release-age=2880`).
 * Returns `undefined` for malformed input so callers can ignore corrupt config.
 */
export const parseTimeStringToMinutes = (input: string): number | undefined => {
    const trimmed = input.trim();

    if (trimmed === "") {
        return undefined;
    }

    const match = /^(\d+(?:\.\d+)?)\s*([mhdw])?$/i.exec(trimmed);

    if (!match) {
        return undefined;
    }

    const value = Number.parseFloat(match[1]!);

    if (!Number.isFinite(value) || value < 0) {
        return undefined;
    }

    switch ((match[2] ?? "m").toLowerCase()) {
        case "d": {
            return value * 60 * 24;
        }
        case "h": {
            return value * 60;
        }
        case "m": {
            return value;
        }
        case "w": {
            return value * 60 * 24 * 7;
        }
        default: {
            return undefined;
        }
    }
};

/**
 * Parses a `.npmrc` `min-release-age` value into minutes. npm's CLI defines
 * this option as `null or Number` measured in **days**, so a bare integer
 * like `"1"` means one day — not one minute. Legacy `Nd`/`Nh`/`Nm` strings
 * (older vis writes and hand-edits) still fall back to `parseTimeStringToMinutes`
 * for forgiving drift comparison until `vis security sync` rewrites them.
 */
export const parseNpmReleaseAgeValue = (raw: string): number | undefined => {
    const trimmed = raw.trim();

    if (/^\d+(?:\.\d+)?$/.test(trimmed)) {
        return Number.parseFloat(trimmed) * 1440;
    }

    return parseTimeStringToMinutes(trimmed);
};

/**
 * Reads `minimumReleaseAge` (and the excludes list) from the package
 * manager's native config. Returns an object with both fields so callers
 * can merge them into vis-config defaults uniformly.
 *
 * Per-PM mapping (all returned values normalised to **minutes** — the
 * vis-internal canonical unit):
 *
 * - pnpm: `pnpm-workspace.yaml` top-level — value already in minutes.
 * - bun: `bunfig.toml [install]` — value in **seconds**, divided by 60.
 *   Bun's installer knobs (registry, scopes, lockfile, minimumReleaseAge, …)
 *   all live under `[install]` per https://bun.sh/docs/runtime/bunfig#install.
 * - npm: `.npmrc` `min-release-age=&lt;integer>` — npm's option type is
 *   `null or Number` measured in **days**, so a bare integer maps to days × 1440
 *   minutes. Legacy `Nd`/`Nh`/`Nm` strings from earlier vis releases or hand-
 *   edits are still accepted via `parseNpmReleaseAgeValue` for forgiving drift
 *   comparison, but npm itself would `parseInt` those (silently misreading
 *   `48h` as 48 *days*).
 * - yarn: `.yarnrc.yml` `npmMinimalAgeGate: &lt;minutes>` — yarn's docs spell
 *   this as a duration string but yarnpkg/berry#6991 makes day suffixes parse
 *   as minutes. Vis writes a bare integer in minutes to dodge the bug. We
 *   still accept duration strings on read for back-compat.
 */
export const readPmNativeMinimumReleaseAge = (workspaceRoot: string, packageManager: string): PmNativeMinimumReleaseAge => {
    try {
        switch (packageManager) {
            case "bun": {
                const tomlPath = join(workspaceRoot, "bunfig.toml");

                if (isAccessibleSync(tomlPath)) {
                    const data = readTomlSync(tomlPath) as
                        | {
                            install?: {
                                minimumReleaseAge?: number;
                                minimumReleaseAgeExcludes?: string[];
                            };
                        }
                        | undefined;
                    const rawSeconds = data?.install?.minimumReleaseAge;

                    return {
                        excludes: Array.isArray(data?.install?.minimumReleaseAgeExcludes) ? data.install.minimumReleaseAgeExcludes : undefined,
                        // Bun stores seconds; vis canonicalises on minutes.
                        minutes: typeof rawSeconds === "number" ? Math.round(rawSeconds / 60) : undefined,
                    };
                }

                break;
            }

            case "npm": {
                const npmrcPath = join(workspaceRoot, ".npmrc");

                if (isAccessibleSync(npmrcPath)) {
                    const content = readFileSync(npmrcPath);
                    const match = /^\s*min-release-age\s*=\s*([^\s#;]+)/m.exec(content);

                    return { minutes: match ? parseNpmReleaseAgeValue(match[1]!) : undefined };
                }

                break;
            }

            case "pnpm": {
                const yamlPath = join(workspaceRoot, "pnpm-workspace.yaml");

                if (isAccessibleSync(yamlPath)) {
                    const data = readYamlSync(yamlPath) as
                        | {
                            minimumReleaseAge?: number;
                            minimumReleaseAgeExclude?: string[];
                        }
                        | undefined;

                    return {
                        excludes: Array.isArray(data?.minimumReleaseAgeExclude) ? data.minimumReleaseAgeExclude : undefined,
                        minutes: typeof data?.minimumReleaseAge === "number" ? data.minimumReleaseAge : undefined,
                    };
                }

                break;
            }

            case "yarn": {
                const yarnrcPath = join(workspaceRoot, ".yarnrc.yml");

                if (isAccessibleSync(yarnrcPath)) {
                    const data = readYamlSync(yarnrcPath) as
                        | {
                            npmMinimalAgeGate?: number | string;
                            npmPreapprovedPackages?: string[];
                        }
                        | undefined;
                    const raw = data?.npmMinimalAgeGate;
                    // yarn's native exclude list — names/globs exempt from the
                    // age gate. Read it so merges stay additive (a destructive
                    // rewrite would drop pre-existing preapprovals).
                    const excludes = Array.isArray(data?.npmPreapprovedPackages) ? data.npmPreapprovedPackages : undefined;

                    if (typeof raw === "string") {
                        return { excludes, minutes: parseTimeStringToMinutes(raw) };
                    }

                    if (typeof raw === "number") {
                        // Bare numeric value in .yarnrc.yml — yarn's docs use a
                        // string like "48h", but a teammate may have written a
                        // raw number. Treat it as minutes for symmetry with pnpm.
                        return { excludes, minutes: raw };
                    }
                }

                break;
            }

            default: {
                break;
            }
        }
    } catch {
        // Non-critical: if parsing fails, skip the sync check.
    }

    return {};
};
