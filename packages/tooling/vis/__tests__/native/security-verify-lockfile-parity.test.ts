import type { ChildProcess } from "node:child_process";
import { spawn } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { createServer } from "node:net";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";

import { afterAll, beforeAll, describe, expect, it } from "vitest";

import { DELEGATED_COLOUR_ENVIRONMENTS, SHORT_COLOUR_ENVIRONMENTS } from "./colour-environments";
import { PACKUMENT_CACHE_VERSION, packumentCacheFile } from "./packument-cache";
import type { Files, Outcome, Result } from "./workspace-parity-harness";
import { binary, Harness, nodeEntry, workspaceFiles } from "./workspace-parity-harness";

/**
 * `vis security verify-lockfile` exists twice: the Node handler (`src/commands/security/verify-lockfile.ts`) and the native path
 * (`native/cli/src/security_verify_lockfile.rs`), which answers `--offline [--json]` for a lockfile that passes. With `--offline`
 * both network policies are skipped with an info row each, so the answer is the entry count and whether a dependency edge is exotic.
 * The elapsed time is the wall clock of each run: `durationMs` in JSON and the `(N entries, 12ms)` of the headline are masked,
 * nothing else. Every input the native path declines must be handed to Node before anything is printed (see
 * `workspace-parity-harness.ts` for how that is proved), and the shapes that need the registry are only checked on the binary's half,
 * since Node would ask the network for them.
 */

const harness = new Harness(["security", "verify-lockfile"]);

/** The registry stub of the runs that ask the registry, its address, and the directory holding their homes. */
let scratch: string;
let stub: ChildProcess;
let base: string;

const refusedUrl = async (): Promise<string> =>
    new Promise((resolve) => {
        const server = createServer();

        server.listen(0, "127.0.0.1", () => {
            const { port } = server.address() as { port: number };

            server.close(() => {
                resolve(`http://127.0.0.1:${String(port)}/`);
            });
        });
    });

interface Pkg {
    dependencies?: Record<string, string>;
    name: string;
    optionalDependencies?: Record<string, string>;
    version: string;
}

const quote = (key: string): string => (key.startsWith("@") || key.includes("(") ? `'${key}'` : key);

const dependencyBlock = (field: string, map: Record<string, string> | undefined): string => {
    if (!map) {
        return "";
    }

    const lines = Object.entries(map).map(([name, spec]) => `      ${quote(name)}: ${spec}`);

    return `    ${field}:\n${lines.join("\n")}\n`;
};

/** A lockfile version 9 file with these packages. */
const lock = (packages: Pkg[]): string => {
    const section = packages.map((pkg) => `  ${quote(`${pkg.name}@${pkg.version}`)}:\n    resolution: {integrity: sha512-${Buffer.from(`${pkg.name}@${pkg.version}`).toString("base64")}}`).join("\n\n");
    const snapshots = packages
        .map((pkg) => {
            const own = `${dependencyBlock("dependencies", pkg.dependencies)}${dependencyBlock("optionalDependencies", pkg.optionalDependencies)}`;

            return own === "" ? `  ${quote(`${pkg.name}@${pkg.version}`)}: {}` : `  ${quote(`${pkg.name}@${pkg.version}`)}:\n${own.trimEnd()}`;
        })
        .join("\n\n");

    return `lockfileVersion: '9.0'\n\nsettings:\n  autoInstallPeers: true\n  excludeLinksFromLockfile: false\n\nimporters:\n\n  .: {}\n\npackages:\n\n${section}\n\nsnapshots:\n\n${snapshots}\n`;
};

const BASIC: Pkg[] = [{ name: "left-pad", version: "1.3.0" }, { name: "is-odd", version: "3.0.1" }, { name: "@scope/pkg", version: "2.0.0-rc.1" }];

const withLock = (text: string, more: Files = {}): Files => workspaceFiles({ "pnpm-lock.yaml": text, ...more });

const config = (security: unknown): Files => {
    return { "vis.config.ts": `export default { security: ${JSON.stringify(security)} };\n` };
};

/**
 * An outcome with the elapsed time masked: `durationMs` of the JSON report and the `(N entries, 12ms)` of the headline,
 * which a narrow terminal wraps between the comma and the time.
 */
const masked = (outcome: Outcome): Outcome => {
    const timing = (text: string): string => text.replaceAll(/"durationMs": \d+/g, '"durationMs": <MS>').replaceAll(/(?<=entry|entries),\s+(?:\d+ms|\d+\.\ds)\)/g, ", <TIME>)");

    return { ...outcome, stderr: timing(outcome.stderr), stdout: timing(outcome.stdout) };
};

const outcomeOf = (result: Result, root: string): Outcome => masked(Harness.outcome(result, root));

/** Both sides on identical workspaces: the native side must answer, and everything they print and leave must match. */
const both = (files: Files, args: string[] = ["--offline"], extra: Record<string, string> = {}): Result => {
    const [nodeRoot, nativeRoot] = harness.pair(files);
    const node = harness.runNode(args, nodeRoot, extra);
    // `VIS_DEBUG_DECLINE` makes a hand-off name the gate that declined, so a failure here says why.
    const native = harness.runNative(args, nativeRoot, { ...extra, VIS_DEBUG_DECLINE: "1" });

    expect(native.status, `native stderr: ${native.stderr}`).not.toBe(70);
    expect(outcomeOf(native, nativeRoot)).toStrictEqual(outcomeOf(node, nodeRoot));

    return native;
};

/** The binary declines before printing or writing anything, and the delegated run prints what Node prints. */
const handedOver = (files: Files, args: string[] = ["--offline"], extra: Record<string, string> = {}, ci = true): Result => {
    const [nodeRoot, nativeRoot] = harness.pair(files);
    const node = harness.runNode(args, nodeRoot, extra, ci);
    const probe = harness.materialize("native", files);
    const before = Harness.snapshot(probe);
    const declined = harness.runNative(args, probe, { ...extra, VIS_DEBUG_DECLINE: "1" }, ci);

    expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
    expect(declined.stdout, "a declined run prints nothing").toBe("");
    expect(declined.stderr, "the run was declined by a gate, not by a failure").toMatch(/^vis: handing the run to Node: /);
    expect(Harness.snapshot(probe), "a declined run must not touch the files").toStrictEqual(before);

    const delegated = harness.runNative(args, nativeRoot, { ...extra, VIS_FALLBACK_ENTRY: nodeEntry, VIS_NODE: process.execPath }, ci);

    expect(outcomeOf(delegated, nativeRoot)).toStrictEqual(outcomeOf(node, nodeRoot));

    return delegated;
};

/** Only the binary's half, for a shape whose Node run would ask the registry. */
const declinedOnly = (files: Files, args: string[], extra: Record<string, string> = {}): void => {
    const probe = harness.materialize("native", files);
    const before = Harness.snapshot(probe);
    const declined = harness.runNative(args, probe, { ...extra, VIS_DEBUG_DECLINE: "1" });

    expect(declined.status, `stdout: ${declined.stdout}`).toBe(70);
    expect(declined.stdout, "a declined run prints nothing").toBe("");
    expect(declined.stderr).toMatch(/^vis: handing the run to Node: /);
    expect(Harness.snapshot(probe), "a declined run must not touch the files").toStrictEqual(before);
};

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis security verify-lockfile --offline: native vs Node", () => {
    beforeAll(() => {
        harness.setup("vis-verify-lockfile-parity-");
    });

    afterAll(() => {
        harness.teardown();
    });

    describe("a lockfile that passes", () => {
        it("prints the headline", () => {
            expect.hasAssertions();

            const result = both(withLock(lock(BASIC)));

            expect(result.stdout).toContain("✓ Lockfile passes supply-chain policies (3 entries,");
            expect(result.status).toBe(0);
        });

        it("prints the report as JSON", () => {
            expect.hasAssertions();

            const result = both(withLock(lock(BASIC)), ["--offline", "--json"]);

            expect(result.stdout).toContain('"status": "pass"');
            expect(result.stdout).toContain('"entryCount": 3');
        });

        it("takes the flags in either order", () => {
            expect.hasAssertions();

            both(withLock(lock(BASIC)), ["--json", "--offline"]);
        });

        it("says `entry` for a lockfile of one package", () => {
            expect.hasAssertions();

            const result = both(withLock(lock([{ name: "left-pad", version: "1.3.0" }])));

            expect(result.stdout).toContain("(1 entry,");
        });

        it("counts a version once however often the lockfile lists it, and each version of a name", () => {
            expect.hasAssertions();

            both(
                withLock(
                    lock([
                        { name: "left-pad", version: "1.3.0" },
                        { name: "left-pad", version: "1.3.0" },
                        { name: "left-pad", version: "2.0.0" },
                        { name: "react", version: "18.2.0" },
                        { name: "react-dom", version: "18.2.0(react@18.2.0)" },
                    ]),
                ),
                ["--offline", "--json"],
            );
        });

        it("reads the dependency edges that are not exotic", () => {
            expect.hasAssertions();

            both(
                withLock(
                    lock([
                        { dependencies: { "left-pad": "1.3.0", react: "18.2.0(peer@1.0.0)" }, name: "a", optionalDependencies: { fsevents: "2.3.3", local: "file:../local", "npm-alias": "npm:left-pad@1.0.0" }, version: "1.0.0" },
                        { name: "left-pad", version: "1.3.0" },
                        { name: "react", version: "18.2.0" },
                    ]),
                ),
            );
        });

        it("counts a large lockfile", () => {
            expect.hasAssertions();

            const packages = Array.from({ length: 1500 }, (_, index) => {
                return { name: `pkg-${String(index)}`, version: `1.${String(index)}.0` };
            });
            const result = both(withLock(lock(packages)), ["--offline", "--json"]);

            expect(result.stdout).toContain('"entryCount": 1500');
        });

        it("ignores a peer dependency map, which the exotic scan does not read", () => {
            expect.hasAssertions();

            // Not part of the field set the scan reads: only `dependencies` and `optionalDependencies`.
            both(withLock(`${lock(BASIC)}\n`.replace("  left-pad@1.3.0: {}", "  left-pad@1.3.0:\n    peerDependencies:\n      x: github:owner/repo")));
        });
    });

    describe("the config", () => {
        it.each([
            ["a config without a security block", { "vis.config.ts": "export default {};\n" }],
            ["an empty security block", config({})],
            ["policies without the two that decide", config({ policies: { installScripts: { allow: { esbuild: true } } } })],
            ["a null policies block", config({ policies: null })],
            ["other security settings", config({ allowBins: { vite: true }, pinVersions: true })],
        ] as [string, Files][])("answers for %s", (_name, extra) => {
            expect.hasAssertions();

            both(withLock(lock(BASIC), extra));
        });

        it.each([
            ["blockExoticSubdeps", config({ blockExoticSubdeps: true })],
            ["blockExoticSubdeps off", config({ blockExoticSubdeps: false })],
            ["an allow list for exotic subdependencies", config({ exoticSubdepsAllow: ["foo"] })],
            ["a firstSeen policy", config({ policies: { firstSeen: { minutes: 60 } } })],
            ["a publisherChange policy", config({ policies: { publisherChange: { mode: "no-downgrade" } } })],
            ["every check off", config({ blockExoticSubdeps: false, policies: { publisherChange: { mode: "off" } } })],
            ["a security value that is not an object", config(false)],
            ["a policies value that is not an object", config({ policies: "all" })],
            ["a config Node evaluates", { "vis.config.ts": "export default { security: { blockExoticSubdeps: Boolean(1) } };\n" }],
            ["a json config, which Node does not load", { "vis.config.json": "{}" }],
            ["a config that only Node reads", { "vis.config.ts": "export default { runtime: 'node', security: {} };\n" }],
        ] as [string, Files][])("hands the run to Node for %s", (_name, extra) => {
            expect.hasAssertions();

            handedOver(withLock(lock(BASIC), extra));
        });
    });

    describe("what the environment decides", () => {
        const files = (): Files => withLock(lock(BASIC));

        // A narrow `COLUMNS` wraps the headline, which the native path leaves to Node (below).
        it.each([...SHORT_COLOUR_ENVIRONMENTS.filter((extra) => extra["COLUMNS"] === undefined), { FORCE_COLOR: "3", GITHUB_ACTIONS: "true", TERM: "xterm-256color" }, { CI: "true", FORCE_COLOR: "3", GITHUB_ACTIONS: "true", TERM: "xterm-256color" }])("prints the same under %j", (extra) => {
            expect.hasAssertions();

            both(files(), ["--offline"], extra);
        });

        it.each([{ COLUMNS: "70" }, { COLUMNS: "100" }])("prints the same under %j", (extra) => {
            expect.hasAssertions();

            both(files(), ["--offline"], extra);
        });

        it.each([{ COLUMNS: "40" }, { COLUMNS: "60" }])("hands the run to Node when the headline would wrap under %j", (extra) => {
            expect.hasAssertions();

            handedOver(files(), ["--offline"], extra);
        });

        it("prints the JSON report whatever the layout", () => {
            expect.hasAssertions();

            both(files(), ["--offline", "--json"], { COLUMNS: "40" });
        });

        it.each(DELEGATED_COLOUR_ENVIRONMENTS)("hands the run to Node under %j", (extra) => {
            expect.hasAssertions();

            handedOver(files(), ["--offline"], extra);
        });

        it("hands a run outside CI to Node", () => {
            expect.hasAssertions();

            handedOver(files(), ["--offline"], {}, false);
        });

        it.each([{ NODE_ENV: "test" }, { DEBUG: "1" }, { PAIL_LOG_LEVEL: "error" }])("hands the run to Node under %j", (extra) => {
            expect.hasAssertions();

            handedOver(files(), ["--offline"], extra);
        });
    });

    describe("what the native path leaves to Node", () => {
        const files = (): Files => withLock(lock(BASIC));

        // Without `--offline` Node asks the registry about every package, so only the binary's half runs.
        it.each([[["--offline", "--offline"]], [["--offline=true"]], [["--no-offline"]], [["--offline", "extra"]], [["--offline", "--json", "--json"]], [["--offline", "--cwd", "."]], [["--"]]])("declines the arguments %j", (args) => {
            expect.hasAssertions();

            declinedOnly(files(), args);
        });

        it.each([
            ["a git dependency", { dependencies: { foo: "git+https://example.com/foo.git#abc" }, name: "a", version: "1.0.0" }],
            ["a hosted shorthand", { dependencies: { foo: "github:owner/foo" }, name: "a", version: "1.0.0" }],
            ["a bare owner/repo", { dependencies: { foo: "owner/foo#main" }, name: "a", version: "1.0.0" }],
            ["a remote tarball", { name: "a", optionalDependencies: { foo: "https://example.com/foo.tgz" }, version: "1.0.0" }],
        ] as [string, Pkg][])("hands a run with %s to Node, which fails and lists it", (_name, pkg) => {
            expect.hasAssertions();

            // Node fails the run and lists the edge: a native "pass" here would be a false attestation.
            expect(handedOver(withLock(lock([...BASIC, pkg]))).status).toBe(1);
            expect(handedOver(withLock(lock([...BASIC, pkg])), ["--offline", "--json"]).status).toBe(1);
        });

        // Two snapshot keys that differ only by a peer suffix read as one `name@version`, whichever lists the exotic edge.
        it.each([
            ["the clean variant first", false],
            ["the exotic variant first", true],
        ] as [string, boolean][])("never passes a lockfile whose peer-suffixed variants hide an exotic edge, with %s", (_name, exoticFirst) => {
            expect.hasAssertions();

            const clean = "  a@1.0.0(peer@1.0.0):\n    dependencies:\n      left-pad: 1.3.0\n";
            const exotic = "  a@1.0.0(peer@2.0.0):\n    dependencies:\n      foo: github:owner/foo\n";
            const snapshots = exoticFirst ? `${exotic}\n${clean}` : `${clean}\n${exotic}`;
            const text = `lockfileVersion: '9.0'\n\nsettings:\n  autoInstallPeers: true\n  excludeLinksFromLockfile: false\n\nimporters:\n\n  .: {}\n\npackages:\n\n  a@1.0.0:\n    resolution: {integrity: sha512-aGVsbG8=}\n\n  left-pad@1.3.0:\n    resolution: {integrity: sha512-aGVsbG8=}\n\nsnapshots:\n\n${snapshots}\n  left-pad@1.3.0: {}\n`;

            // Node reads both variants as one entry and fails the run; the binary hands the run over rather than print a pass.
            expect(handedOver(withLock(text)).status).toBe(1);
        });

        it("hands a lockfile with no package to Node", () => {
            expect.hasAssertions();

            handedOver(workspaceFiles({}));
        });

        it("hands a missing lockfile to Node", () => {
            expect.hasAssertions();

            const missing = withLock(lock(BASIC));

            delete missing["pnpm-lock.yaml"];
            handedOver(missing);
        });

        it.each([
            ["windows line ends", lock(BASIC).replaceAll("\n", "\r\n")],
            ["a byte-order mark", `\uFEFF${lock(BASIC)}`],
            ["a non-breaking space", lock(BASIC).replace("autoInstallPeers", "autoInstallPeers\u00A0")],
        ] as [string, string][])("hands a lockfile with %s to Node", (_name, text) => {
            expect.hasAssertions();

            handedOver(withLock(text));
        });

        it("hands a dependency specifier outside ASCII to Node", () => {
            expect.hasAssertions();

            handedOver(withLock(lock([{ dependencies: { foo: "café" }, name: "a", version: "1.0.0" }, ...BASIC])));
        });

        it("hands a package.json that pins the package manager to Node", () => {
            expect.hasAssertions();

            handedOver(withLock(lock(BASIC), { "package.json": '{"name":"root","private":true,"packageManager":"pnpm@9.0.0"}\n' }));
        });

        it("hands a workspace that is not pnpm to Node", () => {
            expect.hasAssertions();

            const npm = withLock(lock(BASIC));

            delete npm["pnpm-lock.yaml"];
            delete npm["pnpm-workspace.yaml"];
            handedOver({ ...npm, "package-lock.json": JSON.stringify({ lockfileVersion: 3, name: "root", packages: { "": { name: "root" } } }) });
        });
    });

    /**
     * Without `--offline` both sides ask the registry about every locked package: a stub in a separate process (the runs block
     * this one) that the `.npmrc` of the workspace points both sides at, so nothing reaches the network. Each side gets its own
     * `HOME`, because the packument cache lives in `~/.vis/cache/packuments`; the `createdAt` of a fresh cache entry is masked.
     * The stub logs every request with its `user-agent`, which tells the binary's requests (they start with `vis/`) from Node's.
     */
    describe("without --offline: the registry's packuments", () => {
        const MINUTE = 60_000;
        const T0 = Date.now();
        const ago = (minutes: number): string => new Date(T0 - minutes * MINUTE).toISOString();

        /**
         * The default `firstSeen` cooldown is 24 h (1440 min), so a fixture that must stay clear of it while still being recent to the
         * `publisherChange` window (30 days) is published this much earlier. `fresh` and `future` stay inside the cooldown on purpose.
         */
        const PAST_COOLDOWN = 1500;
        const settled = (minutes: number): string => ago(minutes + PAST_COOLDOWN);
        const PROVENANCE = { attestations: { provenance: { predicateType: "https://slsa.dev/provenance/v1" } } };
        const CACHE = ".vis/cache/packuments";

        interface Release {
            provenance?: boolean;
            time?: string;
        }

        const packument = (name: string, releases: Record<string, Release>, extra: Record<string, unknown> = {}): Record<string, unknown> => {
            return {
                "dist-tags": { latest: Object.keys(releases).at(-1) },
                name,
                time: Object.fromEntries(Object.entries(releases).flatMap(([version, { time }]) => (time === undefined ? [] : [[version, time]]))),
                versions: Object.fromEntries(
                    Object.entries(releases).map(([version, { provenance }]) => [version, { dist: { integrity: `sha512-${version}`, tarball: `https://registry.example.test/${name}-${version}.tgz`, ...(provenance ? PROVENANCE : {}) }, name, version }]),
                ),
                ...extra,
            };
        };

        interface Answer {
            body: string;
            gzip?: boolean;
            headers?: Record<string, string>;
            status?: number;
        }

        const answer = (value: unknown): Answer => {
            return { body: JSON.stringify(value) };
        };

        const SIGNED_THEN_DROPPED = { "1.0.0": { provenance: true }, "2.0.0": { time: settled(120) } };
        const MANY = Array.from({ length: 40 }, (_, index) => `many-${String(index).padStart(2, "0")}`);
        const BULK = Array.from({ length: 300 }, (_, index) => `bulk-${String(index).padStart(3, "0")}`);

        /** Every package the cases use, by registry path (a scoped name has its slash as `%2f`). A package that is not here is a 404. */
        const ANSWERS: Record<string, Answer> = {
            "/@scope%2fclean": answer(packument("@scope/clean", { "1.0.0": { provenance: true, time: settled(5) } })),
            "/@scope%2fdowngraded": answer(packument("@scope/downgraded", SIGNED_THEN_DROPPED)),
            "/array": { body: "[]" },
            "/bom": { body: `\uFEFF${JSON.stringify(packument("bom", { "1.0.0": {} }))}` },
            "/clean": answer(packument("clean", { "1.0.0": { provenance: true }, "1.1.0": { provenance: true, time: settled(90) } })),
            "/downgraded": answer(packument("downgraded", SIGNED_THEN_DROPPED)),
            "/forbidden": { body: "{}", status: 403 },
            "/fresh": answer(packument("fresh", { "1.0.0": { time: ago(5) } })),
            "/future": answer(packument("future", { "1.0.0": { time: "2099-01-01T00:00:00.000Z" } })),
            "/gzipped": { body: JSON.stringify(packument("gzipped", { "1.0.0": { provenance: true } })), gzip: true },
            "/loose-version": answer(packument("loose-version", { "1.0": { provenance: true }, "1.0.0": { time: settled(10) } })),
            "/never-signed": answer(packument("never-signed", { "1.0.0": {}, "2.0.0": { time: settled(10) } })),
            "/no-versions": answer({ name: "no-versions" }),
            "/not-json": { body: "<html></html>" },
            "/null-entry": { body: '{"name":"null-entry","versions":{"1.0.0":null}}' },
            "/odd-time": answer(packument("odd-time", { "1.0.0": { time: "yesterday" } })),
            "/old-unsigned": answer(packument("old-unsigned", { "1.0.0": { provenance: true }, "2.0.0": { time: ago(40 * 1440) } })),
            "/older-fresh": answer(packument("older-fresh", { "1.0.0": { provenance: true }, "1.5.0": { time: settled(100) }, "2.0.0": { time: settled(30) } })),
            "/prerelease-prior": answer(packument("prerelease-prior", { "1.0.0": {}, "1.1.0-rc.1": { provenance: true }, "2.0.0": { time: settled(10) } })),
            "/react-dom": answer(packument("react-dom", { "18.0.0": { provenance: true }, "18.2.0": { time: settled(30) } })),
            "/redirect": { body: "", headers: { location: "/clean" }, status: 302 },
            "/server-error": { body: "broken", status: 500 },
            "/timeless": answer(packument("timeless", { "1.0.0": { provenance: true }, "2.0.0": {} })),
            "/two-priors": answer(packument("two-priors", { "1.0.0": { provenance: true }, "1.1.0": { provenance: true }, "1.2.0": { time: settled(300) }, "2.0.0": { time: settled(10) } })),
            ...Object.fromEntries(MANY.map((name) => [`/${name}`, answer(packument(name, { "1.0.0": { provenance: true } }))])),
            ...Object.fromEntries(BULK.map((name) => [`/${name}`, answer(packument(name, SIGNED_THEN_DROPPED))])),
        };

        const STUB = String.raw`
const http = require("node:http");
const zlib = require("node:zlib");
const answers = JSON.parse(require("node:fs").readFileSync(process.env.ANSWERS_FILE, "utf8"));
let log = [];
const server = http.createServer((req, res) => {
    const path = req.url.split("?")[0];
    if (path === "/__log") { res.setHeader("connection", "close"); res.end(JSON.stringify(log)); return; }
    if (path === "/__clear") { log = []; res.setHeader("connection", "close"); res.end("{}"); return; }
    log.push({ accept: req.headers.accept ?? null, authorization: req.headers.authorization ?? null, method: req.method, path, ua: req.headers["user-agent"] ?? null });
    const found = answers[path];
    if (found === undefined) { res.statusCode = 404; res.end("{}"); return; }
    res.statusCode = found.status ?? 200;
    for (const [name, value] of Object.entries(found.headers ?? {})) res.setHeader(name, value);
    res.setHeader("content-type", "application/json");
    if (found.gzip) { res.setHeader("content-encoding", "gzip"); res.end(zlib.gzipSync(found.body)); return; }
    res.end(found.body);
});
server.listen(0, "127.0.0.1", () => process.stdout.write(String(server.address().port) + "\n"));
`;

        beforeAll(async () => {
            scratch = mkdtempSync(join(tmpdir(), "vis-verify-lockfile-homes-"));
            // CI runs the suite with `FORCE_COLOR=3`, which makes Node colour a number written with `console.log` even into a pipe, so the stub
            // gets that variable here on purpose: its port must reach `base` as plain digits whatever the colour settings are.
            // The answers go through a file: one environment variable may hold 128 KiB on Linux, and the answers are larger.
            const answersFile = join(scratch, "answers.json");

            writeFileSync(answersFile, JSON.stringify(ANSWERS));

            stub = spawn(process.execPath, ["-e", STUB], { env: Harness.environment({ ANSWERS_FILE: answersFile, FORCE_COLOR: "3" }), stdio: ["ignore", "pipe", "inherit"] });
            base = await new Promise<string>((resolve) => {
                stub.stdout?.once("data", (chunk: Buffer) => {
                    resolve(`http://127.0.0.1:${chunk.toString().trim()}`);
                });
            });
        });

        afterAll(() => {
            stub.kill();
            rmSync(scratch, { force: true, recursive: true });
        });

        const makeHome = (cache: Record<string, string> = {}): string => {
            const home = realpathSync(mkdtempSync(join(scratch, "home-")));

            for (const [name, text] of Object.entries(cache)) {
                mkdirSync(dirname(join(home, name)), { recursive: true });
                writeFileSync(join(home, name), text);
            }

            return home;
        };

        /** Every file under a home, with the `createdAt` of a cache entry written during this run masked and the random tips of a run outside CI left out. */
        const homeState = (home: string): Record<string, string> => {
            const files: Record<string, string> = {};

            for (const entry of readdirSync(home, { recursive: true, withFileTypes: true })) {
                if (entry.isFile() && entry.name !== "tips.json") {
                    const path = join(entry.parentPath, entry.name);

                    files[relative(home, path)] = readFileSync(path, "utf8").replace(/"createdAt":(\d+)/, (whole, stamp: string) => (Math.abs(Date.now() - Number(stamp)) < 120_000 ? '"createdAt":"NOW"' : whole));
                }
            }

            return files;
        };

        interface Logged {
            accept: string | null;
            authorization: string | null;
            method: string;
            path: string;
            ua: string | null;
        }

        /** What the binary asked: the requests whose `user-agent` is its own. */
        const binaryRequests = async (): Promise<Logged[]> => {
            const response = await fetch(`${base}/__log`);
            const log = (await response.json()) as Logged[];

            return log.filter((entry) => entry.ua?.startsWith("vis/"));
        };

        interface Options {
            /** Mask the age in minutes of a version that was published a few minutes before the run. */
            ages?: boolean;
            ci?: boolean;
            extra?: Record<string, string>;
            /** Files the homes start with, by path below the home. */
            home?: Record<string, string>;
        }

        const withAges = (outcome: Outcome, ages: boolean): Outcome => {
            const mask = (text: string): string => (ages ? text.replaceAll(/published \d+ min ago/g, "published <AGE> min ago").replaceAll(/"ageMinutes": \d+/g, '"ageMinutes": <AGE>') : text);

            return { ...outcome, stderr: mask(outcome.stderr), stdout: mask(outcome.stdout) };
        };

        const npmrc = (): Files => {
            return { ".npmrc": `registry=${base}/\n` };
        };

        const lockOf = (packages: Pkg[], more: Files = {}): Files => withLock(lock(packages), { ...npmrc(), ...more });

        /** Both sides on identical workspaces and homes: the binary must answer, with the same output, status, files and cache. */
        const answered = async (files: Files, args: string[] = [], { ages = false, extra = {}, home }: Options = {}): Promise<{ requests: Logged[]; result: Result }> => {
            const [nodeRoot, nativeRoot] = harness.pair(files);
            const nodeHome = makeHome(home);
            const nativeHome = makeHome(home);

            await fetch(`${base}/__clear`);

            const node = harness.runNode(args, nodeRoot, { HOME: nodeHome, ...extra });
            // `VIS_DEBUG_DECLINE` makes a hand-off name the gate that declined, so a failure here says why.
            const native = harness.runNative(args, nativeRoot, { HOME: nativeHome, ...extra, VIS_DEBUG_DECLINE: "1" });

            expect(native.status, `native stderr: ${native.stderr}`).not.toBe(70);
            expect(withAges(outcomeOf(native, nativeRoot), ages)).toStrictEqual(withAges(outcomeOf(node, nodeRoot), ages));
            expect(homeState(nativeHome)).toStrictEqual(homeState(nodeHome));

            return { requests: await binaryRequests(), result: native };
        };

        /** The binary declines before printing or writing anything: exit 70 with no output, and the files and the home as they were. */
        const refusedOnly = (files: Files, args: string[] = [], { ci = true, extra = {}, home }: Options = {}): void => {
            const probe = harness.materialize("native", files);
            const probeHome = makeHome(home);
            const before = { files: Harness.snapshot(probe), home: homeState(probeHome) };
            const refused = harness.runNative(args, probe, { HOME: probeHome, ...extra, VIS_DEBUG_DECLINE: "1" }, ci);

            expect(refused.status, `stdout: ${refused.stdout}`).toBe(70);
            expect(refused.stdout, "a declined run prints nothing").toBe("");
            expect(refused.stderr, "the run was declined by a gate, not by a failure").toMatch(/^vis: handing the run to Node: /);
            expect({ files: Harness.snapshot(probe), home: homeState(probeHome) }, "a declined run must not touch anything").toStrictEqual(before);
        };

        /** The binary declines before printing or writing anything, and the delegated run prints and leaves what Node does. */
        const declined = (files: Files, args: string[] = [], { ages = false, ci = true, extra = {}, home }: Options = {}): Result => {
            const [nodeRoot, nativeRoot] = harness.pair(files);
            const nodeHome = makeHome(home);
            const nativeHome = makeHome(home);
            const node = harness.runNode(args, nodeRoot, { HOME: nodeHome, ...extra }, ci);

            refusedOnly(files, args, { ci, extra, home });

            const delegated = harness.runNative(args, nativeRoot, { HOME: nativeHome, ...extra, VIS_FALLBACK_ENTRY: nodeEntry, VIS_NODE: process.execPath }, ci);

            expect(withAges(outcomeOf(delegated, nativeRoot), ages)).toStrictEqual(withAges(outcomeOf(node, nodeRoot), ages));
            expect(homeState(nativeHome)).toStrictEqual(homeState(nodeHome));

            return delegated;
        };

        const paths = (requests: Logged[]): string[] => requests.map((entry) => entry.path).toSorted();

        const CLEAN: Pkg[] = [{ name: "clean", version: "1.1.0" }, { name: "never-signed", version: "1.0.0" }];
        const DOWNGRADED: Pkg = { name: "downgraded", version: "2.0.0" };

        describe("a lockfile that passes", () => {
            it("prints the headline and asks the registry once for each package", async () => {
                expect.hasAssertions();

                const { requests, result } = await answered(lockOf(CLEAN));

                expect(result.stdout).toContain("✓ Lockfile passes supply-chain policies (2 entries,");
                expect(result.status).toBe(0);
                expect(paths(requests)).toStrictEqual(["/clean", "/never-signed"]);
                expect(requests.map((entry) => [entry.method, entry.accept, entry.authorization])).toStrictEqual([["GET", "application/json", null], ["GET", "application/json", null]]);
            });

            it("prints the report as JSON, in either order of the flags", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf(CLEAN), ["--json"]);

                expect(JSON.parse(result.stdout)).toMatchObject({ decisions: [], entryCount: 2, exoticViolations: [], lockfileMissing: false, status: "pass" });

                await answered(lockOf(CLEAN), ["--json", "--offline"]);
            });

            it("reads a gzipped answer, a scoped package, and a package the registry does not know", async () => {
                expect.hasAssertions();

                const { requests } = await answered(lockOf([{ name: "gzipped", version: "1.0.0" }, { name: "@scope/clean", version: "1.0.0" }, { name: "gone", version: "1.0.0" }]));

                expect(paths(requests)).toStrictEqual(["/@scope%2fclean", "/gone", "/gzipped"]);
            });

            it("writes the packument cache the way Node does and asks once for a name listed twice", async () => {
                expect.hasAssertions();

                const { requests } = await answered(
                    lockOf([
                        { name: "two-priors", version: "1.0.0" },
                        { name: "clean", version: "1.0.0" },
                        { name: "two-priors", version: "1.1.0" },
                        { name: "react-dom", version: "18.0.0(react@18.2.0)" },
                    ]),
                    ["--json"],
                );

                expect(paths(requests)).toStrictEqual(["/clean", "/react-dom", "/two-priors"]);
            });

            it("asks about many packages on several connections and prints in lockfile order", async () => {
                expect.hasAssertions();

                const { requests, result } = await answered(lockOf(
                    MANY.map((name) => {
                        return { name, version: "1.0.0" };
                    }),
                ), ["--json"]);

                expect(paths(requests)).toStrictEqual(MANY.map((name) => `/${name}`));
                expect(result.stdout).toContain('"entryCount": 40');
            });

            it.each([
                ["a config without a security block", { "vis.config.ts": "export default {};\n" }],
                ["policies that do not decide", config({ policies: { installScripts: { allow: { esbuild: true } } } })],
                ["a null policies block", config({ policies: null })],
                ["other security settings", config({ allowBins: { vite: true }, pinVersions: true })],
            ] as [string, Files][])("answers for %s", async (_name, extra) => {
                expect.hasAssertions();

                await answered(lockOf(CLEAN, extra));
            });

            it("skips a version that was published before the window, one whose earlier releases never had provenance, and a package with no versions", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([{ name: "old-unsigned", version: "2.0.0" }, { name: "prerelease-prior", version: "2.0.0" }, { name: "never-signed", version: "2.0.0" }, { name: "no-versions", version: "1.0.0" }]));

                expect(result.status).toBe(0);
            });

            it("accepts a version with provenance whatever its age inside the publisherChange window", async () => {
                expect.hasAssertions();

                await answered(lockOf([{ name: "@scope/clean", version: "1.0.0" }, { name: "older-fresh", version: "1.0.0" }]));
            });
        });

        describe("a lockfile that fails", () => {
            it("lists the version that lost its provenance and exits 1", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([...CLEAN, DOWNGRADED]));

                expect(result.status).toBe(1);
                expect(result.stderr).toContain("✗ Lockfile failed supply-chain policy check (3 entries,");
                // pail wraps the line, so only a stretch that fits one line is looked for.
                expect(result.stderr).toContain("[publisherChange] downgraded@2.0.0 dropped the provenance");
            });

            it("reports the decisions as JSON", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([DOWNGRADED]), ["--json"]);
                const report = JSON.parse(result.stdout) as { decisions: Record<string, unknown>[]; status: string };

                expect(result.status).toBe(1);
                expect(report.status).toBe("fail");
                expect(report.decisions).toStrictEqual([{ data: { priorVersionWithProvenance: "1.0.0" }, packageName: "downgraded", policy: "publisherChange", reason: "downgraded@2.0.0 dropped the provenance attestation that downgraded@1.0.0 carried — publisher trust downgrade.", severity: "block", version: "2.0.0" }]);
            });

            // Out of alphabetical order, with a scoped name, a peer-suffixed version and a clean package between them: the report keeps the lockfile's order.
            it.each([[[]], [["--json"]]] as [string[]][])("keeps the lockfile's order of three or more blocks (%j)", async (args) => {
                expect.hasAssertions();

                const { result } = await answered(
                    lockOf([
                        { name: "two-priors", version: "2.0.0" },
                        { name: "clean", version: "1.1.0" },
                        { name: "@scope/downgraded", version: "2.0.0" },
                        { name: "timeless", version: "2.0.0" },
                        { name: "react-dom", version: "18.2.0(react@18.2.0)" },
                        DOWNGRADED,
                    ]),
                    args,
                );

                expect(result.status).toBe(1);
                expect(result.stdout + result.stderr).toContain("two-priors@1.1.0");
            });

            it("names the newest earlier stable release that had provenance, and treats a version with no publish time as recent", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([{ name: "two-priors", version: "2.0.0" }, { name: "timeless", version: "2.0.0" }]), ["--json"]);

                expect(result.stdout).toContain('"priorVersionWithProvenance": "1.1.0"');
                expect(result.stdout).toContain('"priorVersionWithProvenance": "1.0.0"');
            });

            it.each([{ COLUMNS: "70" }, { COLUMNS: "100" }, { COLUMNS: "200" }, { FORCE_COLOR: "3", GITHUB_ACTIONS: "true", TERM: "xterm-256color" }])("wraps the lines the way pail does under %j", async (extra) => {
                expect.hasAssertions();

                await answered(lockOf([DOWNGRADED, { name: "@scope/downgraded", version: "2.0.0" }]), [], { extra });
            });
        });

        describe("the default firstSeen cooldown", () => {
            interface Found {
                decisions: { data: Record<string, unknown>; packageName: string; policy: string; reason: string }[];
            }

            it("blocks a version younger than 24 h when the config sets no cooldown, and says it is the default", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([{ name: "fresh", version: "1.0.0" }, ...CLEAN]), ["--json"], { ages: true });
                const [first] = (JSON.parse(result.stdout) as Found).decisions;

                expect(result.status).toBe(1);
                expect(first).toMatchObject({ data: { minimumMinutes: 1440 }, packageName: "fresh", policy: "firstSeen" });
                expect(first?.reason).toContain("below the 1440 min firstSeen cooldown (the default; set security.policies.firstSeen.minutes to change it, 0 turns it off).");
            });

            it("answers the same for a config that has a security block but no cooldown", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([{ name: "fresh", version: "1.0.0" }], config({ policies: { installScripts: { allow: { esbuild: true } } } })), [], { ages: true });

                expect(result.status).toBe(1);
                expect(result.stderr).toContain("firstSeen cooldown (the default;");
            });

            it("lets a version through that is older than 24 h", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf(CLEAN), ["--json"]);

                expect(result.status).toBe(0);
            });

            it("is Node's when the config turns the cooldown off, and Node lets the fresh version through", () => {
                expect.hasAssertions();

                const result = declined(lockOf([{ name: "fresh", version: "1.0.0" }], config({ policies: { firstSeen: { minutes: 0 } } })), ["--json"], { ages: true });

                expect(result.status).toBe(0);
                expect(JSON.parse(result.stdout)).toMatchObject({ decisions: [], status: "pass" });
            });
        });

        describe("pnpm's own release-age exclusions", () => {
            const PNPM = 'packages:\n  - "packages/*"\nminimumReleaseAgeExclude:\n  - fresh\n';
            const pnpm = (text: string): Files => {
                return { "pnpm-workspace.yaml": text };
            };

            it("is Node's when the workspace lists them, and Node lets the exempt fresh version through", () => {
                expect.hasAssertions();

                const result = declined(lockOf([{ name: "fresh", version: "1.0.0" }], pnpm(PNPM)), ["--json"], { ages: true });

                expect(result.status).toBe(0);
                expect(JSON.parse(result.stdout)).toMatchObject({ decisions: [], status: "pass" });
            });

            it("is Node's with a cooldown written without an exclude list, which falls back to pnpm's", () => {
                expect.hasAssertions();

                const result = declined(lockOf([{ name: "fresh", version: "1.0.0" }], { ...config({ policies: { firstSeen: { minutes: 600 } } }), ...pnpm(PNPM) }), ["--json"], { ages: true });

                expect(result.status).toBe(0);
            });

            it("answers natively when the config writes an exclude list, which replaces pnpm's", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([{ name: "fresh", version: "1.0.0" }], { ...config({ policies: { firstSeen: { exclude: ["other"], minutes: 600 } } }), ...pnpm(PNPM) }), ["--json"], { ages: true });

                expect(result.status).toBe(1);
            });

            it("answers natively when pnpm-workspace.yaml has no exclusions", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([{ name: "fresh", version: "1.0.0" }], pnpm('packages:\n  - "packages/*"\nminimumReleaseAge: 60\n')), ["--json"], { ages: true });

                expect(result.status).toBe(1);
            });
        });

        describe("a firstSeen policy", () => {
            const first = (minutes: number, exclude?: string[]): Files => config({ policies: { firstSeen: { minutes, ...(exclude === undefined ? {} : { exclude }) } } });

            it("passes when every version is older than the cooldown", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([{ name: "fresh", version: "1.0.0" }], first(1)), ["--json"], { ages: true });

                expect(result.status).toBe(0);
            });

            it("lists a version inside the cooldown with its age", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([{ name: "fresh", version: "1.0.0" }, ...CLEAN], first(600)), [], { ages: true });

                expect(result.status).toBe(1);
                expect(result.stderr).toContain("fresh@1.0.0 was published");
                expect(result.stderr).toContain("firstSeen cooldown.");
            });

            it("reports the data of a decision as JSON", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([{ name: "fresh", version: "1.0.0" }], first(600)), ["--json"], { ages: true });
                const found = JSON.parse(result.stdout) as { decisions: { data: Record<string, unknown> }[] };

                expect(found.decisions[0]?.data).toMatchObject({ minimumMinutes: 600, publishedAt: ago(5) });
            });

            it("counts a version published after the clock as zero minutes old", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([{ name: "future", version: "1.0.0" }], first(60)), ["--json"]);

                expect(result.stdout).toContain('"ageMinutes": 0');
                expect(result.stdout).toContain("future@1.0.0 was published 0 min ago — below the 60 min firstSeen cooldown.");
            });

            it.each([["a name", ["fresh"]], ["a name and version", ["fresh@1.0.0"]], ["a prefix", ["fre*"]], ["a scope", ["@scope/*", "fresh@9.9.9"]]])("skips a version that an exclude pattern names: %s", async (_name, exclude) => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([{ name: "fresh", version: "1.0.0" }], first(600, exclude)), [], { ages: true });

                expect(result.status).toBe(exclude.includes("@scope/*") ? 1 : 0);
            });

            it("lists the firstSeen decisions before the publisherChange ones", async () => {
                expect.hasAssertions();

                const { result } = await answered(lockOf([{ name: "clean", version: "1.1.0" }, DOWNGRADED, { name: "fresh", version: "1.0.0" }, { name: "future", version: "1.0.0" }], first(3000)), ["--json"], { ages: true });
                const found = JSON.parse(result.stdout) as { decisions: { packageName: string; policy: string }[] };

                expect(found.decisions.map((entry) => [entry.policy, entry.packageName])).toStrictEqual([["firstSeen", "clean"], ["firstSeen", "downgraded"], ["firstSeen", "fresh"], ["firstSeen", "future"], ["publisherChange", "downgraded"]]);
            });
        });

        describe("the packument cache", () => {
            const entry = (name: string, releases: Record<string, Release>, extra: Record<string, unknown> = {}): string => JSON.stringify({ cacheVersion: PACKUMENT_CACHE_VERSION, createdAt: Date.now(), packument: packument(name, releases), ttlMs: 1_800_000, ...extra });

            it("answers from a fresh entry without a request", async () => {
                expect.hasAssertions();

                // The stub's `clean` is clean; the cached one lost its provenance, so only the cache can make this fail.
                const { requests, result } = await answered(lockOf([{ name: "clean", version: "2.0.0" }, { name: "never-signed", version: "1.0.0" }]), ["--json"], { home: { [`${CACHE}/${packumentCacheFile("clean", base)}`]: entry("clean", { "1.0.0": { provenance: true }, "2.0.0": { time: settled(10) } }) } });

                expect(result.status).toBe(1);
                expect(paths(requests)).toStrictEqual(["/never-signed"]);
            });

            it("asks again when the entry has expired and writes a new one", async () => {
                expect.hasAssertions();

                const { requests } = await answered(lockOf(CLEAN), [], { home: { [`${CACHE}/${packumentCacheFile("clean", base)}`]: entry("clean", { "1.0.0": {} }, { createdAt: 1 }) } });

                expect(paths(requests)).toStrictEqual(["/clean", "/never-signed"]);
            });

            it("asks again when the entry was written by another version", async () => {
                expect.hasAssertions();

                const { requests } = await answered(lockOf(CLEAN), [], { home: { [`${CACHE}/${packumentCacheFile("clean", base)}`]: entry("clean", { "1.0.0": {} }, { cacheVersion: PACKUMENT_CACHE_VERSION - 1 }) } });

                expect(paths(requests)).toStrictEqual(["/clean", "/never-signed"]);
            });

            it("removes an entry of another version for a package the registry does not know", async () => {
                expect.hasAssertions();

                await answered(lockOf([{ name: "gone", version: "1.0.0" }]), [], { home: { [`${CACHE}/${packumentCacheFile("gone", base)}`]: entry("gone", { "1.0.0": {} }, { cacheVersion: PACKUMENT_CACHE_VERSION - 1 }) } });
            });

            it("hands over an entry that is not JSON, which Node deletes", () => {
                expect.hasAssertions();

                declined(lockOf(CLEAN), [], { home: { [`${CACHE}/${packumentCacheFile("clean", base)}`]: "not json" } });
            });
        });

        describe("what goes to Node", () => {
            // Every answer Node turns into an `info` decision (a status other than 200 and 404, a body it cannot read) or reads in a way the binary does not reproduce.
            it.each(["/server-error", "/forbidden", "/not-json", "/array", "/bom", "/redirect", "/null-entry", "/loose-version", "/odd-time"])("hands over the answer of %s", (path) => {
                expect.hasAssertions();

                const name = path.slice(1);

                // Node stops at the failing package, and whether it has written the others' cache files by then is a race, so
                // the run with a neighbour is compared on the binary's half only.
                refusedOnly(lockOf([{ name: "clean", version: "1.1.0" }, { name, version: "1.0.0" }]));
                declined(lockOf([{ name, version: "1.0.0" }]), ["--json"]);
            });

            it("hands over a registry that refuses the connection", async () => {
                expect.hasAssertions();

                declined(withLock(lock(CLEAN), { ".npmrc": `registry=${await refusedUrl()}\n` }));
            });

            it.each([
                { HTTPS_PROXY: "http://127.0.0.1:9" },
                { HTTP_PROXY: "http://127.0.0.1:9" },
                { ALL_PROXY: "http://127.0.0.1:9" },
                { NODE_EXTRA_CA_CERTS: "/nonexistent/ca.pem" },
                { SSL_CERT_FILE: "/nonexistent/ca.pem" },
                { NODE_TLS_REJECT_UNAUTHORIZED: "0" },
                { NODE_OPTIONS: "--no-warnings" },
            ])("hands over a run with %j", (extra) => {
                expect.hasAssertions();

                declined(lockOf(CLEAN), [], { extra });
            });

            it("hands over a registry that needs a credential, and an .npmrc that refers to the environment", () => {
                expect.hasAssertions();

                declined(withLock(lock(CLEAN), { ".npmrc": `registry=${base}/\n//${base.replace("http://", "")}/:_authToken=secret\n` }));
                declined(withLock(lock(CLEAN), { ".npmrc": "registry=${REGISTRY}\n" }), [], { extra: { REGISTRY: `${base}/` } });
            });

            it.each([
                ["accepted risks", config({ acceptedRisks: [{ name: "downgraded", policy: "publisherChange", reason: "x" }] })],
                ["a publisherChange policy", config({ policies: { publisherChange: { ignoreAfter: 10, mode: "no-downgrade" } } })],
                ["blockExoticSubdeps off", config({ blockExoticSubdeps: false })],
                ["an allow list for exotic subdependencies", config({ exoticSubdepsAllow: ["foo"] })],
                ["a firstSeen policy with no minutes", config({ policies: { firstSeen: {} } })],
                ["a firstSeen cooldown of 0, the opt-out", config({ policies: { firstSeen: { minutes: 0 } } })],
                ["a firstSeen policy with a fractional cooldown", config({ policies: { firstSeen: { minutes: 1.5 } } })],
                ["a firstSeen policy with another key", config({ policies: { firstSeen: { minutes: 60, mode: "strict" } } })],
                ["a firstSeen exclude that is not a list of text", config({ policies: { firstSeen: { exclude: [1], minutes: 60 } } })],
                ["a config Node evaluates", { "vis.config.ts": "export default { security: { blockExoticSubdeps: Boolean(1) } };\n" }],
            ] as [string, Files][])("hands the run to Node for %s", (_name, extra) => {
                expect.hasAssertions();

                declined(lockOf([DOWNGRADED, ...CLEAN], extra));
            });

            it("hands over a run with a dependency edge from an exotic source, which Node fails and lists", () => {
                expect.hasAssertions();

                expect(declined(lockOf([...CLEAN, { dependencies: { foo: "github:owner/foo" }, name: "a", version: "1.0.0" }])).status).toBe(1);
            });

            it("hands over a name or version outside the plain forms", () => {
                expect.hasAssertions();

                declined(lockOf([...CLEAN, { name: "constructor", version: "1.0.0" }]));
                declined(lockOf([...CLEAN, { name: "clean", version: "1.0.0-beta.1+build.5" }]));
            });

            it("hands a text report whose headline would wrap to Node, and answers the JSON report", async () => {
                expect.hasAssertions();

                declined(lockOf(CLEAN), [], { extra: { COLUMNS: "60" } });
                await answered(lockOf(CLEAN), ["--json"], { extra: { COLUMNS: "60" } });
            });

            it.each(DELEGATED_COLOUR_ENVIRONMENTS)("hands the run to Node under %j", (extra) => {
                expect.hasAssertions();

                declined(lockOf(CLEAN), [], { extra });
            });

            // Node's stdout is asynchronous into a pipe and it exits right after writing, so a long report arrives cut short at a length
            // that depends on the reader: the binary leaves it to Node instead of printing it whole.
            it("hands over a report that is longer than Node delivers whole to a pipe", () => {
                expect.hasAssertions();

                refusedOnly(
                    lockOf(
                        BULK.map((name) => {
                            return { name, version: "2.0.0" };
                        }),
                    ),
                    ["--json"],
                );
            });

            it("hands a run outside CI to Node", () => {
                expect.hasAssertions();

                declined(lockOf(CLEAN), [], { ci: false });
            });

            it("hands a workspace that is not pnpm to Node", () => {
                expect.hasAssertions();

                const npm = lockOf(CLEAN);

                delete npm["pnpm-lock.yaml"];
                delete npm["pnpm-workspace.yaml"];
                declined({ ...npm, "package-lock.json": JSON.stringify({ lockfileVersion: 3, name: "root", packages: { "": { name: "root" } } }) });
            });
        });
    });
});
