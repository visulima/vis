/**
 * Public types for the in-house staged-files workflow that replaces
 * the `lint-staged` peer dependency. The surface mirrors lint-staged's
 * so existing configs and the `vis staged` command contract survive.
 */

/** Status of a single task or pattern in the runner lifecycle. */
export type TaskStatus = "failed" | "pending" | "running" | "skipped" | "success";

/**
 * Custom task form — `{ title, task }` — analogous to lint-staged's
 * listr-style task objects. `task` receives the matched absolute paths
 * and returns a promise that resolves on success or rejects on failure.
 */
export interface CustomTask {
    readonly task: (files: string[]) => unknown;
    readonly title: string;
}

/**
 * How a command task touches its matched files. It orders patterns that run side by side
 * and match the same file, and only ever in declaration order: a pattern waits for an
 * earlier one when they share a file and at least one of them writes it. Two readers never
 * wait for each other, and a command with no `access` is neither waited on nor waits.
 */
export type CommandAccess = "read" | "write";

/**
 * Object form of a command task. Unlike a bare command string it carries
 * execution options:
 *
 * - `perPackage` runs the command once per workspace package that owns the
 *   matched files, with `cwd` set to that package's directory and file paths
 *   made relative to it. Use it for tools that resolve their config or
 *   plugins from the nearest `package.json` — e.g. eslint with a
 *   cwd-sensitive shareable config. Files that sit under no workspace
 *   package fall back to a single run from the workspace root.
 * - `cwd` pins the command to a fixed directory (relative to the workspace
 *   root, or absolute) and passes the matched files as absolute paths so
 *   they resolve regardless of where the command runs. Ignored when
 *   `perPackage` is set — that derives the cwd per package instead.
 * - `dependsOn: ["^build"]` runs `build` for the dependencies of every
 *   workspace package that owns a matched file, before any staged command
 *   starts. Type-aware linters read workspace imports from each
 *   dependency's built declarations, so an unbuilt dependency turns its
 *   types into `any`. Entries share one `vis run … --if-present` call per
 *   target, run before anything else: a build running beside another
 *   build, or beside a lint, would race a tool that cleans `dist/` on start.
 * - `access` declares what the command does to its matched files, so concurrent
 *   patterns that touch the same file keep a safe order (see {@link CommandAccess}).
 *   Left out, the command is unclassified and never waits or is waited on.
 *
 * A command task is distinguished from {@link CustomTask} by carrying a
 * `command` string and no `task` function.
 */
export interface CommandTask {
    /** `"write"` for a formatter or fixer that rewrites its files, `"read"` for one that only reads them. */
    readonly access?: CommandAccess;
    readonly command: string;
    readonly cwd?: string;
    /** Dependency targets such as `"^build"`; only the `^` form is supported. */
    readonly dependsOn?: ReadonlyArray<string>;
    readonly perPackage?: boolean;
}

/**
 * A task value as authored by the user. Command strings are split into
 * argv and invoked with the matched file paths appended. `{ command, … }`
 * objects do the same with per-task execution options (cwd / perPackage).
 * Arrays run serially. Functions receive the matched paths and return
 * further task values (possibly async). `{ title, task }` objects run
 * `task` directly with no argv construction.
 */
export type StagedTask = CommandTask | CustomTask | StagedTaskFunction | string | ReadonlyArray<CommandTask | CustomTask | StagedTaskFunction | string>;

export type StagedTaskFunction = (files: string[]) => Promise<StagedTaskResult> | StagedTaskResult;

export type StagedTaskResult = CommandTask | CustomTask | string | ReadonlyArray<CommandTask | CustomTask | string>;

/**
 * Config object mapping glob patterns (basename or path-style) to tasks.
 * A top-level function form lets the user generate the entire config
 * from the staged file list.
 */
export type StagedConfig = Readonly<Record<string, StagedTask>> | StagedConfigFunction;

export type StagedConfigFunction = (files: string[]) => Promise<Record<string, StagedTask>> | Record<string, StagedTask>;

/** Options accepted by `runStaged`. Mirrors the lint-staged CLI surface. */
export interface RunOptions {
    /** Allow empty commits when tasks revert every staged change. */
    readonly allowEmpty?: boolean;

    /**
     * When a task writes *new* files that sit outside the originally-staged
     * set, automatically stage them too. Defaults to `false` — only tasks
     * explicitly called out to produce new artefacts should set this (e.g.
     * codegen, lockfile regeneration). Closes nano-staged #43.
     */
    readonly autoStage?: boolean;
    /** Concurrency: `true` (unbounded), `false` (serial), or a positive integer. */
    readonly concurrent?: boolean | number;
    /** Inline staged config — the single source of truth at runtime. Supplied by `vis staged` from `vis.config.ts`. */
    readonly config?: StagedConfig;
    /** Run all tasks to completion even if one fails. */
    readonly continueOnError?: boolean;
    /** Working directory used for git and task execution. */
    readonly cwd?: string;
    /** Enable debug logging and force the plain renderer. */
    readonly debug?: boolean;
    /** Override the default `--staged` diff scope with an arbitrary git range. Implies `--no-stash`. */
    readonly diff?: string;
    /** Override the default `--diff-filter=ACMR`. */
    readonly diffFilter?: string;
    /** Exit with a non-zero status if tasks modified tracked files. Implies `--no-revert`. */
    readonly failOnChanges?: boolean;

    /**
     * Hide every unstaged change *and* every untracked file before running
     * tasks. Useful for tools like Knip that inspect the whole worktree.
     * Backed by a `git stash --include-untracked` so restore is automatic.
     */
    readonly hideAll?: boolean;
    /** Hide unstaged edits on partially-staged files (default: `true`). Set `false` to disable. */
    readonly hidePartiallyStaged?: boolean;
    /** Hide unstaged changes on every tracked file, not only partially-staged ones. */
    readonly hideUnstaged?: boolean;

    /**
     * Glob patterns for files to exclude from every task. Applied to the
     * staged file list before pattern matching, so an `ignore` hit drops
     * a file from *all* tasks regardless of which globs would otherwise
     * have picked it up. Closes lint-staged issue #1722.
     */
    readonly ignore?: ReadonlyArray<string>;

    /**
     * Signal used to kill in-flight task subprocesses when the run is
     * cancelled (another task failed without `continueOnError`, or the
     * user hit Ctrl+C). Defaults to `SIGTERM`, which lets well-behaved
     * tools flush before exiting. Use `SIGKILL` for fast-fail runs
     * where graceful shutdown is not worth the wait.
     * @default "SIGTERM"
     */
    readonly killSignal?: NodeJS.Signals;

    /**
     * Cap on the combined command line length per command invocation; larger file lists run the command
     * several times. Defaults to 131,072 on Linux and macOS, and to 8,000 characters on Windows, where
     * `.cmd` shims run through `cmd.exe` (limit 8,191). Windows counts each path as `cmd.exe` receives it:
     * quoted, with special characters escaped, and with the `cmd.exe /d /s /c` wrapper added.
     */
    readonly maxArgLength?: number;
    /** Suppress progress output entirely. */
    readonly quiet?: boolean;
    /** Pass matched paths to tasks relative to `cwd` instead of absolute. */
    readonly relative?: boolean;
    /** Revert the working tree from the backup stash when a task fails. */
    readonly revert?: boolean;
    /** Take a backup stash before running tasks (default: `true`). Set `false` to disable. */
    readonly stash?: boolean;
    /** Show task stdout/stderr on success, not only on failure. */
    readonly verbose?: boolean;
}

/** A runtime descriptor for a single command belonging to a pattern. */
export interface CommandDescriptor {
    /** What the command does to which files; absent for a command with no declared `access`. */
    readonly access?: { readonly files: ReadonlyArray<string>; readonly mode: CommandAccess };
    /** Resolved command template; absent for custom tasks. */
    readonly command?: string;
    /** Working directory override for this command; falls back to the run-level cwd when absent. Set by per-package fan-out and fixed-cwd command tasks. */
    readonly cwd?: string;
    /** Matched files (absolute or relative, per `relative` option). */
    readonly files: ReadonlyArray<string>;
    /** A stable id for renderer lookups. */
    readonly id: string;
    /** Custom task callback; only set when `source === "custom"`. */
    readonly run?: (files: string[]) => unknown;
    readonly source: "custom" | "function" | "string";
    readonly title: string;

    /**
     * Run the command exactly as returned, once, with no matched files appended.
     * Set for command strings a task function returned, since the function has
     * already decided which files go where.
     */
    readonly verbatim?: boolean;
}

/** A runtime descriptor for a glob pattern and its resolved commands. */
export interface PatternDescriptor {
    readonly commands: ReadonlyArray<CommandDescriptor>;
    readonly files: ReadonlyArray<string>;
    readonly id: string;
    readonly pattern: string;

    /**
     * Runs to completion, in order, before every other pattern starts; a
     * failure skips the rest. Set on the `dependsOn` builds, which
     * `buildTaskGraph` always puts first.
     */
    readonly prerequisite?: boolean;
    readonly title: string;
}

/** Events emitted by the runner and consumed by a renderer. */
export interface RunnerEvents {
    commandEnd: {
        readonly commandId: string;
        readonly durationMs: number;
        readonly error?: Error;
        readonly output?: string;
        readonly patternId: string;
        readonly status: TaskStatus;
    };
    commandStart: { readonly commandId: string; readonly patternId: string };
    error: { readonly error?: Error; readonly message: string };
    info: { readonly message: string };
    patternEnd: { readonly patternId: string; readonly status: TaskStatus };
    patternStart: { readonly patternId: string };
    start: { readonly patterns: ReadonlyArray<PatternDescriptor> };
    warn: { readonly message: string };
}

/** Abstract renderer contract — plain and Ink implementations conform. */
export interface Renderer {
    commandEnd: (payload: RunnerEvents["commandEnd"]) => void;
    commandStart: (payload: RunnerEvents["commandStart"]) => void;
    error: (payload: RunnerEvents["error"]) => void;
    info: (payload: RunnerEvents["info"]) => void;
    patternEnd: (payload: RunnerEvents["patternEnd"]) => void;
    patternStart: (payload: RunnerEvents["patternStart"]) => void;
    start: (payload: RunnerEvents["start"]) => void;
    stop: () => Promise<void> | void;
    warn: (payload: RunnerEvents["warn"]) => void;
}

/** Outcome of a `runStaged` invocation. */
export interface RunResult {
    readonly failedCommands: ReadonlyArray<string>;
    readonly ranTasks: boolean;
    readonly success: boolean;
}
