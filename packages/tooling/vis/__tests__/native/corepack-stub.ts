/**
 * A stand-in `corepack` for the parity suites that compare the native binary with the Node CLI. It writes what the child
 * it was started as received: its arguments, its working directory and its whole environment, sorted. The suites compare
 * that text between the two sides byte for byte, so the environment is as much part of the contract as the arguments.
 *
 * What the launcher and the shell add to a child is not part of what the run hands the package manager, so it is left out
 * of the dump: the variables the native launcher keeps for its own hand-over, the decline census's log and debug switch (set on the binary's
 * side only), the log file a suite hands each side (a different path on each), what `sh` itself exports, and `__CF_USER_TEXT_ENCODING`, which macOS adds to the environment of any Node
 * process at start-up (a login shell has it already, so a real run hands it to both sides alike).
 */

/** The variables left out of the dump. */
const NOT_DUMPED = [
    "OLDPWD",
    "PWD",
    "SHLVL",
    "STUB_LOG",
    "VIS_DEBUG_DECLINE",
    "VIS_DECLINE_LOG",
    "VIS_FALLBACK_ENTRY",
    "VIS_LAUNCHER",
    "VIS_NODE",
    "VIS_PARITY_DECLINE",
    "VIS_VERSION",
    "__CF_USER_TEXT_ENCODING",
    "_",
];

/**
 * The stub's source. `sink` is where the dump goes: `"stdout"` for a suite that compares the output of the run, or
 * `"log"` for one whose package-manager stubs append to the file `$STUB_LOG`. The knobs are the same as the other stubs':
 * `STUB_STDERR`, `STUB_STDOUT` and `STUB_EXIT`.
 */
const corepackStubSource = (sink: "log" | "stdout"): string => {
    const target = sink === "log" ? ' >> "$STUB_LOG"' : "";

    return [
        "#!/bin/sh",
        "{",
        '  echo "corepack:$*"',
        '  echo "cwd:$(pwd -P)"',
        `  env | grep -Ev '^(${NOT_DUMPED.join("|")})=' | sort`,
        `}${target}`,
        'if [ -n "$STUB_STDERR" ]; then echo "$STUB_STDERR" >&2; fi',
        'if [ -n "$STUB_STDOUT" ]; then echo "$STUB_STDOUT"; fi',
        'exit "${STUB_EXIT:-0}"',
        "",
    ].join("\n");
};

/**
 * A stand-in package manager (`pnpm`, `npm`, ...) for the suites whose command starts one and carries on after it: the
 * same dump as the `corepack` stub (arguments, working directory, sorted environment) appended to `$STUB_LOG`, and knobs
 * for what the manager does next. `STUB_WRITE_PACKAGE` replaces `package.json` (a manager edits it), `STUB_FLOOD` prints
 * two MiB on stdout, `STUB_STDERR_PRINTF` prints a `printf` format on stderr (for bytes that are not UTF-8),
 * `STUB_RUN` is shell text the stub evaluates (a process left in the background, a directory replaced by a file),
 * `STUB_STDERR` and `STUB_STDOUT` print a line, and `STUB_EXIT` is the exit status.
 */
const packageManagerStubSource = (name: string): string =>
    [
        "#!/bin/sh",
        "{",
        `  echo "${name}:$*"`,
        '  echo "cwd:$(pwd -P)"',
        `  env | grep -Ev '^(${NOT_DUMPED.join("|")})=' | sort`,
        '} >> "$STUB_LOG"',
        'if [ -n "$STUB_WRITE_PACKAGE" ]; then printf \'%s\' "$STUB_WRITE_PACKAGE" > package.json; fi',
        'if [ -n "$STUB_RUN" ]; then eval "$STUB_RUN"; fi',
        'if [ -n "$STUB_FLOOD" ]; then yes x | head -c 2097152; fi',
        'if [ -n "$STUB_STDERR_PRINTF" ]; then printf "$STUB_STDERR_PRINTF" >&2; fi',
        'if [ -n "$STUB_STDERR" ]; then echo "$STUB_STDERR" >&2; fi',
        'if [ -n "$STUB_STDOUT" ]; then echo "$STUB_STDOUT"; fi',
        'exit "${STUB_EXIT:-0}"',
        "",
    ].join("\n");

export { corepackStubSource, packageManagerStubSource };
