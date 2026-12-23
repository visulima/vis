import { withEnhancedPath } from "@visulima/task-runner";
import { x } from "tinyexec";

import { splitCommandString } from "../../util/command-string";
import { ConfigError, TaskError } from "../errors";
import { TaskProcessGroups } from "./process-group";

/**
 * Splits a staged command into argv. An unterminated quote is a
 * `ConfigError`, so a typo in config fails fast instead of swallowing the
 * rest of the command.
 */
export const parseCommandString = (input: string): string[] => {
    try {
        return splitCommandString(input);
    } catch (error) {
        throw new ConfigError((error as Error).message);
    }
};

/** Characters `cmd.exe` treats as special; tinyexec (like cross-spawn) prefixes each with `^`. */
const CMD_META_CHARS = /([()\][%!^"`<>&|;, *?])/g;

/**
 * Room reserved on Windows for what wraps the arguments: `cmd.exe /d /s /c "` plus the closing quote. A full
 * `ComSpec` path is about 40 characters; the rest is slack.
 */
const WINDOWS_WRAPPER_RESERVE = 64;

/**
 * Platform-aware default for the maximum per-invocation command line length.
 *
 * Linux `execve()` caps `ARG_MAX` at ~128 KiB on most kernels; macOS sits at 256 KiB, so those keep 128 KiB.
 * On Windows the safe ceiling is the `cmd.exe` limit of 8,191 characters, not the 32,767 of `CreateProcess`,
 * because a `.cmd` shim (pnpm, npx, most `node_modules/.bin` tools) cannot be started without it, and `cmd.exe`
 * rejects a longer line with "The command line is too long". We leave about 190 characters of headroom.
 */
export const defaultMaxArgLength = (platform: NodeJS.Platform = process.platform): number => (platform === "win32" ? 8000 : 131_072);

const DEFAULT_MAX_ARG_LENGTH: number = defaultMaxArgLength();

/** `cmd.exe`-escapes `text` for a `node_modules/.bin/*.cmd` shim, which tinyexec escapes twice. */
const escapeMetaTwice = (text: string): string => text.replaceAll(CMD_META_CHARS, "^$1").replaceAll(CMD_META_CHARS, "^$1");

/**
 * One argument as tinyexec hands it to `cmd.exe`: backslashes before a quote (and at the end) doubled, the whole
 * argument wrapped in quotes, then every `cmd.exe` metacharacter — the wrapping quotes included — prefixed with `^`.
 * A `node_modules/.bin/*.cmd` shim re-parses its arguments, so tinyexec escapes those a second time; this always
 * assumes the second pass, which is the longest form and so never undercounts.
 */
export const escapeWindowsCmdArgument = (argument: string): string => {
    const escaped = argument.replaceAll(/(\\*)"/g, String.raw`$1$1\"`).replaceAll(/(\\*)$/g, "$1$1");

    return escapeMetaTwice(`"${escaped}"`);
};

/**
 * How many characters `argument` adds to the command line, including the separating space. On Windows that is the
 * escaped form (the platform counts UTF-16 code units, which is `String#length`); elsewhere it is the UTF-8 bytes.
 */
export const measureArgument = (argument: string, platform: NodeJS.Platform = process.platform): number =>
    (platform === "win32" ? escapeWindowsCmdArgument(argument).length + 1 : Buffer.byteLength(argument) + 1);

/**
 * Length of the part of the command line every chunk shares: the program, the fixed arguments and, on Windows,
 * the `cmd.exe /d /s /c "..."` wrapper.
 */
export const measurePrefix = (program: string, baseArguments: ReadonlyArray<string>, platform: NodeJS.Platform = process.platform): number => {
    const argumentsLength = baseArguments.reduce((total, argument) => total + measureArgument(argument, platform), 0);

    if (platform === "win32") {
        return WINDOWS_WRAPPER_RESERVE + escapeMetaTwice(program).length + argumentsLength;
    }

    return Buffer.byteLength(program) + argumentsLength;
};

/**
 * Splits `files` into chunks whose combined length (plus a shared fixed-prefix length) does not exceed
 * `maxArgLength`. Each file counts as the command line sees it (see {@link measureArgument}). Guarantees at
 * least one file per chunk so extremely long individual paths still make it through.
 */
export const chunkFiles = (
    files: ReadonlyArray<string>,
    fixedPrefixLength: number,
    maxArgLength: number,
    platform: NodeJS.Platform = process.platform,
): string[][] => {
    const chunks: string[][] = [];
    let current: string[] = [];
    let currentLength = fixedPrefixLength;
    const limit = maxArgLength <= 0 ? defaultMaxArgLength(platform) : maxArgLength;

    for (const file of files) {
        const fileLength = measureArgument(file, platform);

        if (current.length > 0 && currentLength + fileLength > limit) {
            chunks.push(current);
            current = [];
            currentLength = fixedPrefixLength;
        }

        current.push(file);
        currentLength += fileLength;
    }

    if (current.length > 0) {
        chunks.push(current);
    }

    return chunks;
};

export interface ExecCommandOptions {
    readonly cwd: string;
    readonly env?: Record<string, string>;

    /**
     * Where the task's process group is tracked, so the run can end it on any way out.
     * A private tracker is used when none is given, which only `signal` can then act on.
     */
    readonly groups?: TaskProcessGroups;

    /**
     * Signal delivered to the task's whole process group when `signal` fires. Defaults to
     * `SIGTERM` (graceful, `SIGKILL` follows after a grace period). Use `SIGKILL` for
     * fast-fail runs where graceful shutdown is not worth the wait.
     */
    readonly killSignal?: NodeJS.Signals;
    readonly maxArgLength?: number;
    /** Aborted when the caller cancels the run (e.g. another task failed without `continueOnError`). */
    readonly signal?: AbortSignal;
    /** Run once with the command as written, ignoring `files`. */
    readonly verbatim?: boolean;
}

export interface ExecCommandResult {
    readonly durationMs: number;
    readonly output: string;
}

/**
 * Runs a command once per file-chunk, concatenating stdout/stderr for
 * renderer consumption. Throws `TaskError` on the first failing chunk
 * or when the caller's `AbortSignal` fires mid-invocation.
 */
export const execCommand = async (command: string, files: ReadonlyArray<string>, options: ExecCommandOptions): Promise<ExecCommandResult> => {
    const argv = parseCommandString(command);

    if (argv.length === 0) {
        throw new TaskError(command, `Empty command for staged task.`);
    }

    const [program, ...baseArgs] = argv;

    if (program === undefined) {
        throw new TaskError(command, `Empty command for staged task.`);
    }

    const prefixLength = measurePrefix(program, baseArgs);
    // A verbatim command is one invocation: the file list is not argv for it.
    const chunks = options.verbatim === true ? [[]] : chunkFiles(files, prefixLength, options.maxArgLength ?? DEFAULT_MAX_ARG_LENGTH);
    const started = Date.now();
    const outputs: string[] = [];
    const groups = options.groups ?? new TaskProcessGroups();

    for (const chunk of chunks) {
        if (options.signal?.aborted === true) {
            throw new TaskError(command, "Task aborted by earlier failure.");
        }

        const proc = x(program, [...baseArgs, ...chunk], {
            nodeOptions: {
                cwd: options.cwd,
                // Its own process group (and session) on unix, so a cancel reaches the grandchildren too and
                // not only the direct child. Not on Windows: `detached` would open a console window per task,
                // and `taskkill /T` walks the tree there instead.
                ...(groups.usesProcessGroups ? { detached: true } : {}),
                // Pipe stdout/stderr so we can capture task output for the renderer, but forward `FORCE_COLOR=1`
                // unless the user has already set it — tools like eslint / prettier check isTTY, which is false
                // when piped, and drop ANSI styling without this hint. Matches lint-staged / nano-staged behavior.
                env: buildTaskEnv(options.env, options.cwd),
                stdio: ["ignore", "pipe", "pipe"],
            },
        });

        // The abort signal is handled here and not handed to tinyexec: its abort only reaches the direct child.
        const { pid } = proc;
        let aborted = false;
        const onAbort = (): void => {
            aborted = true;

            if (pid !== undefined) {
                // eslint-disable-next-line no-void -- the termination is awaited later through `groups.terminateAll`; it never rejects
                void groups.terminate(pid, options.killSignal ?? "SIGTERM");
            }
        };

        if (pid !== undefined) {
            groups.track(pid);
        }

        // `x()` spawns synchronously, so the signal cannot have fired since the check at the top of the loop.
        options.signal?.addEventListener("abort", onAbort, { once: true });

        let result: Awaited<typeof proc>;

        try {
            result = await proc;
        } finally {
            options.signal?.removeEventListener("abort", onAbort);

            if (pid !== undefined) {
                groups.settle(pid);
            }
        }

        const merged = [result.stdout, result.stderr].filter((s) => s.length > 0).join("\n");

        if (merged.length > 0) {
            outputs.push(merged);
        }

        // Treat signal termination and cancellation as failures even though tinyexec
        // reports `exitCode: undefined` when the child was killed by a signal. Without
        // this guard, a SIGTERM'd child under `signal` falls through as success.
        const signalCode = proc.process?.signalCode ?? null;

        if (aborted || signalCode !== null || result.exitCode === undefined) {
            const reason = aborted
                ? "Task aborted by earlier failure."
                : signalCode === null
                    ? merged.trim() || `Task exited without a numeric status code.`
                    : `Task killed by signal ${signalCode}.`;

            throw new TaskError(command, reason);
        }

        if (result.exitCode !== 0) {
            throw new TaskError(command, merged.trim() || `Exit code ${result.exitCode} from ${program}`);
        }
    }

    return { durationMs: Date.now() - started, output: outputs.join("\n") };
};

/**
 * Builds the environment for a task subprocess. Merges caller-supplied overrides on top of
 * `process.env`, and injects `FORCE_COLOR=1` when the parent stderr is a TTY so linters /
 * formatters don't silently strip color from their piped output.
 *
 * Also prepends the cwd's `node_modules/.bin` chain to PATH so bare binary names
 * (eslint, prettier, …) resolve when `vis staged` is invoked outside a `pnpm exec`
 * shell — matches lint-staged / nano-staged behaviour.
 */
const buildTaskEnv = (overrides: Record<string, string> | undefined, cwd: string): Record<string, string> => {
    const base = { ...process.env } as Record<string, string>;

    if (process.stderr.isTTY && base["FORCE_COLOR"] === undefined && base["NO_COLOR"] === undefined) {
        base["FORCE_COLOR"] = "1";
    }

    const merged = overrides ? { ...base, ...overrides } : base;

    return withEnhancedPath(merged, cwd);
};

export { DEFAULT_MAX_ARG_LENGTH };
