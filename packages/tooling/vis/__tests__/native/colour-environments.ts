/**
 * The colour environments the native-vs-Node parity tests run both sides in.
 *
 * pail (the Node CLI's logger) colours the header of its log lines where `@visulima/is-ansi-color-supported` says
 * so, and the native binary decides with the same rules (`piped_colour_level` in `native/cli/src/term.rs`). A test
 * that wants its output independent of the machine it runs on drops every variable in {@link COLOUR_VARIABLES}
 * from the environment it builds, then adds the one environment of the case. A CI runner sets several of them
 * (`GITHUB_ACTIONS`, `GITHUB_WORKFLOW`, `TERM`, ...), so leaving them in would colour every case.
 */

/** Every variable the colour detection reads, plus the ones it ignores that people expect it to (`CLICOLOR_FORCE`). */
export const COLOUR_VARIABLES = [
    "AGENT_NAME",
    "APPVEYOR",
    "BUILDKITE",
    "CIRCLECI",
    "CI_NAME",
    "CLICOLOR_FORCE",
    "COLORTERM",
    "DRONE",
    "FORCE_COLOR",
    "GITEA_ACTIONS",
    "GITHUB_ACTIONS",
    "GITHUB_WORKFLOW",
    "GITLAB_CI",
    "NODE_DISABLE_COLORS",
    "NO_COLOR",
    "PM2_HOME",
    "TEAMCITY_VERSION",
    "TERM",
    "TERMINAL_EMULATOR",
    "TERM_PROGRAM",
    "TERM_PROGRAM_VERSION",
    "TF_BUILD",
    "TRAVIS",
    "pm_id",
] as const;

/** `env` without the variables the colour detection reads. */
export const withoutColour = <T extends Record<string, string | undefined>>(env: T): T =>
    Object.fromEntries(Object.entries(env).filter(([key]) => !(COLOUR_VARIABLES as ReadonlyArray<string>).includes(key))) as T;

/**
 * The environments pail's detection tells apart: CI providers (level 3 and level 1), every `FORCE_COLOR` level,
 * `NO_COLOR` against a provider, a dumb or colour `TERM`, and the variables it ignores. All of them need a CI
 * marker (`CI=1`) from the test, which is what turns the native path on.
 */
export const COLOUR_ENVIRONMENTS: Record<string, string>[] = [
    { GITHUB_ACTIONS: "true" },
    { COLUMNS: "50", GITHUB_ACTIONS: "true" },
    { GITLAB_CI: "true" },
    { CIRCLECI: "true" },
    { BUILDKITE: "true" },
    { FORCE_COLOR: "0" },
    { FORCE_COLOR: "1" },
    { FORCE_COLOR: "2" },
    { FORCE_COLOR: "3" },
    { FORCE_COLOR: "true" },
    { FORCE_COLOR: "false", GITHUB_ACTIONS: "true" },
    { GITHUB_ACTIONS: "true", NO_COLOR: "1" },
    { TERM: "xterm-256color" },
    { GITHUB_ACTIONS: "true", TERM: "dumb" },
    { COLORTERM: "truecolor" },
    { TERM_PROGRAM: "vscode" },
    { CLICOLOR_FORCE: "1" },
];

/** The environments of a CI runner and its neighbours: the grouping compares exactly, the colour is presence based. */
export const GROUPING_ENVIRONMENTS: Record<string, string>[] = [
    { GITHUB_ACTIONS: "true" },
    { GITHUB_ACTIONS: "1" },
    { GITHUB_ACTIONS: "false" },
    { GITHUB_ACTIONS: "TRUE" },
    { GITHUB_WORKFLOW: "ci" },
    { GITLAB_CI: "true" },
    { GITLAB_CI: "1" },
    { BUILDKITE: "true" },
    { BUILDKITE: "1" },
    { TF_BUILD: "True" },
    { AGENT_NAME: "agent", TF_BUILD: "True" },
    { TF_BUILD: "true" },
    { TF_BUILD: "TRUE" },
    { TF_BUILD: "yes" },
    { AGENT_NAME: "agent", FORCE_COLOR: "0", TF_BUILD: "True" },
    { GITHUB_ACTIONS: "true", GITLAB_CI: "true" },
    { BUILDKITE: "true", GITLAB_CI: "true" },
    { BUILDKITE: "true", TF_BUILD: "True" },
    { GITHUB_ACTIONS: "true", GITLAB_CI: "true", TF_BUILD: "True" },
    { GITHUB_ACTIONS: "true", TERM: "xterm-256color" },
    { FORCE_COLOR: "1", GITLAB_CI: "true" },
    { FORCE_COLOR: "0", GITLAB_CI: "true" },
    { FORCE_COLOR: "", GITLAB_CI: "true" },
    { FORCE_COLOR: "abc", GITHUB_ACTIONS: "true" },
    { GITLAB_CI: "true", NO_COLOR: "1" },
    { GITLAB_CI: "true", TERM: "dumb" },
    { BUILDKITE: "true", TERM: "xterm-mono" },
    { TRAVIS: "true" },
    { DRONE: "true" },
    { GITEA_ACTIONS: "true" },
    { CI_NAME: "codeship" },
    { CI_NAME: "other" },
    { TERM: "xterm-mono" },
    // The Linux console draws no `✓` and no `—`: Node falls back to `√` and `-`.
    { TERM: "linux" },
    { FORCE_COLOR: "1", TERM: "linux" },
    { GITHUB_ACTIONS: "true", TERM: "linux" },
    { GITLAB_CI: "true", TERM: "linux" },
    { BUILDKITE: "true", TERM: "linux" },
    { TERM: "linux", TF_BUILD: "True" },
    { FORCE_COLOR: "" },
    { FORCE_COLOR: "abc" },
    // What a real runner sets besides the provider's marker.
    {
        ACTIONS_CACHE_URL: "http://127.0.0.1:1/",
        ACTIONS_ID_TOKEN_REQUEST_URL: "http://127.0.0.1:1/",
        ACTIONS_RUNTIME_TOKEN: "token",
        GITHUB_ACTIONS: "true",
        GITHUB_REF: "refs/heads/main",
        GITHUB_REPOSITORY: "owner/repo",
        GITHUB_SHA: "0123456789abcdef0123456789abcdef01234567",
        GITHUB_TOKEN: "token",
        GITHUB_WORKFLOW: "ci",
        RUNNER_OS: "Linux",
    },
    {
        CI_COMMIT_SHA: "0123456789abcdef0123456789abcdef01234567",
        CI_JOB_TOKEN: "token",
        CI_PIPELINE_SOURCE: "push",
        CI_PROJECT_PATH: "owner/repo",
        GITLAB_CI: "true",
    },
    { BUILDKITE: "true", BUILDKITE_BUILD_ID: "1", BUILDKITE_COMMIT: "0123456789abcdef0123456789abcdef01234567" },
    { AGENT_NAME: "agent", BUILD_SOURCEVERSION: "0123456789abcdef", SYSTEM_TEAMPROJECT: "p", TF_BUILD: "True" },
];

/**
 * The environments of a developer's shell, outside a CI runner: terminal programs, IDE terminals and the multiplexers.
 * pail's detection reads them only where `CI` is unset, so the cases outside CI run them.
 */
export const DEVELOPER_ENVIRONMENTS: Record<string, string>[] = [
    { TERM_PROGRAM: "Apple_Terminal" },
    { TERM_PROGRAM: "iTerm.app" },
    { TERM_PROGRAM: "iTerm.app", TERM_PROGRAM_VERSION: "3.4.1" },
    { TERM_PROGRAM: "iTerm.app", TERM_PROGRAM_VERSION: "2.9.1" },
    { TERM: "xterm-256color", TERM_PROGRAM: "vscode" },
    { COLORTERM: "truecolor", TERM_PROGRAM: "WezTerm" },
    { TERMINAL_EMULATOR: "JetBrains-JediTerm" },
    { TEAMCITY_VERSION: "2024.1.0" },
    { TEAMCITY_VERSION: "9.1.0" },
    { TEAMCITY_VERSION: "9.0.5" },
    { TEAMCITY_VERSION: "8.0.0" },
    { TERM: "xterm-kitty" },
    { TERM: "xterm-ghostty" },
    { TERM: "wezterm" },
    { TERM: "screen-256color" },
    { TERM: "tmux" },
    { TERM: "vt100" },
    { COLORTERM: "yes" },
    { COLORTERM: "truecolor", TERM: "xterm-256color" },
];

/** A subset for the slow suites (the secrets scan, the workflow generator): one of each kind. */
export const SHORT_COLOUR_ENVIRONMENTS: Record<string, string>[] = [
    { GITHUB_ACTIONS: "true" },
    { COLUMNS: "50", GITHUB_ACTIONS: "true" },
    { GITLAB_CI: "true" },
    { FORCE_COLOR: "0" },
    { FORCE_COLOR: "1" },
    { FORCE_COLOR: "3" },
    { GITHUB_ACTIONS: "true", NO_COLOR: "1" },
    { GITHUB_ACTIONS: "true", TERM: "dumb" },
    { TERM: "xterm-256color" },
    { TERM_PROGRAM: "vscode" },
];

/**
 * Environments the native path leaves to Node: the Node runtime warns on stderr, with its process id, when
 * `FORCE_COLOR` is set together with `NO_COLOR` or `NODE_DISABLE_COLORS`.
 */
export const DELEGATED_COLOUR_ENVIRONMENTS: Record<string, string>[] = [
    { FORCE_COLOR: "1", NO_COLOR: "1" },
    { FORCE_COLOR: "0", NO_COLOR: "" },
    { FORCE_COLOR: "1", NODE_DISABLE_COLORS: "1" },
];
