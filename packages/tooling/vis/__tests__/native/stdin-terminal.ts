import { spawnSync } from "node:child_process";

/**
 * Runs a command with a pseudo-terminal as stdin and both output streams piped: the situation of `cmd | cat` typed at a prompt,
 * where Node outside CI asks to create a `vis.config.ts` when the workspace root has none. Node's prompt and the binary's hand-over
 * to it can only be told apart from a terminal on stdin, which `spawnSync` cannot give a child, so the pty comes from `python3`.
 */
const SCRIPT = [
    "import json, os, pty, subprocess, sys",
    "options = json.loads(sys.argv[1])",
    "master, slave = pty.openpty()",
    "done = subprocess.run(options['command'], cwd=options['cwd'], env=options['env'], stdin=slave, capture_output=True, timeout=60)",
    "print(json.dumps({'status': done.returncode, 'stdout': done.stdout.decode(), 'stderr': done.stderr.decode()}))",
].join("\n");

export const hasPython = spawnSync("python3", ["-c", "import pty"]).status === 0;

export interface TerminalStdinResult {
    status: number;
    stderr: string;
    stdout: string;
}

export const runWithTerminalStdin = (command: string[], cwd: string, env: Record<string, string>): TerminalStdinResult => {
    const result = spawnSync("python3", ["-I", "-c", SCRIPT, JSON.stringify({ command, cwd, env })], { encoding: "utf8" });

    return JSON.parse(result.stdout) as TerminalStdinResult;
};
