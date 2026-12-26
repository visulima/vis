// Which invocations skip the heap-tuning re-exec in `bin.ts`.
//
// `applyHeapTuning()` re-runs Node with `--max-old-space-size` (75% of RAM) and a larger
// semi-space, which is a full second Node boot (about 36 ms measured for `release status`; about
// 290 ms for `--version` in the cold-start profile under `__bench__/cli`). The bigger heap only
// matters to commands that hold a large in-process structure, such as an SBOM or an audit (`run` is
// the exception below). Deny-list, so any unlisted or new command defaults to tuned.
const HEAP_TUNING_SKIP = new Set(["", "--help", "--version", "-h", "-v", "__emit-config", "__post-command", "__render-failure", "completion", "dlx", "exec", "fmt", "x"]);

// The `vis release` subcommands that only read manifests, change files and the release config and
// print a plan: they hold the manifests of the workspace and one plan (about 150 MiB resident on a
// 1,000-package workspace, and each still ran with the old space capped at 256 MiB). `publish`,
// `version`, `ci check` and the rest of `release` stay tuned.
const READ_ONLY_RELEASE_COMMANDS = new Set(["check", "next-version", "plan", "status"]);

// A flag that makes one of those subcommands do more than read: `check --strict` diffs against the
// base branch and `plan --interactive` / `--write` walks and writes override change files. A short
// cluster containing `i` (`-i`, `-iw`) is the alias of `--interactive`. Matched loosely on purpose:
// a false match only means the command is tuned, as it was before.
const HEAVY_RELEASE_FLAG = /^(?:--(?:interactive|strict|write)(?:=|$)|-[A-Za-z]*i)/;

const isReadOnlyRelease = (args: ReadonlyArray<string>): boolean => {
    if (args[0] !== "release") {
        return false;
    }

    const isCiPlan = args[1] === "ci" && args[2] === "plan";

    if (!isCiPlan && !READ_ONLY_RELEASE_COMMANDS.has(args[1] ?? "")) {
        return false;
    }

    return !args.slice(isCiPlan ? 3 : 2).some((argument) => HEAVY_RELEASE_FLAG.test(argument));
};

// `run` keeps its task graph and cache index mostly in the native runner: measured on generated
// workspaces of 1,000 and 5,000 packages, `vis run` finished with the old space capped at 192 MiB
// (peak resident set about 170 and 220 MiB), and the larger heap changed neither time nor memory.
// The re-exec costs about 40 ms. So `run` skips it whenever Node's own limit is at least 512 MiB,
// 2.7 times what the 5,000-package workspace needed. A smaller limit (a tiny container) keeps it.
const RUN_MIN_HEAP_LIMIT_BYTES = 512 * 1024 * 1024;

/**
 * Whether `bin.ts` may skip `applyHeapTuning()` for this command line (`process.argv.slice(2)`).
 * `heapLimitBytes` is the old-space limit this process already runs with (V8's `heap_size_limit`);
 * left out, it is 0 and `run` keeps the re-exec.
 */
export const skipsHeapTuning = (args: ReadonlyArray<string>, heapLimitBytes = 0): boolean =>
    HEAP_TUNING_SKIP.has(args[0] ?? "")
    || args.includes("--help")
    || args.includes("-h")
    || isReadOnlyRelease(args)
    || (args[0] === "run" && heapLimitBytes >= RUN_MIN_HEAP_LIMIT_BYTES);
