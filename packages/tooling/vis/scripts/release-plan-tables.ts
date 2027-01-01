/**
 * The `release` key rule of the native release plan: which keys of `VisReleaseConfig` the plan commands (`status`,
 * `plan`, `next-version`, `check` without `--strict`, `ci plan`) depend on, and what the native side does with each.
 * `native/cli/src/release-plan-config.json` is this value; `__tests__/native/release-plan-config.test.ts` fails when the
 * two differ, when a key of `VisReleaseConfig` is in no class, and when the TypeScript plan reads a key that is
 * classified as never read.
 *
 * Every key is in exactly one class:
 *
 * 1. `implemented`: the native side reproduces the key, for the values described here.
 * 2. `notImplemented`: Node reads the key (or it names user code, a defence in depth) and the native side does not. The
 *    native side hands the command to Node when the key is set to anything but one of its `inert` values. `inertIn` names
 *    the shapes in which Node does not read the key at all: `skipRegistryLookup` (status, plan, next-version, ci plan:
 *    the current-version resolver is forced to `disk`) and `notStrict` (`check` without `--strict`).
 * 3. `neverRead`: no code the plan commands reach reads the key, so its value cannot change an answer.
 *
 * A key the plan commands read must never be in class 3 (a wrong answer); when in doubt a key is class 2 (a delegation).
 * The classes are about the plan commands only; a later shape (`changelog`, `check --strict`) classifies the keys it reads
 * before it is routed, and the test fails until it does.
 */

export interface NotImplementedKey {
    /** Values (compared as JSON) with which the key changes nothing. A key that is not set is always inert. */
    inert: unknown[];
    /** Shapes in which Node never reads the key. */
    inertIn?: ("notStrict" | "skipRegistryLookup")[];
}

const discover: NotImplementedKey = { inert: [{}, { discover: false }] };

export const RELEASE_KEY_CLASSES: {
    implemented: Record<string, string>;
    neverRead: string[];
    notImplemented: Record<string, NotImplementedKey>;
} = {
    implemented: {
        acknowledgeUnstable: "boolean",
        bumpDevDependencies: "boolean, or an array of package names",
        bumpMinorPreMajor: "boolean",
        bumpPatchForMinorPreMajor: "boolean",
        changesDir: "string",
        channels: "an object of channel objects: tag (string), prerelease, mode (auto-publish | version-pr), range (strings)",
        defaultManaged: "boolean",
        dependencyBumpRules: "an object of dependencies | devDependencies | optionalDependencies | peerDependencies, each false or { bumpAs, trigger }",
        fixed: "an array of groups: an array of package names, or an object with a packages array",
        ignore: "an array of glob patterns",
        include: "an array of glob patterns",
        linked: "an array of groups: an array of package names, or an object with a packages array",
        privatePackages: "an object with the booleans tag and version",
        updateInternalDependencies: "patch | minor | out-of-range",
    },
    neverRead: [
        "access",
        "aggregateRelease",
        "aggregateReleaseTagPattern",
        "allowCustomCommands",
        "floatingMajorTag",
        "formatChangedFiles",
        "githubHost",
        "gitlabHost",
        "gitSignCommits",
        "gitUser",
        "httpProxy",
        "ignoreCommitPattern",
        "ignoreReleaseCommits",
        "internalDependencyRanges",
        "notifications",
        "oneCommitPerPackage",
        "provider",
        "pushRetries",
        "signing",
        "snapshot",
        "successWalk",
        "tagTarget",
        "unreleasedDependencies",
        "verifyLockfile",
        "versionPr",
        "workspaceChangelog",
    ],
    notImplemented: {
        baseBranch: { inert: [], inertIn: ["notStrict"] },
        cargo: discover,
        changedFilePatterns: { inert: [], inertIn: ["notStrict"] },
        // User code or a custom formatter: never read by the plan commands, but named here so no gate admits it.
        changelog: { inert: ["default", "github", "conventional", "keep-a-changelog", false] },
        composer: discover,
        currentVersionResolver: { inert: ["disk"], inertIn: ["skipRegistryLookup"] },
        dart: discover,
        detectCatalogChanges: { inert: [false] },
        gem: discover,
        go: discover,
        gradle: discover,
        groupPreVersionCommands: { inert: [{}] },
        hex: discover,
        maven: discover,
        nuget: discover,
        packages: { inert: [{}] },
        plugins: { inert: [[]] },
        postPublishCommand: { inert: [""] },
        postVersionCommand: { inert: [""] },
        prePublishCommand: { inert: [""] },
        preVersionCommand: { inert: [""] },
        publish: { inert: [{}], inertIn: ["skipRegistryLookup"] },
        python: discover,
        releaseNoteTemplate: { inert: [{}] },
        releaseTagPattern: { inert: [], inertIn: ["skipRegistryLookup"] },
        swift: discover,
        zig: discover,
    },
};

const sorted = <T>(record: Record<string, T>): Record<string, T> => Object.fromEntries(Object.entries(record).toSorted(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)));

/** The text of `native/cli/src/release-plan-config.json`. */
export const renderReleasePlanConfig = (): string =>
    `${JSON.stringify(
        {
            implemented: sorted(RELEASE_KEY_CLASSES.implemented),
            neverRead: RELEASE_KEY_CLASSES.neverRead.toSorted(),
            notImplemented: sorted(RELEASE_KEY_CLASSES.notImplemented),
        },
        undefined,
        4,
    )}\n`;
