import zeptomatch from "zeptomatch";

import type { PerPackageReleaseConfig, WorkspacePackage } from "../types";

/**
 * The packages that claim `file` through `packages.&lt;name>.additionalPaths`: workspace-root-relative globs
 * for files that live outside a package's own directory but ship with it (release-please #1921).
 *
 * Any number of packages may claim one file, and a claim is additive: the package whose directory holds the
 * file keeps its own attribution, so a file inside one package can still be claimed by a sibling. `release
 * check` and `release generate` both attribute through this function so they cannot disagree.
 */
export const packagesClaimingFile = (
    file: string,
    packages: ReadonlyArray<Pick<WorkspacePackage, "name">>,
    perPackageConfig: ReadonlyMap<string, PerPackageReleaseConfig>,
): string[] =>
    packages
        .filter(({ name }) => perPackageConfig.get(name)?.additionalPaths?.some((pattern) => zeptomatch(pattern, file)))
        .map(({ name }) => name);
