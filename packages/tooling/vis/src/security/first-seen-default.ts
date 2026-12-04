/**
 * The release-age cooldown every install-time check applies when the project
 * config does not set one.
 *
 * `security.policies.firstSeen.minutes` is the single setting. It is left
 * unset in the loaded config on purpose: `vis security sync`, the drift
 * check and the PM-native config readers all treat "unset" as "this project
 * has no opinion" and must not write a value the user never chose. Every
 * consumer that enforces the cooldown (the lockfile policy, `vis add`,
 * `vis update`) resolves it here instead, so there is exactly one place that
 * knows the default. The native binary keeps the same constant in
 * `native/cli/src/security_verify_online.rs`.
 */

import type { VisConfig } from "../config/types";
import { readPmNativeMinimumReleaseAge } from "./pm-native-release-age";

/** Cooldown in minutes (24 hours) applied when `security.policies.firstSeen.minutes` is unset. */
export const DEFAULT_FIRST_SEEN_MINUTES = 1440;

/**
 * Tail of a block message when the cooldown is the default rather than a
 * value the user wrote. Byte-identical to `DEFAULT_NOTE` in
 * `native/cli/src/security_verify_online.rs`.
 */
export const FIRST_SEEN_DEFAULT_NOTE = "the default; set security.policies.firstSeen.minutes to change it, 0 turns it off";

export interface FirstSeenResolution {
    /**
     * Package patterns exempt from the cooldown: `security.policies.firstSeen.exclude`
     * (even when empty), else the package manager's own exclusion list.
     */
    exclude: string[];
    /** Cooldown in minutes; `0` means the check is off. */
    minutes: number;
    /** `"default"` when the config sets no usable `minutes`. */
    source: "config" | "default";
}

/** Where to look for the package manager's own release-age exclusions. */
export interface FirstSeenContext {
    packageManager: string;
    workspaceRoot: string;
}

/**
 * Resolve the effective cooldown from a loaded config.
 *
 * - unset (or not a finite number) → {@link DEFAULT_FIRST_SEEN_MINUTES}, `source: "default"`
 * - `0` or a negative number → `0` (off), `source: "config"` — the documented opt-out
 * - any other number → that value, `source: "config"`
 *
 * Exclusions: an explicit `firstSeen.exclude` (even `[]`) wins. Without one, and
 * when `context` is given, the package manager's own list applies (pnpm
 * `minimumReleaseAgeExclude`, bun `minimumReleaseAgeExcludes`, yarn
 * `npmPreapprovedPackages`), so a project that exempts a package there is not
 * failed by the default cooldown.
 */
export const resolveFirstSeen = (config: VisConfig | undefined, context?: FirstSeenContext): FirstSeenResolution => {
    const firstSeen = config?.security?.policies?.firstSeen;
    const exclude = firstSeen?.exclude ?? (context ? readPmNativeMinimumReleaseAge(context.workspaceRoot, context.packageManager).excludes : undefined) ?? [];
    const configured = firstSeen?.minutes;

    if (typeof configured === "number" && Number.isFinite(configured)) {
        return { exclude, minutes: Math.max(0, configured), source: "config" };
    }

    return { exclude, minutes: DEFAULT_FIRST_SEEN_MINUTES, source: "default" };
};

/**
 * Matches a package against a firstSeen exclude pattern. Supports an
 * exact `name`, an exact `name@version`, and a trailing `*` glob on the
 * name (`@scope/*`, `eslint-*`) — same grammar the other policy modules
 * and `findAcceptedRisk` use so config is consistent across policies.
 */
export const isExcluded = (name: string, version: string, exclude: string[]): boolean => {
    for (const pattern of exclude) {
        if (pattern === name || pattern === `${name}@${version}`) {
            return true;
        }

        if (pattern.endsWith("*") && name.startsWith(pattern.slice(0, -1))) {
            return true;
        }
    }

    return false;
};
