import { spawnSync } from "node:child_process";

/**
 * Runs a command with a pseudo-terminal as stdin (or as stdout) and the other streams piped. A terminal on stdin is the situation of
 * `cmd | cat` typed at a prompt, where Node outside CI asks to create a `vis.config.ts` when the workspace root has none; a terminal on
 * stdout is where Node writes the terminal title. Neither can be told apart from a hand-over without a real terminal, which `spawnSync`
 * cannot give a child, so the pty comes from `python3`.
 */
const SCRIPT = [
    "import json, os, pty, subprocess, sys",
    "options = json.loads(sys.argv[1])",
    "master, slave = pty.openpty()",
    "streams = {'stdin': slave if options['terminal'] == 'stdin' else subprocess.DEVNULL, 'stdout': slave if options['terminal'] == 'stdout' else subprocess.PIPE, 'stderr': subprocess.PIPE}",
    "done = subprocess.run(options['command'], cwd=options['cwd'], env=options['env'], timeout=60, **streams)",
    "print(json.dumps({'status': done.returncode, 'stdout': (done.stdout or b'').decode(), 'stderr': (done.stderr or b'').decode()}))",
].join("\n");

export const hasPython = spawnSync("python3", ["-c", "import pty"]).status === 0;

export interface TerminalStdinResult {
    status: number;
    stderr: string;
    stdout: string;
}

const run = (terminal: "stdin" | "stdout", command: string[], cwd: string, env: Record<string, string>): TerminalStdinResult => {
    const result = spawnSync("python3", ["-I", "-c", SCRIPT, JSON.stringify({ command, cwd, env, terminal })], { encoding: "utf8" });

    return JSON.parse(result.stdout) as TerminalStdinResult;
};

/** `command` with a pseudo-terminal as stdin; stdout and stderr are pipes. */
export const runWithTerminalStdin = (command: string[], cwd: string, env: Record<string, string>): TerminalStdinResult => run("stdin", command, cwd, env);

/** `command` with a pseudo-terminal as stdout (what `vis cache size | cat` is not); stdin is closed and stderr is a pipe. */
export const runWithTerminalStdout = (command: string[], cwd: string, env: Record<string, string>): TerminalStdinResult => run("stdout", command, cwd, env);
