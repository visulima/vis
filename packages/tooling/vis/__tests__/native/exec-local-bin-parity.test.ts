import { spawnSync } from "node:child_process";
import { randomUUID } from "node:crypto";
import { chmodSync, closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { resolveNativeBinary } from "../../bin/resolve-binary.mjs";
import execCommand from "../../src/commands/exec";
import { PARITY_DECLINE } from "./parity-decline";

/**
 * `vis exec &lt;bin>` for a command in `node_modules/.bin` exists twice: `runLocalExec` in Node
 * (`src/pm/pm-runner.ts`) and `run_local` in the native binary (`native/cli/src/exec.rs`). Each case gives the
 * two the same arguments, the same directory and the same environment. The command is a probe that writes its
 * arguments, working directory and complete environment to a log as JSON, prints one line on each stream and
 * ends as the case says; the log, the streams and the exit code must match. A case the native side must leave
 * to Node runs with `VIS_PARITY_DECLINE`, which ends a declined run with the silent exit 70.
 *
 * The environment is built from scratch: nothing is inherited, so a colour or CI variable of the runner cannot
 * decide which path answers. The probe's environment is compared in full, except for the variables the native
 * launcher contract adds on its own (`LAUNCHER_VARIABLES`) and the one macOS adds to a process that loads
 * CoreFoundation (`PLATFORM_VARIABLES`): they are named, not hidden.
 *
 * Needs the native `vis` binary, the built CLI (`dist/bin.js`) and the NAPI addon; skipped otherwise.
 */

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const binary = resolveNativeBinary(packageRoot);
const nodeEntry = join(packageRoot, "dist", "bin.js");
const addonPath = join(packageRoot, "index.js");
const { version } = JSON.parse(readFileSync(join(packageRoot, "package.json"), "utf8")) as { version: string };

/** `VIS_DECLINE_LOG` is the decline census's: CI sets it, and `decline-log-setup.ts` adds it to the environment of the binary only. */
const LAUNCHER_VARIABLES = ["VIS_DECLINE_LOG", "VIS_FALLBACK_ENTRY", "VIS_LAUNCHER", "VIS_NODE", "VIS_PARITY_DECLINE"];
const PLATFORM_VARIABLES = ["__CF_USER_TEXT_ENCODING"];

const addonLoads = (): boolean =>
    existsSync(addonPath) && spawnSync(process.execPath, ["--input-type=module", "-e", `await import(${JSON.stringify(pathToFileURL(addonPath).href)});`], { cwd: packageRoot }).status === 0;

const ready = Boolean(binary) && process.platform !== "win32" && existsSync(nodeEntry) && addonLoads();

/** A value that takes the variable out of the environment altogether. */
const UNSET = "\0unset";

let scratch = "";
let nativeBinary = "";
let counter = 0;

// The shebang names this Node, so the probe starts with an empty or missing `PATH` too.
const probeSource = (): string =>
    [
        `#!${process.execPath}`,
        'const { appendFileSync } = require("node:fs");',
        "const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !name.startsWith(\"PROBE_\")).toSorted(([a], [b]) => (a < b ? -1 : 1)));",
        "appendFileSync(process.env.PROBE_LOG, `${JSON.stringify({ argv: process.argv.slice(2), cwd: process.cwd(), env })}\\n`);",
        String.raw`process.stdout.write("OUT\n");`,
        String.raw`process.stderr.write("ERR\n");`,
        'if (process.env.PROBE_KILL) { process.kill(process.pid, "SIGKILL"); }',
        "process.exit(Number(process.env.PROBE_EXIT ?? 0));",
        "",
    ].join("\n");

interface Setup {
    bindir: string;
    cwd: string;
    home: string;
    root: string;
}

interface Layout {
    /** Where the run starts, below the project. */
    directory?: string;
    /** Files written below the project, relative to it. A `#!` file is executable unless `plain` names it. */
    files?: Record<string, string>;
    /** Symlinks, as `[path, target]` pairs relative to the project. */
    links?: [string, string][];
    /** Files of `files` that are written without the execute bit. */
    plain?: string[];
    /** `.bin` entries that are probes, by path relative to the project (`node_modules/.bin/probe`). */
    probes?: string[];
    /** Executables added to the bin directory on `PATH`. */
    stubs?: string[];
}

const project = (layout: Layout = {}): Setup => {
    const root = join(scratch, String(counter++));
    const base = join(root, "project");
    const bindir = join(root, "bin");
    const home = join(root, "home");
    const cwd = layout.directory === undefined ? base : join(base, layout.directory);

    for (const folder of [base, bindir, home, cwd]) {
        mkdirSync(folder, { recursive: true });
    }

    writeFileSync(join(base, "package.json"), "{}\n");

    for (const [name, content] of Object.entries(layout.files ?? {})) {
        mkdirSync(dirname(join(base, name)), { recursive: true });
        writeFileSync(join(base, name), content, { mode: content.startsWith("#!") && !(layout.plain ?? []).includes(name) ? 0o755 : 0o644 });
    }

    for (const name of layout.probes ?? ["node_modules/.bin/probe"]) {
        mkdirSync(dirname(join(base, name)), { recursive: true });
        writeFileSync(join(base, name), probeSource(), { mode: 0o755 });
    }

    for (const [path, target] of layout.links ?? []) {
        mkdirSync(dirname(join(base, path)), { recursive: true });
        symlinkSync(target, join(base, path));
    }

    // The native side hands what it declines to a Node that does not exist: the decline is told by exit 70.
    for (const name of layout.stubs ?? []) {
        writeFileSync(join(bindir, name), "#!/bin/sh\nexit 0\n");
        chmodSync(join(bindir, name), 0o755);
    }

    return { bindir, cwd, home, root };
};

/** The whole environment of a run: nothing is inherited. */
const environment = (setup: Setup, extra: Record<string, string> = {}): Record<string, string> => {
    return { CI: "1", HOME: setup.home, PATH: `${setup.bindir}:/usr/bin:/bin`, ...extra };
};

const withoutUnset = (env: Record<string, string>): Record<string, string> => Object.fromEntries(Object.entries(env).filter(([, value]) => value !== UNSET));

interface Run {
    /** What the probe logged, one object per run, without the variables of the launcher contract. */
    log: unknown[];
    status: number | null;
    stderr: string;
    stdout: string;
}

const readLog = (path: string): unknown[] =>
    (existsSync(path)
        ? readFileSync(path, "utf8")
            .split("\n")
            .filter(Boolean)
            .map((line) => {
                const entry = JSON.parse(line) as { env: Record<string, string> };
                const named = new Set([...LAUNCHER_VARIABLES, ...PLATFORM_VARIABLES]);

                return { ...entry, env: Object.fromEntries(Object.entries(entry.env).filter(([name]) => !named.has(name))) };
            })
        : []);

const capture = (command: string, args: string[], cwd: string, env: Record<string, string>): Run => {
    const name = randomUUID();
    const out = join(scratch, `${name}.out`);
    const err = join(scratch, `${name}.err`);
    const log = join(scratch, `${name}.log`);
    const outFd = openSync(out, "w");
    const errFd = openSync(err, "w");

    try {
        const { status } = spawnSync(command, args, { cwd, env: { ...env, PROBE_LOG: log }, stdio: ["ignore", outFd, errFd] });

        return { log: readLog(log), status, stderr: readFileSync(err, "utf8"), stdout: readFileSync(out, "utf8") };
    } finally {
        closeSync(outFd);
        closeSync(errFd);
    }
};

const runNode = (setup: Setup, args: string[], extra: Record<string, string> = {}): Run => capture(process.execPath, [nodeEntry, ...args], setup.cwd, withoutUnset(environment(setup, extra)));

const runNative = (setup: Setup, args: string[], extra: Record<string, string> = {}): Run =>
    capture(nativeBinary, args, setup.cwd, {
        ...withoutUnset(environment(setup, extra)),
        ...PARITY_DECLINE,
        VIS_FALLBACK_ENTRY: join(scratch, "no-such-entry.js"),
        VIS_NODE: join(setup.bindir, "node"),
        VIS_VERSION: version,
    });

interface ParityCase {
    args: string[];
    env?: Record<string, string>;
    label: string;
    layout?: Layout;
    /** The exit code both sides must end with. */
    status?: number;
}

/** Both sides run the same call in the same project; every byte they produce must match, and the probe must have run. */
const compare = (parity: ParityCase): { native: Run; node: Run } => {
    const setup = project(parity.layout);

    return { native: runNative(setup, parity.args, parity.env), node: runNode(setup, parity.args, parity.env) };
};

const PARITY_CASES: ParityCase[] = [
    { args: ["exec", "probe"], label: "exit code 0 and one line on each stream" },
    { args: ["exec", "probe"], env: { PROBE_EXIT: "3" }, label: "a non-zero exit code", status: 3 },
    { args: ["exec", "probe"], env: { PROBE_EXIT: "255" }, label: "exit code 255", status: 255 },
    { args: ["exec", "probe"], env: { PROBE_KILL: "1" }, label: "a child killed by a signal ends with 1", status: 1 },
    { args: ["exec", "probe", "a & b", "$HOME", "*", "'q'", '"d"', "`b`", "$(echo hi)", "a;b", "a|b", ">out"], label: "arguments with shell metacharacters stay whole" },
    { args: ["exec", "probe", "", " ", "a  b", "é ü", "a\tb", "a\nb", "\\"], label: "empty, blank, multi-space, unicode and control arguments" },
    { args: ["exec", "probe", "007", "1e3", "0x10", "true", "-1", "--1", "a=b", "@scope/pkg", "./rel", "/abs", "~"], label: "words that look like numbers, flags or paths" },
    { args: ["exec", "probe", "--fix", "-p", "--max-warnings=0", "--ext", ".ts,.tsx", "--no-cache", "-x", "--noEmit", "--camelCase"], label: "tool options pass through" },
    { args: ["exec", "--", "probe", "--fix", "src/**/*.ts"], label: "a command after the separator" },
    { args: ["exec", "probe", "--frobnicate", "src", "-x", "--y=1"], label: "an option the command does not know after the command is the tool's" },
    { args: ["exec", "--", "probe", "--frobnicate"], label: "an unknown option after a command that follows the separator" },
    { args: ["exec", "--runtime=deno", "probe"], label: "a runtime Node would reject is not looked at for a local command" },
    { args: ["exec", "--runtime=bun", "probe", "a"], label: "the bun runtime is not looked at either" },
    {
        args: ["exec", "probe"],
        label: "a directory below the project finds the bin of an ancestor",
        layout: { directory: "packages/a/src" },
    },
    {
        args: ["exec", "probe"],
        label: "the nearest bin shadows the one above it",
        layout: { directory: "packages/a", probes: ["node_modules/.bin/probe", "packages/a/node_modules/.bin/probe"] },
    },
    {
        args: ["exec", "probe"],
        label: "a bin that is a symlink",
        layout: { links: [["node_modules/.bin/probe", "../probe-package/cli"]], probes: ["node_modules/probe-package/cli"] },
    },
    { args: ["exec", "probe", "x"], env: { CI: UNSET }, label: "no CI variable" },
    { args: ["exec", "probe"], env: { FORCE_COLOR: "1" }, label: "FORCE_COLOR" },
    { args: ["exec", "probe"], env: { NO_COLOR: "1" }, label: "NO_COLOR" },
    { args: ["exec", "probe"], env: { FORCE_COLOR: "1", NO_COLOR: "1" }, label: "FORCE_COLOR with NO_COLOR" },
    { args: ["exec", "probe"], env: { NODE_ENV: "production", TERM: "xterm-256color" }, label: "NODE_ENV and TERM" },
    { args: ["exec", "probe"], env: { PATH: UNSET }, label: "no PATH leaves only the bin chain" },
    { args: ["exec", "probe"], env: { PATH: "" }, label: "an empty PATH leaves only the bin chain" },
    { args: ["exec", "probe"], env: { PATH: "/usr/bin:/bin:" }, label: "a PATH that ends with a separator" },
    { args: ["exec", "probe"], env: { VIS_INSTALLER: "npm" }, label: "VIS_INSTALLER is not looked at" },
    { args: ["exec", "probe"], env: { VIS_RUNTIME: "deno" }, label: "VIS_RUNTIME is not looked at" },
    { args: ["exec", "probe"], label: "aube on PATH is not looked at", layout: { stubs: ["aube"] } },
    {
        args: ["exec", "probe"],
        label: "a pinned package manager with corepack on PATH is not looked at",
        layout: { files: { "package.json": '{"packageManager":"pnpm@9.0.0"}\n' }, stubs: ["corepack"] },
    },
    {
        args: ["exec", "probe", "a"],
        label: "a project with a pnpm workspace and lockfile",
        layout: { files: { "pnpm-lock.yaml": "lockfileVersion: 9\n", "pnpm-workspace.yaml": "packages:\n  - packages/*\n" } },
    },
    {
        args: ["exec", "probe"],
        label: "a working directory 70 levels deep: the chain stops at 64 directories",
        layout: {
            directory: Array.from({ length: 70 }, (_, level) => `d${String(level)}`).join("/"),
            probes: [`${Array.from({ length: 70 }, (_, level) => `d${String(level)}`).join("/")}/node_modules/.bin/probe`],
        },
    },
];

/** Shapes that stay with Node, each with the reason in the label. */
const DELEGATED_CASES: { args: string[]; env?: Record<string, string>; label: string; layout?: Layout }[] = [
    { args: ["exec", "--frobnicate", "probe"], label: "an option the command does not know before the command" },
    { args: ["exec", "--recursiv", "probe"], label: "a misspelt option before the command" },
    { args: ["exec", "-F", "probe"], label: "-F, which takes the command too" },
    { args: ["exec", "--filter=a", "probe"], label: "--filter=a, which goes on taking words" },
    { args: ["exec", "-v", "probe"], label: "-v before the command" },
    { args: ["exec", "--no-color", "probe"], label: "--no-color before the command" },
    { args: ["exec", "probe", "-v"], label: "-v after the command" },
    { args: ["exec", "probe", "-q"], label: "-q after the command" },
    { args: ["exec", "probe", "-rc"], label: "a cluster of short options" },
    { args: ["exec", "probe", "--verbose"], label: "--verbose after the command" },
    { args: ["exec", "probe", "--quiet"], label: "--quiet after the command" },
    { args: ["exec", "probe", "--debug"], label: "--debug after the command" },
    { args: ["exec", "probe", "--no-color"], label: "--no-color after the command" },
    { args: ["exec", "probe", "--color"], label: "--color after the command" },
    { args: ["exec", "probe", "--runtime=bun"], label: "--runtime after the command" },
    { args: ["exec", "probe", "--filter=a"], label: "--filter after the command" },
    { args: ["exec", "probe", "--shell-mode"], label: "--shell-mode after the command" },
    { args: ["exec", "probe", "--env-file=x"], label: "--env-file after the command" },
    { args: ["exec", "probe", "--", "x"], label: "a separator after the command" },
    { args: ["exec", "--", "probe", "-v"], label: "-v after a leading separator" },
    { args: ["exec", "probe"], env: { DEBUG: "1" }, label: "DEBUG" },
    { args: ["exec", "probe"], env: { CEREBRO_OUTPUT_LEVEL: "16" }, label: "CEREBRO_OUTPUT_LEVEL" },
    { args: ["exec", "probe"], env: { Path: "/usr/bin" }, label: "a Path variable" },
    { args: ["exec", "tool"], label: "a bin without the execute bit", layout: { files: { "node_modules/.bin/tool": "#!/bin/sh\nexit 0\n" }, plain: ["node_modules/.bin/tool"], probes: [] } },
    { args: ["exec", "tool"], label: "a bin without an interpreter line", layout: { files: { "node_modules/.bin/tool": "echo hi\n" }, probes: [] } },
    { args: ["exec", "tool"], label: "a bin whose interpreter is missing", layout: { files: { "node_modules/.bin/tool": "#!/nonexistent/interpreter\n" }, probes: [] } },
    { args: ["exec", "tool"], label: "a directory in .bin", layout: { files: { "node_modules/.bin/tool/file": "x" }, probes: [] } },
];

/** Calls that target more than one package or a shell: Node gives them to the package manager, never to the local bin. */
const PACKAGE_MANAGER_CASES: { args: string[]; label: string }[] = [
    { args: ["exec", "-r", "probe"], label: "a recursive run" },
    { args: ["exec", "-w", "probe"], label: "a workspace-root run" },
    { args: ["exec", "-c", "probe"], label: "shell mode" },
    { args: ["exec", "--parallel", "probe"], label: "a parallel run" },
    { args: ["exec", "--reverse", "probe"], label: "a reversed run" },
    { args: ["exec", "--filter=a", "probe"], label: "a filter" },
];

describe.skipIf(!ready)("vis exec <local bin>: native vs Node", () => {
    beforeAll(() => {
        if (!ready) {
            return;
        }

        scratch = realpathSync(mkdtempSync(join(tmpdir(), "vis-exec-local-parity-")));
        nativeBinary = join(scratch, "vis");

        // A binary inside the package reads its own location and delegates to `dist/bin.js` itself, which would
        // make a delegation look like a native answer; a copy outside it keeps the decline signal in charge.
        writeFileSync(nativeBinary, readFileSync(binary as string), { mode: 0o755 });
    });

    afterAll(() => {
        if (scratch !== "") {
            rmSync(scratch, { force: true, recursive: true });
        }
    });

    it.each(PARITY_CASES.map((parity) => [parity.label, parity] as const))("answers natively, byte for byte as Node does: %s", (_label, parity) => {
        expect.assertions(8);

        const { native, node } = compare(parity);

        // The probe ran once on each side, so the comparison is of a real run.
        expect(node.log).toHaveLength(1);
        expect(native.log).toHaveLength(1);
        expect(native.status).not.toBe(70);
        expect(native.log).toStrictEqual(node.log);
        expect(native.stdout).toBe(node.stdout);
        expect(native.stderr).toBe(node.stderr);
        expect(native.status).toBe(node.status);
        expect(native.status).toBe(parity.status ?? 0);
    });

    it.each(DELEGATED_CASES.map((delegated) => [delegated.label, delegated] as const))("leaves the run to Node: %s", (_label, delegated) => {
        expect.assertions(2);

        const setup = project(delegated.layout);
        const native = runNative(setup, delegated.args, delegated.env);

        // 70 is the silent hand-over of `VIS_PARITY_DECLINE`; the probe never ran.
        expect(native.status).toBe(70);
        expect(native.log).toHaveLength(0);
    });

    it.each(PACKAGE_MANAGER_CASES.map((manager) => [manager.label, manager] as const))("never starts the local bin itself: %s", (_label, manager) => {
        expect.assertions(1);

        const setup = project({ stubs: ["pnpm"] });

        // Whatever the package manager stub does with the call, the probe in `.bin` is not started by vis.
        expect(runNative(setup, manager.args).log).toHaveLength(0);
    });

    it("a bin that is missing is not a local run: the package manager gets the command, as in Node", () => {
        expect.assertions(3);

        const setup = project({ probes: [], stubs: ["pnpm"] });
        const native = runNative(setup, ["exec", "missing-bin", "a"]);
        const node = runNode(setup, ["exec", "missing-bin", "a"]);

        expect(native.status).not.toBe(70);
        expect(native.status).toBe(node.status);
        expect(native.stderr).toBe(node.stderr);
    });

    it("a broken symlink in .bin is not a local bin", () => {
        expect.assertions(2);

        const setup = project({ links: [["node_modules/.bin/probe", "../nowhere"]], probes: [], stubs: ["pnpm"] });
        const native = runNative(setup, ["exec", "probe"]);
        const node = runNode(setup, ["exec", "probe"]);

        expect(native.status).not.toBe(70);
        expect(native.status).toBe(node.status);
    });

    it("every option of the exec command, and its negated form, is one the native path hands to Node when it follows a local command", () => {
        expect.assertions(1);

        const names = Object.keys((execCommand as unknown as { options: Record<string, unknown> }).options);
        const handedToNode = names.filter((name) => {
            const setup = project();

            // Cerebro folds `--no-<name>` into every boolean option, so the negated word is read as well.
            return ["", "no-"].every((prefix) => runNative(setup, ["exec", "probe", `--${prefix}${name}`]).status === 70);
        });

        // A new option must be added to `OPTIONS_NODE_READS` in `native/cli/src/exec.rs`.
        expect(handedToNode).toStrictEqual(names);
    });
});
