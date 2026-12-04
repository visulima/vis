/**
 * Minimum-release-age marshall.
 *
 * Refuses to add a version that was published less than the cooldown ago
 * (`security.policies.firstSeen.minutes`, 24 hours when unset) — the
 * pre-install counterpart of the `firstSeen` lockfile policy, so a
 * same-day compromised publish never reaches `node_modules` through
 * `vis add`.
 *
 * The cooldown arrives resolved (see `resolveFirstSeen`); the marshall
 * itself never reads config. Disabled by `MARSHALL_DISABLE_MIN_RELEASE_AGE`
 * (the same switch `vis update` honours) and by a resolved cooldown of `0`.
 */

import { isExcluded } from "../first-seen-default";
import { DEFAULT_MARSHALL_CONCURRENCY, mapWithConcurrency } from "./concurrency";
import { getPackument } from "./packument";
import { isMarshallDisabled } from "./registry";

const MS_PER_MINUTE = 60_000;

export interface MinReleaseAgeFinding {
    /** Whole minutes since the version was published (floored, never negative). */
    ageMinutes: number;
    packageName: string;
    /** ISO time the registry recorded for the version. */
    publishedAt: string;
    version: string;
}

export interface RunMinReleaseAgeMarshallOptions {
    /** Max packages inspected in parallel. Defaults to {@link DEFAULT_MARSHALL_CONCURRENCY}. */
    concurrency?: number;
    /** Package names/patterns (exact, `name@version`, trailing `*`) exempt from the cooldown. */
    exclude?: string[];
    /** Cooldown in minutes. `0` (or less) disables the marshall. */
    minutes: number;
    /** Override "now" for tests so the age math is deterministic. */
    now?: () => number;
    signal?: AbortSignal;
    workspaceRoot?: string;
}

export const runMinReleaseAgeMarshall = async (
    packages: { name: string; version: string }[],
    options: RunMinReleaseAgeMarshallOptions,
): Promise<MinReleaseAgeFinding[]> => {
    if (options.minutes <= 0 || isMarshallDisabled("minReleaseAge")) {
        return [];
    }

    const exclude = options.exclude ?? [];
    const now = options.now ?? (() => Date.now());
    const concurrency = options.concurrency ?? DEFAULT_MARSHALL_CONCURRENCY;
    const thresholdMs = options.minutes * MS_PER_MINUTE;

    const perPackage = await mapWithConcurrency(packages, concurrency, async ({ name, version }): Promise<MinReleaseAgeFinding | undefined> => {
        if (isExcluded(name, version, exclude)) {
            return undefined;
        }

        const packument = await getPackument(name, { signal: options.signal, workspaceRoot: options.workspaceRoot });
        const publishedAt = packument?.time?.[version];

        if (publishedAt === undefined) {
            return undefined;
        }

        const publishedMs = Date.parse(publishedAt);

        if (Number.isNaN(publishedMs)) {
            return undefined;
        }

        const ageMs = now() - publishedMs;

        if (ageMs >= thresholdMs) {
            return undefined;
        }

        return { ageMinutes: Math.max(0, Math.floor(ageMs / MS_PER_MINUTE)), packageName: name, publishedAt, version };
    });

    return perPackage.filter((entry): entry is MinReleaseAgeFinding => entry !== undefined);
};
