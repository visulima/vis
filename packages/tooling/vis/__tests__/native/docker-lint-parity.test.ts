import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { COLOUR_ENVIRONMENTS } from "./colour-environments";
import type { Files, Result } from "./workspace-parity-harness";
import { binary, Harness, nodeEntry } from "./workspace-parity-harness";

/**
 * `vis docker lint` exists twice: the Node handler (`src/commands/docker/lint.ts`, with `src/util/hadolint`) and the native path
 * (`native/cli/src/docker_lint.rs`). Neither passes the output of `hadolint` through: both run
 * `hadolint --format json --no-fail FILE` with stdin ignored and both streams piped, parse the JSON array and print a report of
 * their own. So `hadolint` here is a stub on `PATH` that logs how it was started (arguments, working directory, the kind of stdin,
 * the environment variables that matter) into the tree being compared, then prints what the case asks for, so every run is compared
 * on stdout, stderr, the exit status AND the files left behind, the stub's log among them.
 *
 * - "answered natively": the binary must answer itself (no `VIS_FALLBACK_ENTRY`: a hand-over exits 70) and equal Node.
 * - "handed to Node before hadolint starts": the declined run prints nothing, leaves the tree as it was (no log: the stub never ran),
 *   and the delegated run equals Node.
 * - "handed to Node after hadolint ran": what the stub printed is output Node reports with an error whose stack names its bundle, or
 *   a finding the binary does not render byte for byte. The declined run prints nothing; the stub has run once for it, and once more
 *   for Node's own run, which then equals a plain Node run.
 *
 * The case where an assertion must fail without the change: without the `docker lint` row of `route.rs`, every "answered
 * natively" case exits 70.
 */

const scratch = mkdtempSync(join(tmpdir(), "vis-docker-lint-parity-"));
const stubDirectory = join(scratch, "stub");
const harness = new Harness(["docker", "lint"]);

/** What the stub does is chosen by `STUB_*` variables; every start is logged to `STUB_LOG` first. */
const STUB = `#!/bin/sh
log="\${STUB_LOG:-/dev/null}"
if [ -p /dev/fd/0 ]; then stdin=pipe; elif [ -c /dev/fd/0 ]; then stdin=char; else stdin=other; fi
{
  echo "argv0=$0"
  for argument in "$@"; do echo "arg=$argument"; done
  echo "cwd=$(pwd)"
  echo "stdin=$stdin"
  # The whole environment, but what the shell adds, what the cases steer the stub with, what only the binary's own start sets, and the decline census's log (CI sets it for the binary only).
  env | grep -v -e '^PWD=' -e '^OLDPWD=' -e '^SHLVL=' -e '^_=' -e '^STUB_' -e '^VIS_DECLINE_LOG=' -e '^VIS_LAUNCHER=' | sort | sed 's/^/env=/'
  echo "---"
} >> "$log"
for last; do :; done
[ -n "$STUB_ERRTXT" ] && printf '%s' "$STUB_ERRTXT" >&2
[ -n "$STUB_OUT" ] && printf '%s' "$STUB_OUT" | LC_ALL=C sed "s#@FILE@#$last#g"
[ -n "$STUB_SIGNAL" ] && kill -"$STUB_SIGNAL" $$
exit "\${STUB_EXIT:-0}"
`;

const DOCKERFILE = "FROM node\nRUN apt-get install x\nCOPY . .\n";

const finding = (overrides: Record<string, unknown> = {}): Record<string, unknown> => {
    return { code: "DL3006", column: 1, file: "@FILE@", level: "warning", line: 1, message: "Always tag the version of an image explicitly", ...overrides };
};

const out = (findings: unknown[]): string => JSON.stringify(findings);

/** What the stub prints and how it ends; `stub` is part of the environment of both sides. */
interface Stub {
    errtext?: string;
    exit?: number;
    out?: string;
    signal?: string;
}

const stubEnvironment = (stub: Stub, root: string, extra: Record<string, string> = {}): Record<string, string> => {
    return {
        PATH: `${stubDirectory}:${process.env["PATH"] ?? ""}`,
        STUB_ERRTXT: stub.errtext ?? "",
        STUB_EXIT: String(stub.exit ?? 0),
        STUB_LOG: join(root, ".stub.log"),
        STUB_OUT: stub.out ?? "",
        STUB_SIGNAL: stub.signal ?? "",
        // The binary hands a run over when it has no version to pass on, as the launcher always gives it one.
        VIS_VERSION: "8.0.0-test",
        // On macOS the Node runtime rewrites this variable unless it names the user, and the binary leaves such a run to Node.
        ...(process.platform === "darwin" ? { __CF_USER_TEXT_ENCODING: `0x${(process.getuid?.() ?? 0).toString(16).toUpperCase()}:0x0:0x3` } : {}),
        ...extra,
    };
};

const workspace = (files: Files = {}): Files => {
    return {
        // A case that makes `Dockerfile` a directory brings its own.
        ...(Object.keys(files).some((name) => name.startsWith("Dockerfile/")) ? {} : { Dockerfile: DOCKERFILE }),
        "package.json": '{"name":"root","private":true}\n',
        "packages/app/package.json": '{"name":"app"}\n',
        "pnpm-lock.yaml": "lockfileVersion: 9\n",
        "pnpm-workspace.yaml": 'packages:\n  - "packages/*"\n',
        ...files,
    };
};

/**
 * What Node prints for an error it does not catch ends in a stack. The frames inside Node itself (\`(node:internal/...)\`) depend on the
 * timing of the child's pipes, so two runs of Node alone differ there; the frames of the bundle and the message are the same.
 */
const withoutRuntimeFrames = (text: string): string =>
    text
        .split("\n")
        .filter((line) => !/^\s+at .*\(node:/u.test(line) && !/^\s+at process\.processTicksAndRejections/u.test(line))
        .join("\n");

const logOf = (root: string): string => (existsSync(join(root, ".stub.log")) ? readFileSync(join(root, ".stub.log"), "utf8") : "");

const starts = (root: string): number => logOf(root).split("\n").filter((line) => line.startsWith("argv0=")).length;

/** The native side must answer, and leave the same output and files (the log of the stub among them) as Node. */
const parity = (stub: Stub, args: string[], options: { directory?: string; environment?: Record<string, string>; files?: Files } = {}): Result & { root: string } => {
    const result = harness.expectParityInPlace(workspace(options.files), args, (root) => stubEnvironment(stub, root, options.environment), options.directory ?? "");

    expect(starts(result.root), "hadolint ran once, for the native run").toBe(1);

    return result;
};

interface Declined {
    delegated: Result;
    node: Result;
    probe: Result;
    roots: { delegated: string; node: string; probe: string };
}

/**
 * Runs the case on three identical trees: Node, the binary with no Node to hand over to (it exits 70 when it declines), and the binary
 * with the Node CLI to hand over to. The two Node-side runs are compared on what they printed and on the tree without the stub's log.
 */
const decline = (files: Files, args: string[], environment: (root: string) => Record<string, string>, options: { ci?: boolean; directory?: string } = {}): Declined => {
    const directory = options.directory ?? "";
    const ci = options.ci ?? true;
    const [nodeRoot, delegatedRoot] = harness.pair(files);
    const probeRoot = harness.materialize("native", files);
    const before = Harness.snapshot(probeRoot);
    const withoutLog = (root: string): Record<string, string> => {
        const tree = Harness.snapshot(root);

        delete tree[".stub.log"];

        return tree;
    };
    const probe = harness.runNative(args, join(probeRoot, directory), environment(probeRoot), ci);

    expect(probe.status, `stdout: ${probe.stdout}`).toBe(70);
    expect(probe.stdout, "a declined run prints nothing").toBe("");
    expect(probe.stderr, "a declined run prints nothing").toBe("");

    const node = harness.runNode(args, join(nodeRoot, directory), environment(nodeRoot), ci);
    const delegated = harness.runNative(args, join(delegatedRoot, directory), { ...environment(delegatedRoot), VIS_FALLBACK_ENTRY: nodeEntry, VIS_NODE: process.execPath }, ci);

    expect(Harness.outcome(delegated, delegatedRoot).stdout).toBe(Harness.outcome(node, nodeRoot).stdout);
    expect(withoutRuntimeFrames(Harness.outcome(delegated, delegatedRoot).stderr)).toBe(withoutRuntimeFrames(Harness.outcome(node, nodeRoot).stderr));
    expect(delegated.status).toBe(node.status);
    expect(withoutLog(delegatedRoot)).toStrictEqual(withoutLog(nodeRoot));

    // The declined run changed nothing but the stub's log, which the caller checks: empty when the stub never ran.
    expect(withoutLog(probeRoot), "a declined run must not touch the files").toStrictEqual(before);

    return { delegated, node, probe, roots: { delegated: delegatedRoot, node: nodeRoot, probe: probeRoot } };
};

/** A hand-over before anything ran: the stub never started, for the declined run and for Node's alike where Node does not start it. */
const declinedBeforeHadolint = (stub: Stub, args: string[], options: { ci?: boolean; directory?: string; environment?: Record<string, string>; files?: Files } = {}): Declined => {
    const declined = decline(workspace(options.files), args, (root) => stubEnvironment(stub, root, options.environment), options);

    expect(logOf(declined.roots.probe), "hadolint was never started by the declined run").toBe("");

    return declined;
};

/** A hand-over after hadolint ran and nothing was printed: the stub started once for the declined run and once for Node's. */
const declinedAfterHadolint = (stub: Stub, args: string[], options: { files?: Files } = {}): Declined => {
    const declined = decline(workspace(options.files), args, (root) => stubEnvironment(stub, root));

    expect(starts(declined.roots.probe), "the declined run started hadolint once").toBe(1);
    expect(starts(declined.roots.node), "Node started hadolint once").toBe(1);
    expect(starts(declined.roots.delegated), "the hand-over started it once more, in Node").toBe(2);

    return declined;
};

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis docker lint: native vs Node", () => {
    beforeAll(() => {
        harness.setup("vis-docker-lint-parity-");
        mkdirSync(stubDirectory);
        writeFileSync(join(stubDirectory, "hadolint"), STUB);
        chmodSync(join(stubDirectory, "hadolint"), 0o755);
    });

    afterAll(() => {
        harness.teardown();
        rmSync(scratch, { force: true, recursive: true });
    });

    describe("answered natively", () => {
        it("prints the clean report", () => {
            expect.hasAssertions();

            const result = parity({ out: "[]" }, []);

            expect(result.stdout).toBe("\u2714 No Dockerfile issues found.\n");
            expect(result.status).toBe(0);
        });

        it.each([["nothing", ""], ["white space", " \n\t\r\n"], ["an object", '{"a":1}'], ["null", "null"], ["a number", "12"], ["a string", '"x"']])("reads %s on stdout as no findings", (_name, text) => {
            expect.hasAssertions();

            const result = parity({ out: text }, []);

            expect(result.stdout).toBe("\u2714 No Dockerfile issues found.\n");
        });

        it("ignores stderr and the exit status of hadolint when stdout holds the findings", () => {
            expect.hasAssertions();

            parity({ errtext: "a warning", exit: 3, out: "[]" }, []);
            parity({ errtext: "  \n", exit: 1 }, []);
            parity({ exit: 5, out: out([finding()]) }, []);
        });

        it("sorts, groups, counts and marks the fixable ones", () => {
            expect.hasAssertions();

            const result = parity(
                {
                    out: out([
                        finding({ code: "DL3008", level: "error", line: 3, message: "Pin versions in apt get install" }),
                        finding({ code: "DL3014", column: 5, level: "info", line: 2, message: "Use the -y switch" }),
                        finding({ code: "DL3006", level: "warning", line: 1 }),
                        finding({ code: "DL3015", level: "style", line: 2, message: "Avoid additional packages" }),
                        finding({ code: "SC2086", file: "sub/Dockerfile", level: "info", line: 9, message: "Double quote to prevent globbing" }),
                        finding({ code: "DL3020", file: "Other.Dockerfile", level: "warning", line: 1, message: "Use COPY instead of ADD" }),
                        finding({ code: "DL3027", level: "error", line: 2, message: "Do not use apt" }),
                    ]),
                },
                [],
            );

            expect(result.stdout).toContain("7 issues: 2 error, 2 warning, 2 info, 1 style");
            expect(result.stdout).toContain("(fixable)");
            expect(result.status).toBe(1);
        });

        it("exits 0 for findings that are not errors, and 1 for one that is", () => {
            expect.hasAssertions();

            expect(parity({ out: out([finding(), finding({ level: "info" }), finding({ level: "style" })]) }, []).status).toBe(0);
            expect(parity({ out: out([finding({ level: "error" })]) }, []).status).toBe(1);
        });

        it("says 1 issue in the singular and leaves the hint out when nothing is fixable", () => {
            expect.hasAssertions();

            const result = parity({ out: out([finding({ code: "DL3000", level: "info" })]) }, []);

            expect(result.stdout).toContain("1 issue: 0 error, 0 warning, 1 info, 0 style");
            expect(result.stdout).not.toContain("Run 'vis docker lint --fix'");
        });

        it("keeps a % in a message, and the order of equal positions", () => {
            expect.hasAssertions();

            parity({ out: out([finding({ message: "100% of %s and %d and %% and %j" }), finding({ code: "DL3007", message: "same position" }), finding({ code: "DL3001", level: "error", message: "same position, ranked first" })]) }, []);
        });

        it("prints the findings as JSON, keys and findings in the order they came", () => {
            expect.hasAssertions();

            const result = parity(
                {
                    // The keys of the first finding are not in alphabetical order, as the output must keep them.
                    out: `[{"line":3,"message":"m","code":"DL3008","level":"error","file":"@FILE@","column":2},${JSON.stringify(finding({ column: 9, level: "style", line: 1 }))}]`,
                },
                ["--json"],
            );

            expect(result.stdout).toContain('"fixed": 0');
            expect(result.stdout.indexOf('"line": 3')).toBeLessThan(result.stdout.indexOf('"code": "DL3008"'));
            expect(result.status).toBe(1);

            parity({ out: "[]" }, ["--json"]);
            parity({ out: out([finding()]) }, ["--json"]);
            parity({ out: out([finding({ message: String.raw`quote " backslash \ percent %s` })]) }, ["--json"]);
        });

        it("starts hadolint as Node does", () => {
            expect.hasAssertions();

            const result = parity({ out: "[]" }, [], { environment: { HADOLINT_X: "kept" } });
            const log = logOf(result.root);

            expect(log).toContain("arg=--format\narg=json\narg=--no-fail\narg=");
            expect(log).toContain("stdin=char");
            expect(log).toContain("env=CEREBRO_OUTPUT_LEVEL=32\n");
            expect(log).toContain("env=HADOLINT_X=kept\n");
            expect(log).toMatch(/env=VIS_MONOREPO_ROOT=\/[^\n]+\n/u);
            expect(log).not.toContain("--config");
        });

        it("starts hadolint in the working directory with the Dockerfile of the workspace root", () => {
            expect.hasAssertions();

            const result = parity({ out: out([finding()]) }, [], { directory: "packages/app" });

            expect(logOf(result.root)).toContain("packages/app\n");
            expect(logOf(result.root)).toMatch(/arg=[^\n]+\/Dockerfile\n/u);
        });

        it.each([["Dockerfile"], ["./Dockerfile"], ["sub/Dockerfile.prod"], ["sub/dir/Dockerfile"], ["_x.Dockerfile"], [".hidden/Dockerfile"]])("lints the path %s", (path) => {
            expect.hasAssertions();

            parity({ out: out([finding()]) }, [path], { files: { ".hidden/Dockerfile": DOCKERFILE, "_x.Dockerfile": "FROM x\n", "sub/dir/Dockerfile": "FROM z\n", "sub/Dockerfile.prod": "FROM y\n" } });
        });

        it("lints an absolute path", () => {
            expect.hasAssertions();

            const [nodeRoot, nativeRoot] = harness.pair(workspace({ "out/Dockerfile": "FROM a\n" }));
            const stub = { out: out([finding()]) };
            const node = harness.runNode([join(nodeRoot, "out/Dockerfile")], nodeRoot, stubEnvironment(stub, nodeRoot));
            const native = harness.runNative([join(nativeRoot, "out/Dockerfile")], nativeRoot, stubEnvironment(stub, nativeRoot));
            const normalized = (root: string): string => logOf(root).replaceAll(root, "<ROOT>");

            expect(native.status, `native stderr: ${native.stderr}`).not.toBe(70);
            expect(Harness.outcome(native, nativeRoot).stdout).toBe(Harness.outcome(node, nodeRoot).stdout);
            expect(Harness.outcome(native, nativeRoot).stdout).toContain("<ROOT>/out/Dockerfile");
            expect(normalized(nativeRoot)).toBe(normalized(nodeRoot));
            expect(normalized(nativeRoot)).toContain("arg=<ROOT>/out/Dockerfile\n");
        });

        it("lints a file that is a link to a file", () => {
            expect.hasAssertions();

            parity({ out: out([finding()]) }, ["Dockerfile.link"], { files: { "Dockerfile.link": { link: "Dockerfile" } } });
        });

        it("answers a Dockerfile that is not there without looking for hadolint", () => {
            expect.hasAssertions();

            for (const [args, files] of [
                [[], {}],
                [["--json"], {}],
                [["nope/Dockerfile"], {}],
                [["./nope"], {}],
                [["a%sb%d"], {}],
                [["--json", "x.Dockerfile"], {}],
                [[], { Dockerfile: { link: "missing" } }],
            ] as [string[], Files][]) {
                const [nodeRoot, nativeRoot] = harness.pair(workspace(files));

                for (const root of [nodeRoot, nativeRoot]) {
                    rmSync(join(root, "Dockerfile"), { force: true });

                    if (files["Dockerfile"] !== undefined) {
                        symlinkSync("missing", join(root, "Dockerfile"));
                    }
                }

                const node = harness.runNode(args, nodeRoot, { PATH: "/usr/bin:/bin" });
                const native = harness.runNative(args, nativeRoot, { PATH: "/usr/bin:/bin" });

                expect(native.status, `native stderr: ${native.stderr}`).not.toBe(70);
                expect(Harness.outcome(native, nativeRoot)).toStrictEqual(Harness.outcome(node, nodeRoot));
                expect(native.status).toBe(1);
                expect(native.stdout).toBe("");
                expect(native.stderr).toContain("No Dockerfile found");
            }
        });

        it("answers the missing Dockerfile from a project directory", () => {
            expect.hasAssertions();

            const [nodeRoot, nativeRoot] = harness.pair(workspace());

            rmSync(join(nodeRoot, "Dockerfile"));
            rmSync(join(nativeRoot, "Dockerfile"));

            const node = harness.runNode([], join(nodeRoot, "packages/app"));
            const native = harness.runNative([], join(nativeRoot, "packages/app"));

            expect(native.status).toBe(1);
            expect(Harness.outcome(native, nativeRoot)).toStrictEqual(Harness.outcome(node, nodeRoot));
        });

        it("answers a literal vis.config", () => {
            expect.hasAssertions();

            parity({ out: out([finding()]) }, [], { files: { "vis.config.ts": "export default { sponsor: { enabled: false } };\n" } });
        });

        it("takes the output of a hadolint that ends on a signal", () => {
            expect.hasAssertions();

            parity({ out: out([finding()]), signal: "TERM" }, []);
            parity({ out: "[]", signal: "KILL" }, []);
        });

        it("starts the first hadolint on PATH, an executable binary or script", () => {
            expect.hasAssertions();

            const other = join(scratch, "other");

            mkdirSync(other, { recursive: true });
            writeFileSync(join(other, "hadolint"), '#!/bin/sh\necho \'[{"code":"X1","column":1,"file":"other","level":"info","line":1,"message":"from the other"}]\'\n');
            chmodSync(join(other, "hadolint"), 0o755);

            const result = harness.expectParityInPlace(workspace(), [], (root) => {
                return { ...stubEnvironment({ out: "[]" }, root), PATH: `${other}:${stubDirectory}:${process.env["PATH"] ?? ""}` };
            }, "");

            expect(result.stdout).toContain("from the other");
        });

        it.each([...COLOUR_ENVIRONMENTS, { NODE_ENV: "production" }, { COLUMNS: "20" }])("prints the same in %j", (environment) => {
            expect.hasAssertions();

            parity({ out: out([finding({ code: "DL3014", level: "error", line: 2 }), finding({ level: "info" }), finding({ level: "style", line: 4 })]) }, [], { environment });
            parity({ out: "[]" }, [], { environment });
            parity({ out: out([finding()]) }, ["--json"], { environment });
        });
    });

    describe("handed to Node before hadolint starts", () => {
        it.each([
            [["--fix"]],
            [["--install"]],
            [["--config", "c.yaml"]],
            [["--config=c.yaml"]],
            [["--json=1"]],
            [["--no-json"]],
            [["--unknown"]],
            [["--"]],
            [["--", "Dockerfile"]],
            [["a", "b"]],
            [["Dockerfile", "--fix"]],
            [["-x"]],
            [[""]],
            [["123"]],
            [["@scope/Dockerfile"]],
            [["sub//Dockerfile"]],
            [["sub/../Dockerfile"]],
            [["./"]],
            [["C:/Dockerfile"]],
            [["c:Dockerfile"]],
        ])("%j", (args) => {
            expect.hasAssertions();

            declinedBeforeHadolint({ out: out([finding({ code: "DL3014", line: 2 })]) }, args, { files: { "sub/Dockerfile": "FROM a\n" } });
        });

        it("for a drive-letter path, which Node does not join to the workspace root", () => {
            expect.hasAssertions();

            const declined = declinedBeforeHadolint({ out: "[]" }, ["C:/Dockerfile"], { directory: "packages/app" });

            expect(declined.node.stderr).toContain("No Dockerfile found at: C:/Dockerfile");
        });

        it("rewrites nothing on its own with --fix: Node fixes the file", () => {
            expect.hasAssertions();

            const declined = declinedBeforeHadolint({ out: out([finding({ code: "DL3014", line: 2 })]) }, ["--fix"]);

            expect(readFileSync(join(declined.roots.node, "Dockerfile"), "utf8")).toContain("install -y x");
            expect(readFileSync(join(declined.roots.probe, "Dockerfile"), "utf8")).toBe(DOCKERFILE);
        });

        it("when the path names a directory", () => {
            expect.hasAssertions();

            declinedBeforeHadolint({ out: "[]" }, ["dir"], { files: { "dir/keep": "" } });
            declinedBeforeHadolint({ out: "[]" }, [], { files: { "Dockerfile/keep": "" } });
        });

        it("outside CI", () => {
            expect.hasAssertions();

            declinedBeforeHadolint({ out: "[]" }, [], { ci: false });
        });

        it.each([{ DEBUG: "1" }, { CEREBRO_OUTPUT_LEVEL: "16" }, { NODE_ENV: "test" }, { NODE_ENV: "debug" }, { PAIL_LOG_LEVEL: "error" }])("with %j", (environment) => {
            expect.hasAssertions();

            declinedBeforeHadolint({ out: "[]" }, [], { environment });
        });

        it("with a vis.config that is not a literal", () => {
            expect.hasAssertions();

            declinedBeforeHadolint({ out: "[]" }, [], { files: { "vis.config.ts": "export default { ...process.env.X };\n" } });
        });

        it("with a root inherited from the environment that is not this one", () => {
            expect.hasAssertions();

            declinedBeforeHadolint({ out: "[]" }, [], { environment: { VIS_MONOREPO_ROOT: "/elsewhere" } });
        });

        it("when hadolint is not on PATH, which Node may find in its cache, offer to download or report", () => {
            expect.hasAssertions();

            const home = join(scratch, "home");

            mkdirSync(home, { recursive: true });

            const declined = declinedBeforeHadolint({}, [], { environment: { HOME: home, PATH: "/usr/bin:/bin" } });

            expect(declined.node.stdout).toContain("hadolint is not installed");
        });

        it("when PATH has an entry the two searches could read differently", () => {
            expect.hasAssertions();

            const home = join(scratch, "home");
            const base = "/usr/bin:/bin";
            // The odd entry stands before the first hadolint: after it the two searches never get to look.
            const entries = [`:${stubDirectory}:${base}`, `/usr/bin::${stubDirectory}:${base}`, `relative:${stubDirectory}:${base}`, `${scratch}/stub/../stub:${base}`, `/usr/bin:${stubDirectory}/../stub:${base}`];

            mkdirSync(home, { recursive: true });

            for (const path of entries) {
                declinedBeforeHadolint({ out: "[]" }, [], { environment: { HOME: home, PATH: path } });
            }
        });

        it("when the first hadolint on PATH is not an executable program", () => {
            expect.hasAssertions();

            const bad = join(scratch, "bad");
            const directory = join(scratch, "directory");
            const home = join(scratch, "home");
            const shebangless = join(scratch, "shebangless");

            for (const path of [bad, directory, shebangless, join(directory, "hadolint")]) {
                mkdirSync(path, { recursive: true });
            }

            mkdirSync(home, { recursive: true });
            writeFileSync(join(bad, "hadolint"), "#!/bin/sh\necho '[]'\n");
            chmodSync(join(bad, "hadolint"), 0o644);
            writeFileSync(join(shebangless, "hadolint"), "echo '[]'\n");
            chmodSync(join(shebangless, "hadolint"), 0o755);

            for (const path of [bad, directory, shebangless]) {
                declinedBeforeHadolint({ out: "[]" }, [], { environment: { HOME: home, PATH: `${path}:${stubDirectory}:/usr/bin:/bin` } });
            }
        });
    });

    describe("handed to Node after hadolint ran, with nothing printed", () => {
        it("for output that is not JSON", () => {
            expect.hasAssertions();

            const declined = declinedAfterHadolint({ out: "not json" }, []);

            expect(declined.node.stderr).toContain("Could not parse hadolint JSON output.");
            expect(declined.node.status).toBe(1);
        });

        it("for nothing on stdout and a message on stderr", () => {
            expect.hasAssertions();

            const declined = declinedAfterHadolint({ errtext: "hadolint: bad usage", exit: 1 }, []);

            expect(declined.node.stderr).toContain("Error: hadolint: bad usage");
        });

        it.each([
            ["a level it does not know", [{ ...finding(), level: "bogus" }]],
            ["a number written as a float", [{ ...finding(), line: 1.5 }]],
            ["a missing field", [{ code: "DL3006", column: 1, file: "@FILE@", level: "info", line: 1 }]],
            ["an extra field", [{ ...finding(), extra: true }]],
            ["a message with a line break", [{ ...finding(), message: "a\nb" }]],
            ["a message that is not ASCII", [{ ...finding(), message: "caf\u00E9" }]],
            ["an entry that is no object", [1]],
            ["a field of another type", [{ ...finding(), code: 7 }]],
        ])("for %s", (_name, findings) => {
            expect.hasAssertions();

            declinedAfterHadolint({ out: out(findings) }, []);
            declinedAfterHadolint({ out: out(findings) }, ["--json"]);
        });

        it("for a document Node may cut short on a pipe", () => {
            expect.hasAssertions();

            const many = Array.from({ length: 850 }, (_value, index) => finding({ line: index + 1, message: "x".repeat(60) }));
            const root = harness.materialize("native", workspace());
            const probe = harness.runNative([], root, stubEnvironment({ out: out(many) }, root));

            expect(probe.status).toBe(70);
            expect(probe.stdout).toBe("");
            expect(starts(root)).toBe(1);
        });
    });
});
