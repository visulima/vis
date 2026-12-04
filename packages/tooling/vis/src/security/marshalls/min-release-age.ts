/**
 * Minimum-release-age marshall.
 *
 * Refuses to add a version that was published less than the cooldown ago
 * (`security.policies.firstSeen.minutes`, 24 hours when unset) — the
 * pre-install counterpart of the `firstSeen` lockfile policy, so a
 * same-day compromised publish never reaches `node_modules` through
 * `vis add`.
 *
 * The age is checked against the concrete version the package manager will
 * pick, read from the packument: an exact pin is that version, a range is its
 * highest stable match, a dist-tag is what the tag points at, and a bare name
 * is `latest`. A package whose age cannot be established (registry error, a
 * spec that names no version) is reported as an `unverified` finding so the
 * gate is never silently skipped.
 *
 * The cooldown arrives resolved (see `resolveFirstSeen`); the marshall
 * itself never reads config. Disabled by `MARSHALL_DISABLE_MIN_RELEASE_AGE`
 * (the same switch `vis update` honours) and by a resolved cooldown of `0`.
 */

import { maxSatisfying, prerelease, valid, validRange } from "semver";

import { isExcluded } from "../first-seen-default";
import { DEFAULT_MARSHALL_CONCURRENCY, mapWithConcurrency } from "./concurrency";
import type { Packument } from "./packument";
import { getPackument } from "./packument";
import { isMarshallDisabled } from "./registry";

const MS_PER_MINUTE = 60_000;

export interface MinReleaseAgeTarget {
    name: string;
    /** What the user typed after `@`: a version, a range or a dist-tag. Absent for a bare name. */
    spec?: string;
}

export type MinReleaseAgeFinding
    = | {
        /** Whole minutes since the version was published (floored, never negative). */
        ageMinutes: number;
        kind: "too-new";
        packageName: string;
        /** ISO time the registry recorded for the version. */
        publishedAt: string;
        version: string;
    }
    | {
        kind: "unverified";
        packageName: string;
        reason: string;
        spec?: string;
    };

export interface RunMinReleaseAgeMarshallOptions {
    /** Max packages inspected in parallel. Defaults to {@link DEFAULT_MARSHALL_CONCURRENCY}. */
    concurrency?: number;
    /** Package names/patterns (exact, `name@version`, trailing `*`) exempt from the cooldown. */
    exclude?: string[];
    /** Cooldown in minutes. `0` (or less) disables the marshall. */
    minutes: number;
    /** Override "now" for tests so the age math is deterministic. */
    now?: () => number;
    /** Answer from the packument cache only; a miss is "nothing to check", not a failure. */
    offline?: boolean;
    signal?: AbortSignal;
    workspaceRoot?: string;
}

/**
 * The concrete version a package manager picks for `spec`, read from the
 * packument. `undefined` when the spec names no version in it.
 */
export const resolveReleaseVersion = (packument: Packument, spec: string | undefined): string | undefined => {
    const tags = packument["dist-tags"] ?? {};

    if (spec === undefined || spec === "") {
        return tags.latest;
    }

    const exact = valid(spec);

    if (exact !== null) {
        return exact;
    }

    if (validRange(spec) !== null) {
        const stable = Object.keys(packument.versions).filter((version) => prerelease(version) === null);

        return maxSatisfying(stable, spec) ?? undefined;
    }

    return tags[spec];
};

export const runMinReleaseAgeMarshall = async (targets: MinReleaseAgeTarget[], options: RunMinReleaseAgeMarshallOptions): Promise<MinReleaseAgeFinding[]> => {
    if (options.minutes <= 0 || isMarshallDisabled("minReleaseAge")) {
        return [];
    }

    const exclude = options.exclude ?? [];
    const now = options.now ?? (() => Date.now());
    const concurrency = options.concurrency ?? DEFAULT_MARSHALL_CONCURRENCY;
    const thresholdMs = options.minutes * MS_PER_MINUTE;

    const perTarget = await mapWithConcurrency(targets, concurrency, async ({ name, spec }): Promise<MinReleaseAgeFinding | undefined> => {
        // A name or glob pattern exempts the package whatever version the spec resolves to.
        if (isExcluded(name, "", exclude)) {
            return undefined;
        }

        let packument: Packument | undefined;

        try {
            packument = await getPackument(name, { offline: options.offline, signal: options.signal, workspaceRoot: options.workspaceRoot });
        } catch (error) {
            return { kind: "unverified", packageName: name, reason: error instanceof Error ? error.message : String(error), spec };
        }

        // The registry does not know the package (or, offline, the cache does not): nothing to check.
        if (packument === undefined) {
            return undefined;
        }

        const version = resolveReleaseVersion(packument, spec);

        if (version === undefined) {
            return { kind: "unverified", packageName: name, reason: `${spec === undefined || spec === "" ? "no latest version" : `"${spec}"`} names no version in the registry`, spec };
        }

        if (isExcluded(name, version, exclude)) {
            return undefined;
        }

        const publishedAt = packument.time?.[version];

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

        return { ageMinutes: Math.max(0, Math.floor(ageMs / MS_PER_MINUTE)), kind: "too-new", packageName: name, publishedAt, version };
    });

    return perTarget.filter((entry): entry is MinReleaseAgeFinding => entry !== undefined);
};
