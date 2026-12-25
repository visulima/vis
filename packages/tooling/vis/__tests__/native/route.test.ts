import { describe, expect, it } from "vitest";

import { routesToNative } from "../../bin/route.mjs";

describe("launcher routing (bin/route.mjs)", () => {
    // The cases both halves agree on live in native/cli/tests/fixtures/routing.json
    // (__tests__/native/routing-fixture.test.ts); what follows is launcher-only.
    // The binary parses every `list` argument list itself (native/cli/src/clap_tree): it answers the plain listing, prints
    // Node's error for what the command does not declare, and hands the rest back to Node before it does anything.
    describe("`vis list` takes any argument list in the context the binary decides", () => {
        const ci = { CI: "1" };

        it.each([
            [["list", "--targets"]],
            [["list", "--format=ndjson"]],
            [["list", "--json", "--format=table"]],
            [["list", "--jsn"]],
            [["list", "--frobnicate"]],
            [["list", "extra"]],
            [["list", "--tag", "x"]],
            [["list", "--cwd", "."]],
            [["list", "--"]],
        ])("routes `vis %j` in CI", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
        });

        it.each([
            ["outside CI", {}, false],
            ["on a terminal", ci, true],
            ["with NODE_ENV=test", { ...ci, NODE_ENV: "test" }, false],
            ["with DEBUG", { ...ci, DEBUG: "1" }, false],
            ["with PAIL_LOG_LEVEL", { ...ci, PAIL_LOG_LEVEL: "error" }, false],
            ["with CEREBRO_OUTPUT_LEVEL", { ...ci, CEREBRO_OUTPUT_LEVEL: "16" }, false],
            ["with FORCE_COLOR and NO_COLOR", { ...ci, FORCE_COLOR: "1", NO_COLOR: "1" }, false],
        ])("keeps `vis list --jsn` in Node %s", (_label: string, environment: Record<string, string>, interactive: boolean) => {
            expect.assertions(1);

            expect(routesToNative(["list", "--jsn"], "linux", environment, "/work/app", interactive)).toBe(false);
        });

        // `bin.ts` turns a colour flag into `NO_COLOR`, which only Node reads, so no argument list with one reaches the binary.
        it.each([["--no-color"], ["--color"], ["--colors"]])("keeps `vis list --jsn %s` in Node", (flag: string) => {
            expect.assertions(1);

            expect(routesToNative(["list", "--jsn", flag], "linux", ci, "/work/app", false)).toBe(false);
        });
    });

    describe("`vis affected` flag shapes (answer in affected.rs)", () => {
        const ci = { CI: "1" };

        it.each([[["affected", "build", "--sparse-checkout"]], [["affected", "build", "--sparse-checkout", "--base=main", "--no-uncommitted"]]])(
            "routes `vis %j` in CI",
            (args: string[]) => {
                expect.assertions(1);

                expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
            },
        );

        it.each([[["affected", "build"]], [["affected", "build", "--base=main"]], [["affected"]]])("keeps `vis %j` in Node: it forwards to `vis run`", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(false);
        });

        it("keeps `--sparse-checkout` in Node outside CI, on a terminal and on Windows", () => {
            expect.assertions(3);

            const args = ["affected", "build", "--sparse-checkout"];

            expect(routesToNative(args, "linux", {}, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", ci, "/work/app", true)).toBe(false);
            expect(routesToNative(args, "win32", ci, "/work/app", false)).toBe(false);
        });
    });

    describe("`vis release status`, `release plan` and `release ci plan` gates (answers in release/status.rs and release/ci_plan.rs)", () => {
        const ci = { CI: "1" };

        it.each([
            [["release", "status"]],
            [["release", "status", "--bump", "major"]],
            [["release", "status", "--filter=@ws/*"]],
            [["release", "status", "--json"]],
            [["release", "status", "--json", "--bump", "major,minor"]],
            [["release", "status", "--bump=patch", "--json", "--filter", "@ws/*", "--channel", "next"]],
            [["release", "plan"]],
            [["release", "plan", "--channel", "next"]],
            [["release", "plan", "--filter=@ws/*", "--channel=feature/x"]],
            [["release", "ci", "plan"]],
        ])("routes `vis %j` in CI", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
        });

        it.each([
            [["release", "status", "--print-config"]],
            [["release", "status", "--bump"]],
            [["release", "status", "--color"]],
            [["release", "status", "--json", "--json"]],
            [["release", "status", "--json=true"]],
            [["release", "status", "--json", "--print-config"]],
            [["release", "status", "--json", "--print-config=debug"]],
            [["release", "status", "--json", "--bump"]],
            [["release", "status", "--json", "--bump", "a", "--bump", "b"]],
            [["release", "status", "--json", "--filter"]],
            [["release", "status", "--json", "extra"]],
            [["release", "plan", "--json"]],
            [["release", "plan", "--bump", "major"]],
            [["release", "plan", "-i"]],
            [["release", "plan", "--interactive"]],
            [["release", "plan", "--write"]],
            [["release", "plan", "--print-config"]],
            [["release", "plan", "--channel", "a", "--channel", "b"]],
            [["release", "ci", "plan", "--print-config"]],
            [["release", "ci", "plan", "--print-config=debug"]],
            [["release", "ci", "plan", "extra"]],
            [["release", "ci", "plan", "--json"]],
            [["release", "ci", "check"]],
        ])("keeps `vis %j` in Node: a shape the binary does not take", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(false);
        });

        it.each([[["release", "status"]], [["release", "status", "--json"]], [["release", "plan"]], [["release", "ci", "plan"]]])("keeps `vis %j` in Node on Windows, on a terminal, outside CI and where output settings or colour variables are unusual", (args: string[]) => {
            expect.assertions(8);

            expect(routesToNative(args, "win32", ci, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", ci, "/work/app", true)).toBe(false);
            expect(routesToNative(args, "linux", {}, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { CI: "0" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, NODE_ENV: "test" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, DEBUG: "vis" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, FORCE_COLOR: "1", NO_COLOR: "1" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, TERM: "ansi-weird" }, "/work/app", false)).toBe(false);
        });
    });

    describe("`vis release check` gate (answer in release/check.rs)", () => {
        const ci = { CI: "1" };

        it.each([[["release", "check"]], [["release", "check", "--no-fail"]]])("routes `vis %j` in CI, also with the static npm token set", (args: string[]) => {
            expect.assertions(2);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
            expect(routesToNative(args, "linux", { ...ci, NPM_TOKEN: "secret" }, "/work/app", false)).toBe(true);
        });

        it.each([
            [["release", "check", "--strict"]],
            [["release", "check", "--strict", "--no-fail"]],
            [["release", "check", "--no-fail", "--strict"]],
            [["release", "check", "--no-fail", "--no-fail"]],
            [["release", "check", "--print-config"]],
            [["release", "check", "--print-config=debug"]],
            [["release", "check", "--hook", "pre-commit"]],
            [["release", "check", "--bogus"]],
            [["release", "check", "extra"]],
            [["release", "check", "--color"]],
        ])("keeps `vis %j` in Node: a shape the binary does not take", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(false);
        });

        it.each([
            ["ACTIONS_ID_TOKEN_REQUEST_URL", { ACTIONS_ID_TOKEN_REQUEST_URL: "https://token.example.test/" }],
            ["NPM_ID_TOKEN", { NPM_ID_TOKEN: "id-token" }],
            ["NPM_ID_TOKEN beside NPM_TOKEN", { NPM_ID_TOKEN: "id-token", NPM_TOKEN: "secret" }],
            ["an empty ACTIONS_ID_TOKEN_REQUEST_URL", { ACTIONS_ID_TOKEN_REQUEST_URL: "" }],
        ])("keeps `vis release check` in Node when the OIDC gate may apply: %s", (_label: string, environment: Record<string, string>) => {
            expect.assertions(1);

            expect(routesToNative(["release", "check"], "linux", { ...ci, ...environment }, "/work/app", false)).toBe(false);
        });

        it("keeps `vis release check` in Node on Windows, on a terminal, outside CI and where output settings or colour variables are unusual", () => {
            expect.assertions(8);

            const args = ["release", "check"];

            expect(routesToNative(args, "win32", ci, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", ci, "/work/app", true)).toBe(false);
            expect(routesToNative(args, "linux", {}, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { CI: "0" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, NODE_ENV: "test" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, DEBUG: "vis" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, FORCE_COLOR: "1", NO_COLOR: "1" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, TERM: "ansi-weird" }, "/work/app", false)).toBe(false);
        });
    });

    describe("`vis release changelog` gate (answer in release/changelog/command.rs)", () => {
        const ci = { CI: "1" };

        it.each([
            [["release", "changelog"]],
            [["release", "changelog", "--json"]],
            [["release", "changelog", "--filter", "@ws/a,b"]],
            [["release", "changelog", "--filter=@ws/*", "--channel=feature/x"]],
            [["release", "changelog", "--channel", "next", "--json", "--filter", "a"]],
        ])("routes `vis %j` in CI, also with the static npm token set", (args: string[]) => {
            expect.assertions(2);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
            expect(routesToNative(args, "linux", { ...ci, NPM_TOKEN: "secret" }, "/work/app", false)).toBe(true);
        });

        it.each([
            [["release", "changelog", "--print-config"]],
            [["release", "changelog", "--print-config=debug"]],
            [["release", "changelog", "--json", "--json"]],
            [["release", "changelog", "--json=true"]],
            [["release", "changelog", "--filter"]],
            [["release", "changelog", "--filter", "a", "--filter", "b"]],
            [["release", "changelog", "--channel"]],
            [["release", "changelog", "--channel", "a", "--channel=b"]],
            [["release", "changelog", "--bump", "major"]],
            [["release", "changelog", "extra"]],
            [["release", "changelog", "--color"]],
        ])("keeps `vis %j` in Node: a shape the binary does not take", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(false);
        });

        it.each([
            ["ACTIONS_ID_TOKEN_REQUEST_URL", { ACTIONS_ID_TOKEN_REQUEST_URL: "https://token.example.test/" }],
            ["NPM_ID_TOKEN", { NPM_ID_TOKEN: "id-token" }],
            ["NPM_ID_TOKEN beside NPM_TOKEN", { NPM_ID_TOKEN: "id-token", NPM_TOKEN: "secret" }],
            ["an empty ACTIONS_ID_TOKEN_REQUEST_URL", { ACTIONS_ID_TOKEN_REQUEST_URL: "" }],
        ])("keeps `vis release changelog` in Node when the OIDC gate may apply: %s", (_label: string, environment: Record<string, string>) => {
            expect.assertions(1);

            expect(routesToNative(["release", "changelog"], "linux", { ...ci, ...environment }, "/work/app", false)).toBe(false);
        });

        it.each([[["release", "changelog"]], [["release", "changelog", "--json"]]])("keeps `vis %j` in Node on Windows, on a terminal, outside CI and where output settings or colour variables are unusual", (args: string[]) => {
            expect.assertions(8);

            expect(routesToNative(args, "win32", ci, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", ci, "/work/app", true)).toBe(false);
            expect(routesToNative(args, "linux", {}, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { CI: "0" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, NODE_ENV: "test" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, DEBUG: "vis" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, FORCE_COLOR: "1", NO_COLOR: "1" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, TERM: "ansi-weird" }, "/work/app", false)).toBe(false);
        });
    });

    describe("`vis release next-version` gate (answer in release/next_version.rs)", () => {
        const ci = { CI: "1" };

        it.each([
            [["release", "next-version"]],
            [["release", "next-version", "--json"]],
            [["release", "next-version", "--package", "@ws/a"]],
            [["release", "next-version", "--package=@ws/a", "--json"]],
            [["release", "next-version", "--channel", "next"]],
            [["release", "next-version", "--channel=feature/x", "--package", "a", "--json"]],
        ])("routes `vis %j` in CI", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
        });

        it.each([
            [["release", "next-version", "--print-config"]],
            [["release", "next-version", "--print-config=debug"]],
            [["release", "next-version", "--first-release"]],
            [["release", "next-version", "--json", "--json"]],
            [["release", "next-version", "--json=true"]],
            [["release", "next-version", "--package"]],
            [["release", "next-version", "--package", "--json"]],
            [["release", "next-version", "--package", "a", "--package", "b"]],
            [["release", "next-version", "--channel"]],
            [["release", "next-version", "--channel", "a", "--channel", "b"]],
            [["release", "next-version", "--no-color"]],
            [["release", "next-version", "--colors"]],
            [["release", "next-version", "extra"]],
        ])("keeps `vis %j` in Node: a shape the binary does not take", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(false);
        });

        it("keeps `release next-version` in Node on Windows, on a terminal, outside CI and where output settings or colour variables are unusual", () => {
            expect.assertions(8);

            const args = ["release", "next-version", "--json"];

            expect(routesToNative(args, "win32", ci, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", ci, "/work/app", true)).toBe(false);
            expect(routesToNative(args, "linux", {}, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { CI: "0" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, NODE_ENV: "test" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, DEBUG: "vis" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, FORCE_COLOR: "1", NO_COLOR: "1" }, "/work/app", false)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, TERM: "ansi-weird" }, "/work/app", false)).toBe(false);
        });

        it("answers the help of every `release` subcommand through the binary and leaves the other shapes to Node", () => {
            expect.assertions(7);

            expect(routesToNative(["release", "--help"], "linux", {}, "/work/app", false)).toBe(true);
            expect(routesToNative(["release", "status", "--help"], "linux", {}, "/work/app", false)).toBe(true);
            expect(routesToNative(["release", "next-version", "--help"], "win32", {}, "/work/app", true)).toBe(true);
            expect(routesToNative(["release", "ci", "plan", "--help"], "linux", {}, "/work/app", false)).toBe(true);
            expect(routesToNative(["release", "status", "--print-config"], "linux", ci, "/work/app", false)).toBe(false);
            expect(routesToNative(["release", "version"], "linux", ci, "/work/app", false)).toBe(false);
            expect(routesToNative(["release", "ci", "check"], "linux", ci, "/work/app", false)).toBe(false);
        });

        it.each([[["release"]], [["release", "--color"]], [["release", "--no-color"]], [["release", "--color", "--no-color"]]])("routes bare `vis %j`: the binary prints the help of the command", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", {}, "/work/app", false)).toBe(true);
        });

        it("keeps bare `vis release` in Node on a terminal, where Node prints its tips around a command it runs", () => {
            expect.assertions(1);

            expect(routesToNative(["release"], "linux", {}, "/work/app", true)).toBe(false);
        });

        it.each([[["release", "--colors"]], [["release", "-color"]], [["release", "--verbose"]], [["release", "--json"]], [["--no-color", "release"]]])("keeps bare `vis %j` in Node: Node reads that argument", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", {}, "/work/app", false)).toBe(false);
        });
    });

    describe("`vis install` flag shapes (plan in install.rs)", () => {
        const ci = { CI: "1" };

        it.each([[["install"]], [["i"]], [["install", "-D", "--silent"]], [["install", "-F", "app", "--filter=lib"]], [["install", "--no-frozen-lockfile", "--lockfile-only", "--offline"]], [["install", "--ci"]], [["i", "--ci", "--silent"]], [["install", "--ci", "--no-frozen-lockfile"]]])(
            "routes `vis %j` in CI",
            (args: string[]) => {
                expect.assertions(1);

                expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
            },
        );

        // The binary reads every argument list itself (native/cli/src/clap_tree) and hands what it does not answer back to Node
        // before it does anything: an unknown option or word, a package name, a repeated or paired flag, a flag it does not
        // reproduce, a global option. (`install` is still Node's where the manager would write the lockfile: see below.)
        it.each([
            [["install", "react"]],
            [["install", "--ci", "--ci"]],
            [["install", "--force", "--force"]],
            [["install", "-D", "--prod"]],
            [["install", "-F"]],
            [["install", "--filter", "-D"]],
            [["install", "--filter="]],
            [["install", "--cwd", "x"]],
            [["install", "--frobnicate"]],
            [["install", "--forse"]],
            [["install", "--offline", "extra", "--frobnicate"]],
            [["install", "--exact"]],
        ])("routes `vis %j` in CI: the binary decides", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
        });

        it.each([
            [["install", "--no-frozen-lockfile"]],
            [["install", "--lockfile-only"]],
            [["install", "--no-frozen-lockfile", "--lockfile-only"]],
            [["install", "--frozen-lockfile", "--no-frozen-lockfile"]],
        ])("keeps `vis %j` in Node: it lets the manager write the lockfile", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(false);
        });

        it("reads the two variables that turn a policy of the lockfile check off, and keeps every other MARSHALL_* variable in Node", () => {
            expect.assertions(3);

            expect(routesToNative(["install"], "linux", { ...ci, MARSHALL_DISABLE_MIN_RELEASE_AGE: "1", MARSHALL_DISABLE_PROVENANCE: "1" }, "/work/app", false)).toBe(true);
            expect(routesToNative(["install"], "linux", { ...ci, MARSHALL_DISABLE_ALL: "1" }, "/work/app", false)).toBe(false);
            expect(routesToNative(["install"], "linux", { ...ci, MARSHALL_DISABLE_TYPOSQUATS: "1" }, "/work/app", false)).toBe(false);
        });

        it("keeps an install that asks the registry in Node when a proxy is set, and an offline one native", () => {
            expect.assertions(2);

            expect(routesToNative(["install"], "linux", { ...ci, HTTPS_PROXY: "http://proxy.example.test:3128" }, "/work/app", false)).toBe(false);
            expect(routesToNative(["install", "--offline"], "linux", { ...ci, HTTPS_PROXY: "http://proxy.example.test:3128" }, "/work/app", false)).toBe(true);
        });

        it("sends an install that checks the lockfile to the binary in CI only, and one with --offline outside CI too", () => {
            expect.assertions(4);

            // Outside CI only a run with `--offline` has been compared with Node's (`plan` in `install.rs`): any other asks the registry.
            expect(routesToNative(["install"], "linux", ci, "/work/app", false)).toBe(true);
            expect(routesToNative(["install"], "linux", {}, "/work/app", false)).toBe(false);
            expect(routesToNative(["i"], "linux", {}, "/work/app", false)).toBe(false);
            expect(routesToNative(["i", "--offline"], "linux", {}, "/work/app", false)).toBe(true);
        });

        it("keeps a plain install in Node on a terminal, on Windows and where output settings could change, and sends --offline to the binary outside CI", () => {
            expect.assertions(5);

            // Outside CI the binary decides what Node prints there that it would not print in CI (`OutsideCi` in `pm_run.rs`).
            expect(routesToNative(["install", "--offline"], "linux", {}, "/work/app", false)).toBe(true);
            expect(routesToNative(["install"], "linux", ci, "/work/app", true)).toBe(false);
            expect(routesToNative(["install"], "win32", ci, "/work/app", false)).toBe(false);
            expect(routesToNative(["install"], "linux", { ...ci, MARSHALL_DISABLE_ALL: "1" }, "/work/app", false)).toBe(false);
            expect(routesToNative(["install"], "linux", { ...ci, VIS_INSTALLER: "npm" }, "/work/app", false)).toBe(false);
        });
    });

    describe("`vis update` flag shapes (plan in update.rs)", () => {
        const ci = { CI: "1" };
        const preview = ["--dry-run", "--no-catalog"];

        it.each([
            [["update", "react", ...preview, "--format", "json", "-y"]],
            [["up", "react", ...preview, "--target=minor", "--no-install", "--security"]],
            [["update", "react", ...preview, "-t", "latest", "--peer", "--changelog", "--prerelease", "-l"]],
            [["update", "-L"]],
            [["up", "--latest", "-r", "--filter", "app"]],
            [["update", "--target=latest", "--format", "json"]],
            [["update", ...preview, "--no-actions", "--no-docker", "--no-gitlab"]],
            [["up", ...preview, "--no-gitlab", "--no-docker", "--no-actions", "-L", "-r"]],
            [["update", "--rollback"]],
            [["up", "--rollback", "-r", "--filter", "app"]],
            [["update", "--rollback", "--dry-run", "-L", "-y"]],
        ])("routes `vis %j` in CI", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
        });

        it.each([
            [["update", "react", ...preview, "--target", "major"]],
            [["update", "react", ...preview, "--target"]],
            [["update", "react", ...preview, "--target", "minor", "-L"]],
            [["update", "react", ...preview, "-t=latest"]],
            [["update", "react", ...preview, "--format", "yaml"]],
            [["update", "react", ...preview, "--format", "json", "--format=table"]],
            [["update", "react", ...preview, "--install", "--no-install"]],
            [["update", "react", ...preview, "-y", "--yes"]],
            [["update"]],
            [["update", "-r"]],
            [["update", "react", "-L"]],
            [["update", "-L", "--dry-run"]],
            [["update", "-L", "-y"]],
            [["update", "-L", "-i"]],
            [["update", "--target", "minor"]],
            [["update", "--target", "latest", "-L"]],
            [["update", "-L", "-D", "-P"]],
            [["update", ...preview]],
            [["update", ...preview, "--no-actions", "--no-docker"]],
            [["update", ...preview, "--no-gitlab"]],
            [["update", "--dry-run", "--no-actions", "--no-docker", "--no-gitlab"]],
            [["update", ...preview, "--no-actions", "--no-actions", "--no-docker", "--no-gitlab"]],
            [["update", "--rollback", "react"]],
            [["update", "--rollback", "--rollback"]],
            [["update", "--rollback", "-i"]],
            [["update", "--rollback=true"]],
            [["update", "--rollback", "-D", "-P"]],
            [["update", "--rollback", "-L", "--target", "latest"]],
        ])("keeps `vis %j` in Node", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(false);
        });

        it("keeps a blanket --latest in Node where its coloured refusal could differ", () => {
            expect.assertions(6);

            expect(routesToNative(["update", "-L"], "linux", { ...ci, FORCE_COLOR: "1" }, "/work/app", false)).toBe(false);
            expect(routesToNative(["update", "-L"], "linux", { ...ci, GITHUB_ACTIONS: "true" }, "/work/app", false)).toBe(false);
            expect(routesToNative(["update", "-L"], "linux", { ...ci, TERM: "xterm-256color" }, "/work/app", false)).toBe(false);
            expect(routesToNative(["update", "-L"], "linux", { ...ci, TERM: "dumb" }, "/work/app", false)).toBe(true);
            expect(routesToNative(["update", "-L"], "win32", ci, "/work/app", false)).toBe(false);
            expect(routesToNative(["update", "-L"], "linux", ci, "/work/app", true)).toBe(false);
        });

        it("keeps a rollback in Node on Windows, on a terminal and where output settings could change, and sends it to the binary outside CI", () => {
            expect.assertions(4);

            expect(routesToNative(["update", "--rollback"], "win32", ci, "/work/app", false)).toBe(false);
            expect(routesToNative(["update", "--rollback"], "linux", ci, "/work/app", true)).toBe(false);
            expect(routesToNative(["update", "--rollback"], "linux", {}, "/work/app", false)).toBe(true);
            expect(routesToNative(["update", "--rollback"], "linux", { ...ci, NODE_ENV: "test" }, "/work/app", false)).toBe(false);
        });

        it("keeps the preview in Node on Windows and on a terminal, and sends it to the binary outside CI", () => {
            expect.assertions(3);

            expect(routesToNative(["update", "react", ...preview, "--format", "json"], "win32", ci, "/work/app", false)).toBe(false);
            expect(routesToNative(["update", "react", ...preview, "--format", "json"], "linux", ci, "/work/app", true)).toBe(false);
            expect(routesToNative(["update", "react", ...preview, "--format", "json"], "linux", {}, "/work/app", false)).toBe(true);
        });
    });

    describe("`vis add` flag shapes (plan in add.rs)", () => {
        const ci = { CI: "1" };
        const flag = "--no-marshall-check";

        it.each([
            [["add", "react", flag]],
            [["add", flag, "react", "@scope/pkg@^1.2.0", "alias@npm:real@1"]],
            [["add", "react", "-D", "lodash", "-E", flag]],
            [["add", "react", flag, "-F", "app", "--filter=lib"]],
            [["add", "react", "-g", "-w", "-O", "-P", "--workspace", "--run-scripts", "--no-socket-check", "--no-typosquat-check", flag]],
            // Without the flag the binary runs the marshall check itself.
            [["add", "react"]],
            [["add", "react@18.2.0", "-D", "@scope/pkg@^1.2.0"]],
        ])("routes `vis %j` in CI", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
        });

        // The binary reads every argument list itself (native/cli/src/clap_tree) and hands what it does not answer back to Node
        // before it starts the manager: no package, an unknown option or word, a package after a filter, a repeated flag, a flag
        // it does not reproduce, a package that is no plain `name[@spec]`.
        it.each([
            [["add"]],
            [["add", flag]],
            [["add", "-D", flag]],
            [["add", "-F", "app", "react", flag]],
            [["add", "--filter=app", "react", flag]],
            [["add", "react", flag, "-F", "app", "lodash"]],
            [["add", "react", flag, "-F"]],
            [["add", "react", flag, "-D", "-D"]],
            [["add", "react", flag, flag]],
            [["add", "react", flag, "-r"]],
            [["add", "react", flag, "--to", "web"]],
            [["add", "react", flag, "--auto-install-peers"]],
            [["add", "react", flag, "--save-types"]],
            [["add", "react", flag, "--exact=true"]],
            [["add", "react", flag, "--"]],
            [["add", "./local", flag]],
            [["add", "react@", flag]],
            [["add", "git+https://example.test/a.git", flag]],
            [["add", "react", flag, "--frobnicate"]],
            [["add", "react", flag, "--exat"]],
            [["add", "--frobnicate", "react", flag]],
        ])("routes `vis %j` in CI: the binary decides", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
        });

        it("reads the MARSHALL_DISABLE_* variables of the marshalls the check runs, and keeps every other MARSHALL_* variable in Node", () => {
            expect.assertions(6);

            const add = ["add", "react@18.2.0"];

            expect(routesToNative(add, "linux", { ...ci, MARSHALL_DISABLE_AUTHOR: "1", MARSHALL_DISABLE_EXPIRED_DOMAINS: "1" }, "/work/app", false)).toBe(true);
            expect(routesToNative(add, "linux", { ...ci, MARSHALL_DISABLE_NEW_BIN: "0" }, "/work/app", false)).toBe(true);

            for (const variable of ["MARSHALL_DISABLE_ALL", "MARSHALL_DISABLE_TYPOSQUATS", "MARSHALL_DISABLE_SOCKET", "MARSHALL_OTHER"]) {
                expect(routesToNative(add, "linux", { ...ci, [variable]: "1" }, "/work/app", false)).toBe(false);
            }
        });

        it("keeps the check's requests where fetch would go: a proxy or CA setting keeps the add in Node, unless there is no check", () => {
            expect.assertions(3);

            expect(routesToNative(["add", "react"], "linux", { ...ci, HTTPS_PROXY: "http://proxy.test:3128" }, "/work/app", false)).toBe(false);
            expect(routesToNative(["add", "react"], "linux", { ...ci, NODE_EXTRA_CA_CERTS: "/ca.pem" }, "/work/app", false)).toBe(false);
            expect(routesToNative(["add", "react", flag], "linux", { ...ci, HTTPS_PROXY: "http://proxy.test:3128" }, "/work/app", false)).toBe(true);
        });

        it("keeps the add in Node on a terminal, on Windows and where output settings could change, and sends it to the binary outside CI", () => {
            expect.assertions(6);

            const add = ["add", "react", flag];

            expect(routesToNative(add, "linux", {}, "/work/app", false)).toBe(true);
            expect(routesToNative(add, "linux", ci, "/work/app", true)).toBe(false);
            expect(routesToNative(add, "win32", ci, "/work/app", false)).toBe(false);
            expect(routesToNative(add, "linux", { ...ci, GITHUB_ACTIONS: "true" }, "/work/app", false)).toBe(false);
            expect(routesToNative(add, "linux", { ...ci, MARSHALL_DISABLE_ALL: "1" }, "/work/app", false)).toBe(false);
            expect(routesToNative(add, "linux", { ...ci, VIS_INSTALLER: "npm" }, "/work/app", false)).toBe(false);
        });

        it("sends the add that runs the marshall check to the binary in CI only", () => {
            expect.assertions(3);

            expect(routesToNative(["add", "react"], "linux", ci, "/work/app", false)).toBe(true);
            expect(routesToNative(["add", "react"], "linux", {}, "/work/app", false)).toBe(false);
            expect(routesToNative(["add", "react", flag], "linux", {}, "/work/app", false)).toBe(true);
        });
    });

    describe("`vis info` / `vis view` flag shapes (plan in info.rs)", () => {
        const ci = { CI: "1", COLUMNS: "80" };

        it.each([
            [["info", "react"]],
            [["view", "react", "version", "--json"]],
            [["info", "--json", "@scope/pkg@^1.2.0", "dist.tarball", "dist-tags.latest"]],
        ])("routes `vis %j` in CI", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
        });

        it.each([
            [["info"]],
            [["info", "--json"]],
            [["info", "react", "--json", "--json"]],
            [["info", "react", "--registry=https://x.test"]],
            [["info", "react", "--"]],
            [["info", "react", "-x"]],
            [["info", "react", "18"]],
            [["info", "react", "true"]],
            [["info", "react", ""]],
            [["info", "-rf"]],
            [["info", "./local"]],
        ])("keeps `vis %j` in Node", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(false);
        });

        it("keeps the view in Node outside CI, on a terminal, on Windows and where output settings could change", () => {
            expect.assertions(6);

            const info = ["info", "react"];

            expect(routesToNative(info, "linux", {}, "/work/app", false)).toBe(false);
            expect(routesToNative(info, "linux", ci, "/work/app", true)).toBe(false);
            expect(routesToNative(info, "win32", ci, "/work/app", false)).toBe(false);
            expect(routesToNative(info, "linux", { ...ci, DEBUG: "*" }, "/work/app", false)).toBe(false);
            expect(routesToNative(info, "linux", { ...ci, VIS_INSTALLER: "npm" }, "/work/app", false)).toBe(false);
            expect(routesToNative(info, "linux", { ...ci, CEREBRO_OUTPUT_LEVEL: "1" }, "/work/app", false)).toBe(false);
        });
    });

    describe("`vis dlx` flag shapes (plan in dlx.rs)", () => {
        it.each([
            [["dlx", "--no-info", "cowsay"]],
            [["dlx", "--no-info", "cowsay", "hi", "--silent", "-y"]],
            [["dlx", "--no-info", "-p", "lolcatjs", "-s", "cowsay"]],
            [["dlx", "--no-info", "-p", "a", "-p", "b", "--shell-mode", "echo hi"]],
            [["dlx", "--no-info", "--offline", "@scope/pkg@^1", "a", "b"]],
            [["dlx", "-c", "echo hi"]],
            [["dlx", "./local.js", "a"]],
            [["dlx", "git+https://example.test/a.git"]],
            [["dlx", "npm:cowsay@1"]],
            [["dlx", "-p", "./local.tgz", "-c", "echo hi"]],
            // The first-run gate is the binary's to decide: it does nothing with `--yes`, in CI and off a terminal, and on a
            // terminal it answers only for a version that was approved.
            [["dlx", "cowsay"]],
            [["dlx", "--yes", "cowsay"]],
            [["dlx", "cowsay", "-y"]],
            [["dlx", "-p", "lolcatjs", "-c", "echo hi"]],
            [["dlx", "-p", "lolcatjs", "-c", "./local.js"]],
        ])("routes `vis %j`, whatever the terminal and CI", (args: string[]) => {
            expect.assertions(3);

            expect(routesToNative(args, "linux", {}, "/work/app", false)).toBe(true);
            expect(routesToNative(args, "linux", { CI: "1" }, "/work/app", true)).toBe(true);
            expect(routesToNative(args, "linux", { COLUMNS: "20", FORCE_COLOR: "1" }, "/work/app", false)).toBe(true);
        });

        // Any argument list reaches the binary, which reads it with the manifest's tree and hands what it does not answer to Node
        // before anything runs: `--info` (the panel Node renders), a missing package, a `--`, an option the command does not know
        // (Node drops it), a bundle, a repeated flag, a value on a flag, a global option.
        it.each([
            [["dlx", "--info", "cowsay"]],
            [["dlx"]],
            [["dlx", "--no-info"]],
            [["dlx", "--no-info", "cowsay", "--"]],
            [["dlx", "--no-info", "cowsay", "--version"]],
            [["dlx", "--no-info", "cowsay", "-x"]],
            [["dlx", "--no-info", "cowsay", "--frobnicate"]],
            [["dlx", "--no-info", "--frobnicate", "cowsay", "hi"]],
            [["dlx", "--no-info", "-sc", "echo"]],
            [["dlx", "--no-info", "cowsay", "-s", "-s"]],
            [["dlx", "--no-info", "-p", "a", "b", "c"]],
            [["dlx", "--no-info", "-p", "a", "cowsay"]],
            [["dlx", "--no-info", "--package=a", "-c", "x"]],
            [["dlx", "--no-info", "-p", "-c", "x"]],
            [["dlx", "--no-info", "cowsay", "--yes=false"]],
            [["dlx", "--no-info", "cowsay", "--verbose"]],
        ])("routes `vis %j` to the binary, which hands it to Node", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", {}, "/work/app", false)).toBe(true);
        });

        // `bin.ts` turns a colour flag into `NO_COLOR` for the package, which only Node reads.
        it.each([[["dlx", "--no-info", "cowsay", "--no-color"]], [["dlx", "--color", "--no-info", "cowsay"]]])("keeps `vis %j` in Node", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", {}, "/work/app", false)).toBe(false);
        });

        it("keeps the dlx in Node on Windows and where the environment changes the installer or Node's output", () => {
            expect.assertions(8);

            const dlx = ["dlx", "--no-info", "cowsay"];

            expect(routesToNative(dlx, "win32", {}, "/work/app", false)).toBe(false);
            expect(routesToNative(dlx, "linux", { VIS_INSTALLER: "npm" }, "/work/app", false)).toBe(false);
            expect(routesToNative(dlx, "linux", { VIS_RUNTIME: "bun" }, "/work/app", false)).toBe(false);
            expect(routesToNative(dlx, "linux", { DEBUG: "*" }, "/work/app", false)).toBe(false);
            expect(routesToNative(dlx, "linux", { CEREBRO_OUTPUT_LEVEL: "1" }, "/work/app", false)).toBe(false);
            expect(routesToNative(dlx, "linux", { FORCE_COLOR: "1", NO_COLOR: "1" }, "/work/app", false)).toBe(false);
            expect(routesToNative(dlx, "linux", { FORCE_COLOR: "1", NODE_DISABLE_COLORS: "1" }, "/work/app", false)).toBe(false);
            expect(routesToNative(["dlx", "--help"], "win32", {}, "/work/app", false)).toBe(true);
        });
    });

    describe("`vis clean` flag shapes (plan in clean.rs)", () => {
        const ci = { CI: "1" };

        it("routes `vis clean -l --dry-run` in CI", () => {
            expect.assertions(1);

            expect(routesToNative(["clean", "-l", "--dry-run"], "linux", ci, "/work/app", false)).toBe(true);
        });

        it("delegates `vis clean --empty-packages`", () => {
            expect.assertions(1);

            expect(routesToNative(["clean", "--empty-packages"], "linux", ci, "/work/app", false)).toBe(false);
        });
    });

    describe("`vis security verify-lockfile` flag shapes (parse in security_verify_lockfile.rs)", () => {
        const ci = { CI: "1" };
        const root = "/work/app";
        // `root` holds the only root marker, so a working directory below it is not the workspace root.
        const route = (args: string[], environment: Record<string, string> = ci, cwd = root) =>
            routesToNative(["security", "verify-lockfile", ...args], "linux", environment, cwd, false, (directory: string) => directory === root);

        it.each([[[]], [["--json"]], [["--offline"]], [["--offline", "--json"]], [["--json", "--offline"]]])("routes `vis security verify-lockfile %j` in CI", (args: string[]) => {
            expect.assertions(1);

            expect(route(args)).toBe(true);
        });

        it.each([[["--offline", "--offline"]], [["--json", "--json"]], [["--offline=true"]], [["--no-offline"]], [["--offline", "extra"]], [["--cwd", "."]], [["--"]]])("delegates `vis security verify-lockfile %j`", (args: string[]) => {
            expect.assertions(1);

            expect(route(args)).toBe(false);
        });

        // The registry is asked unless `--offline`, so a variable that changes how Node's `fetch` reaches it decides.
        it.each([{ HTTPS_PROXY: "x" }, { http_proxy: "x" }, { ALL_PROXY: "x" }, { NODE_USE_ENV_PROXY: "1" }, { NODE_EXTRA_CA_CERTS: "x" }, { SSL_CERT_FILE: "x" }, { SSL_CERT_DIR: "x" }, { NODE_TLS_REJECT_UNAUTHORIZED: "0" }, { NODE_OPTIONS: "--no-warnings" }])(
            "delegates a run that asks the registry under %j, and answers one that does not",
            (extra: Record<string, string>) => {
                expect.assertions(4);

                expect(route([], { ...ci, ...extra })).toBe(false);
                expect(route(["--json"], { ...ci, ...extra })).toBe(false);
                expect(route(["--offline"], { ...ci, ...extra })).toBe(true);
                expect(route(["--offline", "--json"], { ...ci, ...extra })).toBe(true);
            },
        );

        it("answers the text form only where pail's layout is decided by the environment", () => {
            expect.assertions(3);

            expect(route([], { ...ci, TERM: "xterm-ghostty-wide" })).toBe(false);
            expect(route(["--json"], { ...ci, TERM: "xterm-ghostty-wide" })).toBe(true);
            expect(route([], { ...ci, TERM: "xterm-256color" })).toBe(true);
        });

        it.each([[{}], [{ CI: "1", NODE_ENV: "test" }], [{ CI: "1", DEBUG: "1" }], [{ CI: "1", PAIL_LOG_LEVEL: "error" }], [{ CI: "1", FORCE_COLOR: "1", NO_COLOR: "1" }]])("delegates the environment %j", (environment: Record<string, string>) => {
            expect.assertions(2);

            expect(route([], environment)).toBe(false);
            expect(route(["--json"], environment)).toBe(false);
        });

        it("delegates a working directory below the workspace root", () => {
            expect.assertions(1);

            expect(route([], ci, "/work/app/packages/a")).toBe(false);
        });

        it("delegates on Windows and in a terminal, whatever the flags", () => {
            expect.assertions(4);

            for (const args of [[], ["--json"]]) {
                expect(routesToNative(["security", "verify-lockfile", ...args], "win32", ci, root, false, (directory: string) => directory === root)).toBe(false);
                expect(routesToNative(["security", "verify-lockfile", ...args], "linux", ci, root, true, (directory: string) => directory === root)).toBe(false);
            }
        });
    });

    describe("`vis security keys-refresh` flag shapes (parse in keys_refresh.rs)", () => {
        const ci = { CI: "1" };
        const root = "/work/app";
        const route = (args: string[], environment: Record<string, string> = ci, cwd = root) =>
            routesToNative(["security", "keys-refresh", ...args], "linux", environment, cwd, false, (directory: string) => directory === root);

        it.each([[[]], [["--json"]], [["--clear"]], [["--json", "--clear"]], [["--clear", "--json"]]])("routes `vis security keys-refresh %j` in CI", (args: string[]) => {
            expect.assertions(1);

            expect(route(args)).toBe(true);
        });

        it.each([[["--json", "--json"]], [["--clear", "--clear"]], [["--json=true"]], [["--cwd", "."]], [["extra"]], [["--"]]])("delegates `vis security keys-refresh %j`", (args: string[]) => {
            expect.assertions(1);

            expect(route(args)).toBe(false);
        });

        it("answers the text form only where pail's layout is decided by the environment", () => {
            expect.assertions(4);

            expect(route([], { ...ci, TERM: "xterm-ghostty-wide" })).toBe(false);
            expect(route(["--clear"], { ...ci, TERM: "xterm-ghostty-wide" })).toBe(false);
            expect(route(["--json"], { ...ci, TERM: "xterm-ghostty-wide" })).toBe(true);
            expect(route([], { ...ci, TERM: "xterm-256color" })).toBe(true);
        });

        it("delegates on Windows and in a terminal, whatever the flags", () => {
            expect.assertions(6);

            for (const args of [[], ["--clear"], ["--json"]]) {
                expect(routesToNative(["security", "keys-refresh", ...args], "win32", ci, root, false, (directory: string) => directory === root)).toBe(false);
                expect(routesToNative(["security", "keys-refresh", ...args], "linux", ci, root, true, (directory: string) => directory === root)).toBe(false);
            }
        });

        it.each([{ HTTPS_PROXY: "x" }, { NODE_EXTRA_CA_CERTS: "x" }, { NODE_OPTIONS: "--no-warnings" }])("delegates every form under %j", (extra: Record<string, string>) => {
            expect.assertions(2);

            expect(route([], { ...ci, ...extra })).toBe(false);
            expect(route(["--clear", "--json"], { ...ci, ...extra })).toBe(false);
        });
    });

    describe("`vis secrets` flag shapes (parse in secrets/mod.rs)", () => {
        const ci = { CI: "1" };
        const root = "/work/app";
        // `root` holds the only root marker, so a working directory below it is not the workspace root.
        const route = (args: string[], environment: Record<string, string> = ci, cwd = root) =>
            routesToNative(["secrets", ...args], "linux", environment, cwd, false, (directory: string) => directory === root);

        it.each([[["--format", "json"]], [["--format=sarif"]], [["--quiet"]], [["--quiet", "--format", "json"]], [["--format", "json", "--baseline", "b.json"]], [["--baseline=b.json", "--quiet"]]])(
            "routes `vis secrets %j` in CI",
            (args: string[]) => {
                expect.assertions(1);

                expect(route(args)).toBe(true);
            },
        );

        // Any argument list goes to the binary in this context: it parses them with the tree `manifest.json` describes and hands
        // every shape it does not answer back to Node before it scans anything.
        it.each([[[]], [["--format", "text"]], [["--format", "csv"]], [["--format"]], [["--format", "--quiet"]], [["--format", "json", "--format", "json"]], [["--quiet", "--quiet"]], [["--baseline"]], [["--format", "json", "--baseline="]], [["--format", "json", "--no-redact"]], [["--format", "json", "src"]], [["--staged"]], [["--quiet", "--frobnicate"]]])(
            "routes `vis secrets %j` to the binary, which decides",
            (args: string[]) => {
                expect.assertions(1);

                expect(route(args)).toBe(true);
            },
        );

        it.each([[["--quiet", "--no-color"]], [["--format", "json", "--color"]]])("delegates `vis secrets %j`, whose colour flag only Node reads", (args: string[]) => {
            expect.assertions(1);

            expect(route(args)).toBe(false);
        });

        // Outside CI, off a terminal, where Node would not stop at its first-run prompt, the binary answers too (`firstRunIsQuiet`).
        it("routes a JSON scan outside CI when stdin is not a terminal, and delegates it when stdin is one", () => {
            expect.assertions(3);

            const outside = (stdinIsTerminal: boolean, environment: Record<string, string> = {}) =>
                routesToNative(["secrets", "--format", "json"], "linux", environment, root, false, (directory: string) => directory === root, undefined, stdinIsTerminal);

            expect(outside(false)).toBe(true);
            expect(outside(true)).toBe(false);
            expect(outside(true, ci)).toBe(true);
        });

        it.each([[{ CI: "1", NODE_ENV: "test" }], [{ CI: "1", NODE_ENV: "debug" }], [{ CI: "1", DEBUG: "1" }], [{ CI: "1", PAIL_LOG_LEVEL: "error" }], [{ CEREBRO_OUTPUT_LEVEL: "16", CI: "1" }], [{ CI: "1", FORCE_COLOR: "1", NO_COLOR: "1" }]])(
            "delegates a JSON scan in the environment %j",
            (environment: Record<string, string>) => {
                expect.assertions(1);

                expect(route(["--format", "json"], environment)).toBe(false);
            },
        );

        it("delegates from a directory below the workspace root, and from one that is not the inherited root", () => {
            expect.assertions(3);

            expect(route(["--format", "json"], ci, `${root}/packages/a`)).toBe(false);
            expect(route(["--format", "json"], { ...ci, VIS_MONOREPO_ROOT: "/work/other" })).toBe(false);
            expect(route(["--format", "json"], { ...ci, VIS_MONOREPO_ROOT: root })).toBe(true);
        });

        it("delegates on a terminal and on Windows", () => {
            expect.assertions(2);

            expect(routesToNative(["secrets", "--format", "json"], "linux", ci, root, true, (directory: string) => directory === root)).toBe(false);
            expect(routesToNative(["secrets", "--format", "json"], "win32", ci, root, false, (directory: string) => directory === root)).toBe(false);
        });

        it("renders the help surface natively on every platform", () => {
            expect.assertions(2);

            expect(routesToNative(["secrets", "--help"], "linux")).toBe(true);
            expect(routesToNative(["secrets", "--help"], "win32")).toBe(true);
        });
    });

    describe("`vis init` flag shapes (parse in init.rs)", () => {
        const ci = { CI: "1" };
        const root = "/work/app";
        // `root` holds the only root marker, so a working directory below it is not the workspace root.
        const route = (args: string[], environment: Record<string, string> = ci, cwd = root) =>
            routesToNative(["init", ...args], "linux", environment, cwd, false, (directory: string) => directory === root);

        it.each([
            [[]],
            [["--no-interactive"]],
            [["--schema"]],
            [["--force"]],
            [["--agent"]],
            [["--sync-native"]],
            [["--editor", "vscode"]],
            [["--editor=vscode"]],
            [["--force", "--agent", "--editor", "vscode", "--sync-native", "--no-interactive"]],
            [["--sync-native", "--editor=vscode", "--force"]],
        ])("routes `vis init %j` in CI", (args: string[]) => {
            expect.assertions(1);

            expect(route(args)).toBe(true);
        });

        it.each([
            [["--yes"]],
            [["--interactive"]],
            [["--force", "--force"]],
            [["--editor"]],
            [["--editor", "zed"]],
            [["--editor=zed"]],
            [["--editor", "vscode", "--editor=vscode"]],
            [["--force=true"]],
            [["--no-force"]],
            [["--agent=false"]],
            [["extra"]],
            [["--"]],
            [["--cwd", "."]],
        ])("delegates `vis init %j`", (args: string[]) => {
            expect.assertions(1);

            expect(route(args)).toBe(false);
        });

        it.each([[{}], [{ CI: "1", NODE_ENV: "test" }], [{ CI: "1", NODE_ENV: "debug" }], [{ CI: "1", DEBUG: "1" }], [{ CI: "1", PAIL_LOG_LEVEL: "error" }], [{ CEREBRO_OUTPUT_LEVEL: "16", CI: "1" }], [{ CI: "1", FORCE_COLOR: "1", NO_COLOR: "1" }], [{ CI: "1", TERM: "iTerm.app" }]])(
            "delegates `vis init` in the environment %j",
            (environment: Record<string, string>) => {
                expect.assertions(1);

                expect(route([], environment)).toBe(false);
            },
        );

        it("delegates from a directory below the workspace root, and from one that is not the inherited root", () => {
            expect.assertions(3);

            expect(route([], ci, `${root}/packages/a`)).toBe(false);
            expect(route([], { ...ci, VIS_MONOREPO_ROOT: "/work/other" })).toBe(false);
            expect(route([], { ...ci, VIS_MONOREPO_ROOT: root })).toBe(true);
        });

        it("delegates a colour flag, a terminal and Windows", () => {
            expect.assertions(3);

            expect(route(["--no-color"])).toBe(false);
            expect(routesToNative(["init"], "linux", ci, root, true, (directory: string) => directory === root)).toBe(false);
            expect(routesToNative(["init"], "win32", ci, root, false, (directory: string) => directory === root)).toBe(false);
        });

        it("renders the help surface natively on every platform", () => {
            expect.assertions(2);

            expect(routesToNative(["init", "--help"], "linux")).toBe(true);
            expect(routesToNative(["init", "--help"], "win32")).toBe(true);
        });
    });

    describe("`vis sync ci-workflow` flag shapes (parse in ci_workflow/mod.rs)", () => {
        const ci = { CI: "1" };
        const root = "/work/app";
        const route = (args: string[], environment: Record<string, string> = ci, cwd = root) =>
            routesToNative(["sync", "ci-workflow", ...args], "linux", environment, cwd, false, (directory: string) => directory === root);

        it.each([[[]], [["--check"]], [["--provider=github"]], [["--provider", "github,gitlab"]], [["--provider=github", "--provider=gitlab", "--check"]], [["--check", "--provider", "gitlab"]]])(
            "routes `vis sync ci-workflow %j` in CI",
            (args: string[]) => {
                expect.assertions(1);

                expect(route(args)).toBe(true);
            },
        );

        it.each([[["--check", "--check"]], [["--provider"]], [["--provider="]], [["--provider", "--check"]], [["--format=json"]], [["extra"]], [["--check=false"]]])(
            "delegates `vis sync ci-workflow %j`",
            (args: string[]) => {
                expect.assertions(1);

                expect(route(args)).toBe(false);
            },
        );

        it.each([[{}], [{ CI: "1", NODE_ENV: "test" }], [{ CI: "1", NODE_ENV: "debug" }], [{ CI: "1", DEBUG: "1" }], [{ CI: "1", PAIL_LOG_LEVEL: "error" }], [{ CEREBRO_OUTPUT_LEVEL: "16", CI: "1" }], [{ CI: "1", FORCE_COLOR: "1", NO_COLOR: "1" }]])(
            "delegates in the environment %j",
            (environment: Record<string, string>) => {
                expect.assertions(1);

                expect(route(["--check"], environment)).toBe(false);
            },
        );

        it("delegates from a directory below the workspace root, on a terminal and on Windows, and leaves the other kinds to Node", () => {
            expect.assertions(5);

            expect(route([], ci, `${root}/packages/a`)).toBe(false);
            expect(routesToNative(["sync", "ci-workflow"], "linux", ci, root, true, (directory: string) => directory === root)).toBe(false);
            expect(routesToNative(["sync", "ci-workflow"], "win32", ci, root, false, (directory: string) => directory === root)).toBe(false);
            expect(routesToNative(["sync", "codeowners"], "linux", ci, root, false, (directory: string) => directory === root)).toBe(false);
            expect(routesToNative(["sync", "ci-workflow", "--help"], "win32")).toBe(true);
        });
    });

    describe("`vis ignore` gate (native_context in ignore.rs)", () => {
        const cwd = "/work/app";
        const ciEnvironment = { CI: "1", PATH: "/usr/bin", VIS_MONOREPO_ROOT: cwd };
        // Directories that hold a root marker. Only `cwd` by default, so the working directory is the root.
        const route = (args: string[], overrides: Partial<{ cwd: string; environment: Record<string, string>; markers: string[]; stdinIsTerminal: boolean }> = {}) => {
            const markedDirectories = new Set(overrides.markers ?? [cwd]);

            return routesToNative(
                args,
                "linux",
                overrides.environment ?? ciEnvironment,
                overrides.cwd ?? cwd,
                false,
                (directory: string) => markedDirectories.has(directory),
                undefined,
                overrides.stdinIsTerminal ?? false,
            );
        };

        it.each([
            ["VIS_MONOREPO_ROOT is another directory", { CI: "1", VIS_MONOREPO_ROOT: "/work" }],
            ["FORCE_COLOR and NO_COLOR are both set", { CI: "1", FORCE_COLOR: "1", NO_COLOR: "1", VIS_MONOREPO_ROOT: cwd }],
            ["a PM2 process runs it without CI set", { CONTINUOUS_INTEGRATION: "1", PM2_HOME: "/home/pm2", pm_id: "0", VIS_MONOREPO_ROOT: cwd }],
        ])("delegates `vis ignore` in Node when %s", (_label: string, environment: Record<string, string>) => {
            expect.assertions(1);

            expect(route(["ignore"], { environment })).toBe(false);
        });

        // Outside CI, off a terminal, Node prints what it prints in CI plus one first-run warning on stderr for a root with no config,
        // which the binary leaves out; with a terminal on stdin Node asks to create the config, which only Node can do.
        it.each([
            ["CI is 0", { CI: "0", VIS_MONOREPO_ROOT: cwd }],
            ["CI is false", { CI: "false", VIS_MONOREPO_ROOT: cwd }],
            ["CI is unset", { VIS_MONOREPO_ROOT: cwd }],
        ])("routes `vis ignore` when %s and stdin is not a terminal, and delegates it when stdin is one", (_label: string, environment: Record<string, string>) => {
            expect.assertions(3);

            expect(route(["ignore"], { environment })).toBe(true);
            expect(route(["ignore"], { environment, stdinIsTerminal: true })).toBe(false);
            expect(route(["ignore"], { environment: { ...environment, CI: "1" }, stdinIsTerminal: true })).toBe(true);
        });

        it.each([
            ["VIS_MONOREPO_ROOT is unset", { CI: "1" }],
            ["VIS_MONOREPO_ROOT is empty", { CI: "1", VIS_MONOREPO_ROOT: "" }],
        ])("routes `vis ignore` when %s, since the gate computes the root itself", (_label: string, environment: Record<string, string>) => {
            expect.assertions(1);

            expect(route(["ignore"], { environment })).toBe(true);
        });

        it.each([
            ["an ancestor holds a marker", { markers: [cwd, "/work"] }],
            ["the filesystem root holds a marker", { markers: [cwd, "/"] }],
            ["the working directory holds no marker", { markers: ["/work"] }],
            ["no directory holds a marker", { markers: [] }],
        ])("delegates `vis ignore` in Node when %s", (_label: string, overrides: { markers: string[] }) => {
            expect.assertions(1);

            expect(route(["ignore"], overrides)).toBe(false);
        });

        it("routes whatever TERM is, since it prints no pail line whose width could change", () => {
            expect.assertions(2);

            expect(route(["ignore"], { environment: { ...ciEnvironment, TERM: "dumb" } })).toBe(true);
            expect(route(["ignore"], { environment: { ...ciEnvironment, TERM: "xterm-mono" } })).toBe(true);
        });

        it("accepts CONTINUOUS_INTEGRATION as a CI context, as the binary does", () => {
            expect.assertions(1);

            expect(route(["ignore"], { environment: { CONTINUOUS_INTEGRATION: "true", VIS_MONOREPO_ROOT: cwd } })).toBe(true);
        });
    });

    it.each([
        [["cache"], true],
        [["cache", "--help"], true],
        [["cache", "list", "--help"], true],
        // Only the plain shapes are the binary's; any other flag is Node's, which prints the same listing.
        [["cache", "--no-color"], false],
    ])("routes the `cache` group `vis %j` to native: %s", (args: string[], expected: boolean) => {
        expect.assertions(1);

        expect(routesToNative(args, "linux")).toBe(expected);
    });

    // The cache commands are also answered outside CI, off a terminal, where Node would not stop at its first-run prompt: Node then prints what
    // it prints in CI plus, for a root with no config, one warning on stderr, which the binary leaves out. With a terminal on stdin and no
    // config Node asks to create one, which only Node can do.
    describe("the cache commands outside CI (firstRunIsQuiet)", () => {
        it.each([
            [["cache", "list"]],
            [["cache", "size", "--format", "json"]],
            [["cache", "clean", "--dry-run"]],
            [["cache", "prune"]],
            [["cache", "hash", "app:build"]],
            [["cache", "why", "app:build", "--format", "json"]],
            [["cache", "verify", "app:build"]],
        ])("routes `vis %j` when stdin is not a terminal, and delegates it when stdin is one", (args: string[]) => {
            expect.assertions(4);

            expect(routesToNative(args, "linux", {}, "/work/app", false, undefined, undefined, false)).toBe(true);
            expect(routesToNative(args, "linux", { CI: "0" }, "/work/app", false, undefined, undefined, false)).toBe(true);
            expect(routesToNative(args, "linux", {}, "/work/app", false, undefined, undefined, true)).toBe(false);
            expect(routesToNative(args, "linux", { CI: "1" }, "/work/app", false, undefined, undefined, true)).toBe(true);
        });

        it("keeps them in Node on a terminal and on Windows, as in CI", () => {
            expect.assertions(2);

            expect(routesToNative(["cache", "list"], "linux", {}, "/work/app", true, undefined, undefined, false)).toBe(false);
            expect(routesToNative(["cache", "list"], "win32", {}, "/work/app", false, undefined, undefined, false)).toBe(false);
        });
    });

    describe("`vis cache list|size` gate (cacheMayRunNatively)", () => {
        const ci = { CI: "1" };

        it.each([[["cache", "list"]], [["cache", "list", "--format", "json"]], [["cache", "size", "--type=ai"]], [["cache", "size", "--cache-dir", "x"]]])(
            "routes `vis %j` in a non-interactive CI context",
            (args: string[]) => {
                expect.assertions(1);

                expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
            },
        );

        it.each([
            ["on a terminal", "linux", ci, true],
            ["on Windows", "win32", ci, false],
        ])("keeps `vis cache list` in Node %s", (_label: string, platform: string, environment: Record<string, string>, interactive: boolean) => {
            expect.assertions(1);

            expect(routesToNative(["cache", "list"], platform, environment, "/work/app", interactive)).toBe(false);
        });

        it("leaves the other cache subcommands to Node", () => {
            expect.assertions(1);

            expect(routesToNative(["cache", "doctor"], "linux", ci, "/work/app", false)).toBe(false);
        });
    });

    describe("`vis cache clean` gate (cacheCleanMayRunNatively)", () => {
        const ci = { CI: "1" };

        it.each([
            [["cache", "clean"]],
            [["cache", "clean", "--dry-run"]],
            [["cache", "clean", "--force", "--type", "task"]],
            [["cache", "clean", "--type=ai", "--cache-dir", "x"]],
            // The binary parses every argument list itself (native/cli/src/clap_tree): it prints Node's error for what the command does not declare and hands the rest back.
            [["cache", "clean", "--scope", "all"]],
            [["cache", "clean", "--frobnicate"]],
            [["cache", "clean", "extra"]],
            [["cache", "clean", "--dry-run=true"]],
            [["cache", "clean", "--type"]],
        ])("routes `vis %j` in a non-interactive CI context", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
        });

        // `bin.ts` turns a colour flag into `NO_COLOR`, which only Node reads.
        it.each([[["cache", "clean", "--no-color"]], [["cache", "clean", "--frobnicate", "--no-color"]], [["cache", "clean", "--color"]]])("keeps `vis %j` in Node", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(false);
        });

        it.each([
            ["on a terminal", "linux", ci, true],
            ["on Windows", "win32", ci, false],
        ])("keeps `vis cache clean` in Node %s", (_label: string, platform: string, environment: Record<string, string>, interactive: boolean) => {
            expect.assertions(1);

            expect(routesToNative(["cache", "clean"], platform, environment, "/work/app", interactive)).toBe(false);
        });
    });

    describe("`vis cache prune` gate (cachePruneMayRunNatively)", () => {
        const ci = { CI: "1" };

        it.each([
            [["cache", "prune"]],
            [["cache", "prune", "--keep-last", "30"]],
            [["cache", "prune", "--max-age-days=3", "--max-size", "500MB"]],
            [["cache", "prune", "--scope", "all", "--cache-dir", "x"]],
            [["cache", "prune", "--dry-run"]],
            [["cache", "prune", "--frobnicate"]],
            [["cache", "prune", "extra"]],
            [["cache", "prune", "--keep-last", "-1"]],
            [["cache", "prune", "--keep-last"]],
        ])("routes `vis %j` in a non-interactive CI context", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
        });

        it.each([[["cache", "prune", "--no-color"]], [["cache", "prune", "--frobnicate", "--no-color"]], [["cache", "prune", "--color"]]])("keeps `vis %j` in Node", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(false);
        });

        it.each([
            ["on a terminal", "linux", ci, true],
            ["on Windows", "win32", ci, false],
        ])("keeps `vis cache prune` in Node %s", (_label: string, platform: string, environment: Record<string, string>, interactive: boolean) => {
            expect.assertions(1);

            expect(routesToNative(["cache", "prune"], platform, environment, "/work/app", interactive)).toBe(false);
        });
    });

    describe("`vis cache hash` and `vis cache why` gate (cacheHashMayRunNatively)", () => {
        const ci = { CI: "1" };

        // The binary parses every argument list itself (native/cli/src/clap_tree) and hands what it does not answer back to Node.
        it.each([
            [["cache", "hash", "app:build"]],
            [["cache", "hash", "app:build", "--format", "json"]],
            [["cache", "hash", "app:build", "--frobnicate"]],
            [["cache", "hash", "app:build", "--json"]],
            [["cache", "hash"]],
            [["cache", "why", "app:build", "--run=r-1"]],
            [["cache", "why", "app:build", "extra"]],
            [["cache", "why", "--frobnicate", "app:build"]],
            [["cache", "why"]],
        ])("routes `vis %j` in a non-interactive CI context", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(true);
        });

        // `bin.ts` turns a colour flag into `NO_COLOR`, which only Node reads.
        it.each([[["cache", "hash", "app:build", "--no-color"]], [["cache", "hash", "app:build", "--frobnicate", "--color"]], [["cache", "why", "app:build", "--no-color"]], [["cache", "hash", "app:build", "--format=json", "--no-color"]], [["cache", "why", "app:build", "--format", "json", "--color"]]])(
            "keeps `vis %j` in Node",
            (args: string[]) => {
                expect.assertions(1);

                expect(routesToNative(args, "linux", ci, "/work/app", false)).toBe(false);
            },
        );

        it.each([
            ["on a terminal", "linux", ci, true],
            ["on Windows", "win32", ci, false],
            ["with NODE_ENV=test", "linux", { ...ci, NODE_ENV: "test" }, false],
        ])("keeps `vis cache hash app:build --frobnicate` in Node %s", (_label: string, platform: string, environment: Record<string, string>, interactive: boolean) => {
            expect.assertions(1);

            expect(routesToNative(["cache", "hash", "app:build", "--frobnicate"], platform, environment, "/work/app", interactive)).toBe(false);
        });
    });

    // The binary decides pail's colour itself (`piped_colour_level` in term.rs, the same rules as Node's detection) and prints
    // the codes Node prints, so a colour environment no longer keeps a command in Node. What it cannot decide stays there.
    describe("colour environments", () => {
        const cwd = "/work/app";
        const holdsMarker = (directory: string): boolean => directory === cwd;

        // One invocation per command that prints through pail or colours a line (`task-why` prints the same in every colour environment), each in a CI context.
        const COMMANDS: [string, string[], Record<string, string>][] = [
            ["clean", ["clean"], { CI: "1" }],
            ["ignore", ["ignore"], { CI: "1" }],
            ["init", ["init"], { CI: "1" }],
            ["install", ["install"], { CI: "1" }],
            ["cache clean", ["cache", "clean", "--dry-run"], { CI: "1" }],
            ["cache hash", ["cache", "hash", "app:build"], { CI: "1" }],
            ["cache prune", ["cache", "prune"], { CI: "1" }],
            ["cache why", ["cache", "why", "app:build"], { CI: "1" }],
            ["replay", ["replay"], { CI: "1" }],
            ["secrets", ["secrets", "--format", "json"], { CI: "1" }],
            ["sync ci-workflow", ["sync", "ci-workflow", "--provider=github"], { CI: "1" }],
            ["task-why", ["task-why", "app:build"], { CI: "1" }],
            ["staged", ["staged", "--quiet"], { CI: "1" }],
        ];

        // The commands whose output holds a pail line, whose width pail looks up (`tput`) under `TERM`.
        const PRINTS_PAIL_LINES = new Set(["cache clean", "cache hash", "cache prune", "cache why", "clean", "init", "install", "replay", "secrets"]);

        const ANSWERED: Record<string, string>[] = [
            { GITHUB_ACTIONS: "true" },
            { GITHUB_WORKFLOW: "w" },
            { GITEA_ACTIONS: "true" },
            { CIRCLECI: "true" },
            { GITLAB_CI: "true" },
            { BUILDKITE: "true" },
            { TRAVIS: "true" },
            { APPVEYOR: "true" },
            { DRONE: "true" },
            { TF_BUILD: "True" },
            { TEAMCITY_VERSION: "2024.1.1" },
            { FORCE_COLOR: "0" },
            { FORCE_COLOR: "1" },
            { FORCE_COLOR: "3" },
            { FORCE_COLOR: "true" },
            { NO_COLOR: "1" },
            { TERM: "xterm-256color" },
            { TERM: "xterm" },
            { TERM: "tmux-256color" },
            { TERM: "dumb" },
            { COLORTERM: "truecolor" },
            // `NODE_DISABLE_COLORS` alone is not read by the detection.
            { NODE_DISABLE_COLORS: "1" },
            { TERM_PROGRAM: "vscode" },
            { CLICOLOR_FORCE: "1" },
            // A PM2 process needs `pm_id` as well to count as a terminal.
            { PM2_HOME: "/home/pm2" },
            { FORCE_COLOR: "2", GITHUB_ACTIONS: "true", TERM: "dumb" },
        ];

        const route = (args: string[], environment: Record<string, string>): boolean =>
            routesToNative(args, "linux", environment, cwd, false, holdsMarker);

        it.each(COMMANDS.flatMap(([name, args, base]) => ANSWERED.map((colour) => [name, args, base, colour] as const)))(
            "routes `vis %s` to the binary with %j",
            (_name: string, args: string[], base: Record<string, string>, colour: Record<string, string>) => {
                expect.assertions(1);

                expect(route(args, { ...base, ...colour })).toBe(true);
            },
        );

        it.each(
            COMMANDS.flatMap(([name, args, base]) =>
                [
                    // The Node runtime warns on stderr, with its process id, when both are set.
                    { FORCE_COLOR: "1", NO_COLOR: "1" },
                    { FORCE_COLOR: "0", NO_COLOR: "" },
                    { FORCE_COLOR: "1", NODE_DISABLE_COLORS: "1" },
                ].map((colour) => [name, args, base, colour] as const),
            ),
        )("keeps `vis %s` in Node with %j", (_name: string, args: string[], base: Record<string, string>, colour: Record<string, string>) => {
            expect.assertions(1);

            expect(route(args, { ...base, ...colour })).toBe(false);
        });

        it("keeps a PM2 process in Node unless CI is set, where Node's CI provider checks come before it", () => {
            expect.assertions(2);

            // Node counts a PM2 process as a terminal; its detection only looks at that after the CI providers.
            expect(routesToNative(["clean"], "linux", { CONTINUOUS_INTEGRATION: "1", PM2_HOME: "/home/pm2", pm_id: "0" }, cwd, false, holdsMarker)).toBe(false);
            expect(routesToNative(["clean"], "linux", { CI: "1", PM2_HOME: "/home/pm2", pm_id: "0" }, cwd, false, holdsMarker)).toBe(true);
        });

        // pail asks `tput` for its width under `TERM`, and a wide or unknown entry gives another one than 80. A command without
        // a pail line (ignore, sync ci-workflow) does not care.
        it.each(COMMANDS.flatMap(([name, args, base]) => ["vt100-w", "screen-w", "iTerm.app", "xterm-mono"].map((term) => [name, args, base, term] as const)))(
            "routes `vis %s` with TERM=%s as its pail lines allow",
            (name: string, args: string[], base: Record<string, string>, term: string) => {
                expect.assertions(1);

                expect(route(args, { ...base, TERM: term })).toBe(!PRINTS_PAIL_LINES.has(name));
            },
        );

        it.each(COMMANDS)("keeps `vis %s` with a colour flag in Node, which reads its colour from the arguments", (_name: string, args: string[], base: Record<string, string>) => {
            expect.assertions(4);

            for (const flag of ["--no-color", "--color", "--colors", "--color=256"]) {
                expect(route([...args, flag], { ...base, GITHUB_ACTIONS: "true" })).toBe(false);
            }
        });

        it("still keeps a terminal, a missing CI marker and Windows in Node, whatever the colour environment", () => {
            expect.assertions(3);

            expect(routesToNative(["clean"], "linux", { CI: "1", GITHUB_ACTIONS: "true" }, cwd, true, holdsMarker)).toBe(false);
            expect(routesToNative(["clean"], "linux", { GITHUB_ACTIONS: "true" }, cwd, false, holdsMarker)).toBe(false);
            expect(routesToNative(["clean"], "win32", { CI: "1", GITHUB_ACTIONS: "true" }, cwd, false, holdsMarker)).toBe(false);
        });
    });

    describe("windows console (the binary enables virtual-terminal processing)", () => {
        it.each([
            [["clean", "--help"]],
            [["clean", "-h"]],
            [[]],
            [["--help"]],
            [["-h"]],
            [["help", "install"]],
            [["status", "--help"]],
            [["ignore", "--help"]],
            [["list", "--help"]],
            [["hook", "run", "--help"]],
            [["advisories", "bloom", "status", "--help"]],
            [["cache"]],
            [["cache", "--help"]],
        ])("routes the help surface `vis %j` to native", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "win32")).toBe(true);
        });

        it("still routes the native commands, and delegates the ones that answer natively only on unix", () => {
            expect.assertions(3);

            expect(routesToNative(["--version"], "win32")).toBe(true);
            expect(routesToNative(["clean", "--dry-run"], "win32", process.env, "/work/app", false)).toBe(false);
            expect(routesToNative(["hook", "run", "pre-commit"], "win32")).toBe(true);
        });

        // The binary prints the same bytes as Node for these on Windows (native/cli/tests/windows_node_parity.rs), so the
        // launcher hands them over there exactly as it does elsewhere: in CI, off a terminal, with no output setting.
        describe("the read-only commands that answer natively on Windows too", () => {
            const ci = { CI: "1" };
            // The one directory with a root marker: the binary's root is the working directory.
            const root = String.raw`C:\work\app`;
            const holdsMarker = (directory: string) => directory === root;
            const commands = [
                ["list"],
                ["list", "--json"],
                ["graph"],
                ["graph", "--format", "json"],
                ["graph", "--format=dot", "--depth", "2"],
                ["status"],
                ["status", "--json"],
                ["task-why", "a:build"],
                ["hook", "list"],
                ["hook", "list", "--hooks-dir=.husky"],
                ["deps"],
                ["deps", "--format", "json"],
                ["deps", "--quiet"],
            ];

            it.each(commands)("routes `vis %s` in CI", (...args: string[]) => {
                expect.assertions(1);

                expect(routesToNative(args, "win32", ci, root, false, holdsMarker)).toBe(true);
            });

            it("keeps `vis hook validate` in Node on Windows only: the binary reads file modes and runs `sh -n` on unix", () => {
                expect.assertions(2);

                expect(routesToNative(["hook", "validate"], "win32", ci, root, false, holdsMarker)).toBe(false);
                expect(routesToNative(["hook", "validate"], "linux", ci, "/work/app", false, (directory: string) => directory === "/work/app")).toBe(true);
            });

            it("keeps the other commands that wait for their Windows capture in Node", () => {
                expect.assertions(5);

                for (const args of [["shim", "status"], ["inspect", "left-pad"], ["audit", "--format", "json"], ["optimize"], ["release", "next-version"]]) {
                    expect(routesToNative(args, "win32", ci, root, false, holdsMarker)).toBe(false);
                }
            });

            it.each(commands)("keeps `vis %s` in Node outside CI (but `hook list`), on a terminal and where the colour or output settings are unusual", (...args: string[]) => {
                expect.assertions(5);

                // `hook list` is also answered outside CI, where Node would not stop at its first-run prompt (stdin is no terminal here).
                expect(routesToNative(args, "win32", {}, root, false, holdsMarker, undefined, false)).toBe(args[0] === "hook");
                expect(routesToNative(args, "win32", ci, root, true, holdsMarker)).toBe(false);
                expect(routesToNative(args, "win32", { ...ci, FORCE_COLOR: "1", NO_COLOR: "1" }, root, false, holdsMarker)).toBe(false);
                expect(routesToNative(args, "win32", { ...ci, DEBUG: "vis" }, root, false, holdsMarker)).toBe(false);
                expect(routesToNative(args, "win32", { ...ci, NODE_ENV: "test" }, root, false, holdsMarker)).toBe(false);
            });
        });
    });

    describe("`vis run <target>` (answered when every task hits, on Windows too, and for tasks that miss elsewhere)", () => {
        const ci = { CI: "1" };
        const root = String.raw`C:\work\app`;
        const holdsMarker = (directory: string) => directory === root;
        const cache = () => true;
        const args = ["run", "build"];

        it("routes a plain run from a workspace root that has a task cache, on Windows and elsewhere", () => {
            expect.assertions(2);

            expect(routesToNative(args, "win32", ci, root, false, holdsMarker, cache)).toBe(true);
            expect(routesToNative(args, "linux", ci, "/work/app", false, (directory: string) => directory === "/work/app", cache)).toBe(true);
        });

        it("keeps a run without a task cache in Node: nothing can hit", () => {
            expect.assertions(1);

            expect(routesToNative(args, "win32", ci, root, false, holdsMarker, () => false)).toBe(false);
        });

        it("keeps a run from below the workspace root, and one whose root another process named, in Node on Windows", () => {
            expect.assertions(3);

            expect(routesToNative(args, "win32", ci, String.raw`C:\work\app\packages\a`, false, holdsMarker, cache)).toBe(false);
            expect(routesToNative(args, "win32", { ...ci, VIS_MONOREPO_ROOT: "C:/elsewhere" }, root, false, holdsMarker, cache)).toBe(false);
            expect(routesToNative(args, "win32", { ...ci, VIS_MONOREPO_ROOT: "C:/work/app" }, root, false, holdsMarker, cache)).toBe(false);
        });

        it.each([[["run"]], [["run", "build", "--parallel=2"]], [["run", "build", "test"]], [["run", "--filter", "a"]], [["run", "-x"]]])("keeps `vis %j` in Node on Windows: it is not the one shape", (flags: string[]) => {
            expect.assertions(1);

            expect(routesToNative(flags, "win32", ci, root, false, holdsMarker, cache)).toBe(false);
        });

        it.each([
            ["outside CI", {}],
            ["with CI=0", { CI: "0" }],
            ["with only CONTINUOUS_INTEGRATION", { CONTINUOUS_INTEGRATION: "1" }],
            ["with a colour variable Node warns about", { ...ci, FORCE_COLOR: "1", NO_COLOR: "1" }],
            ["with DEBUG", { ...ci, DEBUG: "vis" }],
            ["with NODE_ENV=test", { ...ci, NODE_ENV: "test" }],
            ["with a remote cache", { ...ci, TURBO_API: "https://cache.example" }],
            ["with VIS_CACHE_DIRECTORY", { ...ci, VIS_CACHE_DIRECTORY: String.raw`C:\cache` }],
            ["with a lower-case cerebro variable, which Windows reads like the upper-case one", { ...ci, cerebro_output_level: "1" }],
        ])("keeps `vis run build` in Node on Windows %s", (_label: string, environment: Record<string, string>) => {
            expect.assertions(1);

            expect(routesToNative(args, "win32", environment, root, false, holdsMarker, cache)).toBe(false);
        });

        it("keeps `vis run build` in Node on a terminal, and reads a lower-case cerebro variable as another variable off Windows", () => {
            expect.assertions(2);

            expect(routesToNative(args, "win32", ci, root, true, holdsMarker, cache)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, cerebro_output_level: "1" }, "/work/app", false, (directory: string) => directory === "/work/app", cache)).toBe(true);
        });

        describe("off Windows, where a run of tasks that miss is native too", () => {
            const unixRoot = (directory: string) => directory === "/work/app";

            it.each([[["run", "build"]], [["run", "build", "--no-cache"]], [["run", "build", "--parallel=2"]], [["run", "build", "--parallel=4", "--no-cache"]]])(
                "routes `vis %j` without a task cache",
                (shape: string[]) => {
                    expect.assertions(1);

                    expect(routesToNative(shape, "linux", ci, "/work/app", false, unixRoot, () => false)).toBe(true);
                },
            );

            // Any argument list reaches the binary, which reads it with the manifest's tree and hands what it does not answer to
            // Node before it does anything: a second word, an option the command does not know, a declared option it does not
            // reproduce, task arguments after a `--`.
            it.each([
                [["run"]],
                [["run", "build", "test"]],
                [["run", "build", "--parallel", "2"]],
                [["run", "build", "--cache"]],
                [["run", "--no-cache", "build"]],
                [["run", "build", "--no-cache", "--parallel=2", "-x"]],
                [["run", "build", "--frobnicate"]],
                [["run", "build", "--no-chache"]],
                [["run", "build", "-x"]],
                [["run", "build", "--", "--reporter=verbose"]],
                [["run", "build", "--", "--help"]],
                [["run", "--filter", "a", "build"]],
            ])("routes `vis %j` to the binary, which hands it to Node", (shape: string[]) => {
                expect.assertions(1);

                expect(routesToNative(shape, "darwin", ci, "/work/app", false, unixRoot, cache)).toBe(true);
            });

            // `bin.ts` turns a colour flag into `NO_COLOR`, which only Node reads.
            it.each([[["run", "build", "--no-color"]], [["run", "build", "--color"]], [["run", "build", "--", "--color"]]])("keeps `vis %j` in Node", (shape: string[]) => {
                expect.assertions(1);

                expect(routesToNative(shape, "darwin", ci, "/work/app", false, unixRoot, cache)).toBe(false);
            });

            it("keeps a run with a NODE_OPTIONS setting other than the heap sizes in Node", () => {
                expect.assertions(4);

                const run = (options: string) => routesToNative(["run", "build"], "linux", { ...ci, NODE_OPTIONS: options }, "/work/app", false, unixRoot, cache);

                expect(run("--max-old-space-size=4096 --max-semi-space-size=64")).toBe(true);
                expect(run("--require=./preload.cjs")).toBe(false);
                expect(run("--import ./preload.mjs")).toBe(false);
                expect(run("--max-old-space-size=4096\v")).toBe(false);
            });

            it("keeps the flags, and every shape but one target, in Node on Windows", () => {
                expect.assertions(6);

                expect(routesToNative(["run", "build", "--no-cache"], "win32", ci, root, false, holdsMarker, cache)).toBe(false);
                expect(routesToNative(["run", "build", "--parallel=2"], "win32", ci, root, false, holdsMarker, cache)).toBe(false);
                expect(routesToNative(["run", "build", "--frobnicate"], "win32", ci, root, false, holdsMarker, cache)).toBe(false);
                expect(routesToNative(["run", "build", "--", "x"], "win32", ci, root, false, holdsMarker, cache)).toBe(false);
                expect(routesToNative(["run", "--frobnicate"], "win32", ci, root, false, holdsMarker, cache)).toBe(false);
                expect(routesToNative(["run"], "win32", ci, root, false, holdsMarker, cache)).toBe(false);
            });
        });
    });

    describe("`vis migrate turborepo` flag shapes (answer in migrate/turborepo.rs)", () => {
        const ci = { CI: "1" };
        const root = "/work/app";
        const holdsMarker = (directory: string): boolean => directory === root;

        it.each([[["migrate", "turborepo"]], [["migrate", "turborepo", "--dry-run"]], [["migrate", "turborepo", "--yes"]], [["migrate", "turborepo", "-y", "--dry-run"]], [["migrate", "turborepo", "--dry-run", "--yes"]]])(
            "routes `vis %j` in CI at the workspace root",
            (args: string[]) => {
                expect.assertions(1);

                expect(routesToNative(args, "linux", ci, root, false, holdsMarker)).toBe(true);
            },
        );

        it.each([
            [["migrate", "turborepo", "--force"]],
            [["migrate", "turborepo", "--dry-run", "--dry-run"]],
            [["migrate", "turborepo", "--yes", "-y"]],
            [["migrate", "turborepo", "--dry-run=true"]],
            [["migrate", "turborepo", "--no-dry-run"]],
            [["migrate", "turborepo", "extra"]],
            [["migrate", "turborepo", "--"]],
            [["migrate", "turborepo", "--cwd", "packages/a"]],
            [["migrate"]],
            [["migrate", "all"]],
            [["migrate", "nx", "--dry-run"]],
        ])("keeps `vis %j` in Node", (args: string[]) => {
            expect.assertions(1);

            expect(routesToNative(args, "linux", ci, root, false, holdsMarker)).toBe(false);
        });

        it("keeps it in Node outside CI, on a terminal, on Windows, below the root and with a colour warning or an output setting", () => {
            expect.assertions(7);

            const args = ["migrate", "turborepo"];

            expect(routesToNative(args, "linux", {}, root, false, holdsMarker)).toBe(false);
            expect(routesToNative(args, "linux", ci, root, true, holdsMarker)).toBe(false);
            expect(routesToNative(args, "win32", ci, root, false, holdsMarker)).toBe(false);
            expect(routesToNative(args, "linux", ci, `${root}/packages/a`, false, holdsMarker)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, FORCE_COLOR: "1", NO_COLOR: "1" }, root, false, holdsMarker)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, NODE_ENV: "test" }, root, false, holdsMarker)).toBe(false);
            expect(routesToNative(args, "linux", { ...ci, PAIL_LOG_LEVEL: "debug" }, root, false, holdsMarker)).toBe(false);
        });
    });

    it.each([[["clean"]], [["clean", "--dry-run"]], [["clean", "--lockfile"]]])("keeps `vis %j` in Node when stdout is a terminal", (args: string[]) => {
        expect.assertions(1);

        expect(routesToNative(args, "linux", process.env, "/work/app", true)).toBe(false);
    });

    // The `migrate <tool>` flows that read and rewrite files (`migrate/tool.rs` and the module of each tool in `native/cli/src/migrate/`).
    describe.each(["gitleaks", "secretlint", "sherif", "kingfisher", "lint-staged", "nano-staged"])("`vis migrate %s` flag shapes (parse in migrate/tool.rs)", (tool: string) => {
        const ci = { CI: "1" };
        const root = "/work/app";
        // `root` holds the only root marker, so a working directory below it is not the workspace root.
        const route = (args: string[], environment: Record<string, string> = ci, cwd = root, interactive = false, platform = "linux") =>
            routesToNative(["migrate", tool, ...args], platform, environment, cwd, interactive, (directory: string) => directory === root);

        it.each([[[]], [["--dry-run"]], [["--yes"]], [["-y"]], [["--dry-run", "--yes"]], [["-y", "--dry-run"]]])("routes `vis migrate <tool> %j` in CI", (args: string[]) => {
            expect.assertions(1);

            expect(route(args)).toBe(true);
        });

        it.each([
            [["--force"]],
            [["--dry-run", "--dry-run"]],
            [["--yes", "--yes"]],
            [["--yes", "-y"]],
            [["--dry-run=true"]],
            [["--no-dry-run"]],
            [["extra"]],
            [["--"]],
            [["--cwd", "."]],
            [["--debug"]],
        ])("delegates `vis migrate <tool> %j`", (args: string[]) => {
            expect.assertions(1);

            expect(route(args)).toBe(false);
        });

        it.each([[{}], [{ CI: "1", NODE_ENV: "test" }], [{ CI: "1", NODE_ENV: "debug" }], [{ CI: "1", DEBUG: "1" }], [{ CI: "1", PAIL_LOG_LEVEL: "error" }], [{ CEREBRO_OUTPUT_LEVEL: "16", CI: "1" }], [{ CI: "1", FORCE_COLOR: "1", NO_COLOR: "1" }]])(
            "delegates `vis migrate <tool>` in the environment %j",
            (environment: Record<string, string>) => {
                expect.assertions(1);

                expect(route([], environment)).toBe(false);
            },
        );

        it("delegates from a directory below the workspace root, and from one that is not the inherited root", () => {
            expect.assertions(3);

            expect(route([], ci, `${root}/packages/a`)).toBe(false);
            expect(route([], { ...ci, VIS_MONOREPO_ROOT: "/work/other" })).toBe(false);
            expect(route([], { ...ci, VIS_MONOREPO_ROOT: root })).toBe(true);
        });

        it("delegates a terminal, and Windows", () => {
            expect.assertions(4);

            expect(route([], ci, root, true)).toBe(false);
            expect(route(["--yes"], ci, root, true)).toBe(false);
            expect(route([], ci, root, false, "win32")).toBe(false);
            expect(route(["--dry-run"], ci, root, false, "win32")).toBe(false);
        });

        it("renders the help surface natively on every platform", () => {
            expect.assertions(2);

            expect(routesToNative(["migrate", tool, "--help"], "linux")).toBe(true);
            expect(routesToNative(["migrate", tool, "--help"], "win32")).toBe(true);
        });
    });
});
