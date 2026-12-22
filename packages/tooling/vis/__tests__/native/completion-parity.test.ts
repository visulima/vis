import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";

import tab from "@bomb.sh/tab";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";

import { COLOUR_ENVIRONMENTS, DELEGATED_COLOUR_ENVIRONMENTS } from "./colour-environments";
import { binary, LauncherSuite, nodeEntry } from "./launcher-parity-harness";
import { packageRoot } from "./workspace-parity-harness";

/**
 * `vis completion` exists twice: the Node handler (`src/commands/completion/completion-command.ts`, which prints what `@bomb.sh/tab` generates)
 * and the native path (`native/cli/src/completion.rs`, routed by `bin/route.mjs`), which embeds the four generated scripts. The native side runs
 * through the launcher (see `launcher-parity-harness.ts`).
 *
 * The shell is taken from the environment when no argument names one, and the handler's own reading of it is not what its source suggests: cerebro hands
 * a command only the variables it declares, under camel-cased keys, so `PSModulePath` and `ComSpec` (read as `psModulePath` and `comSpec`) never reach it.
 * The cases below pin what Node does, so a cerebro that names those keys differently fails here.
 */

const suite = new LauncherSuite();

const SHELLS = ["bash", "zsh", "fish", "powershell"] as const;

const SCRIPT_FILES: Record<(typeof SHELLS)[number], string> = { bash: "bash.bash", fish: "fish.fish", powershell: "powershell.ps1", zsh: "zsh.zsh" };

const embedded = (shell: (typeof SHELLS)[number]): string => readFileSync(join(packageRoot, "native", "cli", "src", "completion-scripts", SCRIPT_FILES[shell]), "utf8");

const NOT_DETECTED = { status: 0, stderr: "Could not detect current shell\n", stdout: "Usage: vis completion --shell=<bash|zsh|fish|powershell>\n" };

const invalid = (shell: string) => {
    return { status: 1, stderr: `Invalid shell type: ${shell}. Valid shells are: bash, zsh, fish, powershell\n`, stdout: "" };
};

const outcome = (result: { status: number | null; stderr: string; stdout: string }) => {
    return { status: result.status, stderr: result.stderr, stdout: result.stdout };
};

describe("the embedded completion scripts", () => {
    afterEach(() => {
        vi.restoreAllMocks();
    });

    it.each(SHELLS)("are what the installed @bomb.sh/tab prints for %s", (shell) => {
        expect.hasAssertions();

        const printed: string[] = [];

        vi.spyOn(console, "log").mockImplementation((text: string) => {
            printed.push(text);
        });

        tab.setup("vis", "vis", shell);

        // `setup` writes the script with `console.log`, which adds the newline the file ends with.
        expect(printed).toHaveLength(1);
        expect(embedded(shell)).toBe(`${printed[0]}\n`);
    });
});

describe.skipIf(!binary || process.platform === "win32" || !existsSync(nodeEntry))("vis completion: native vs Node", () => {
    beforeAll(() => {
        suite.setup("vis-completion-parity-");
    });

    afterAll(() => {
        suite.teardown();
    });

    describe("with a shell", () => {
        it.each(SHELLS.flatMap((shell) => [[shell, [`--shell=${shell}`]] as const, [shell, ["--shell", shell]] as const, [shell, [shell]] as const]))("prints the %s script for %j", (shell, rest) => {
            expect.hasAssertions();

            const result = suite.expectParity(["completion", ...rest]);

            expect(result.stdout).toBe(embedded(shell));
            expect(result.stderr).toBe("");
            expect(result.status).toBe(0);
        });

        it.each(SHELLS)("ignores the environment when it names %s", (shell) => {
            expect.hasAssertions();

            const result = suite.expectParity(["completion", `--shell=${shell}`], { extra: { PROMPT: "PS", SHELL: "/bin/fish", STARSHIP_SHELL: "zsh" } });

            expect(result.stdout).toBe(embedded(shell));
        });

        it.each([...COLOUR_ENVIRONMENTS.map((extra) => [JSON.stringify(extra), extra] as const), ["NODE_ENV=production", { NODE_ENV: "production" }] as const])("prints the same in %s", (_name, extra) => {
            expect.hasAssertions();

            expect(suite.expectParity(["completion", "--shell=zsh"], { extra }).stdout).toBe(embedded("zsh"));
        });

        it("takes the last of an option written twice", () => {
            expect.hasAssertions();

            suite.expectDelegation(["completion", "--shell=bash", "--shell=zsh"]);
        });
    });

    describe("a shell that is none", () => {
        it.each(["nu", "Bash", "BASH", "pwsh", "power-shell", "true", "false", "null", "help", "version", "completion", "a_b", "x1", "powershell5", "a".repeat(32)])("is rejected on stderr, with no stack (%s)", (shell) => {
            expect.hasAssertions();

            const result = suite.expectParity(["completion", `--shell=${shell}`]);

            expect(outcome(result)).toStrictEqual(invalid(shell));
        });

        it.each([["positional", ["nu"]], ["separate value", ["--shell", "nu"]]])("is rejected the same way as a %s", (_name, rest) => {
            expect.hasAssertions();

            expect(outcome(suite.expectParity(["completion", ...rest]))).toStrictEqual(invalid("nu"));
        });

        it("is rejected without wrapping the message in a narrow terminal", () => {
            expect.hasAssertions();

            expect(outcome(suite.expectParity(["completion", "--shell=nu-nu-nu-nu-nu-nu-nu-nu-nu"], { extra: { COLUMNS: "20" } })).stderr).toContain("Invalid shell type: nu-nu-nu-nu-nu-nu-nu-nu-nu. Valid shells are");
        });

        it.each(SHELLS)("is rejected when %s is only the start of the word", (shell) => {
            expect.hasAssertions();

            expect(outcome(suite.expectParity(["completion", `--shell=${shell}x`]))).toStrictEqual(invalid(`${shell}x`));
        });
    });

    describe("without a shell", () => {
        it.each([
            ["SHELL=/bin/zsh", { SHELL: "/bin/zsh" }, "zsh"],
            ["SHELL=/usr/local/bin/bash", { SHELL: "/usr/local/bin/bash" }, "bash"],
            ["SHELL=/usr/bin/fish", { SHELL: "/usr/bin/fish" }, "fish"],
            ["a shell path in capitals", { SHELL: "/BIN/ZSH" }, "zsh"],
            ["a shell path that holds two names (bash comes first)", { SHELL: "/zsh/bash" }, "bash"],
            ["a shell path that holds one inside another word", { SHELL: "/opt/mybashrc" }, "bash"],
            ["STARSHIP_SHELL over SHELL", { SHELL: "/bin/bash", STARSHIP_SHELL: "zsh" }, "zsh"],
            ["STARSHIP_SHELL alone", { STARSHIP_SHELL: "fish" }, "fish"],
            ["PROMPT containing PS", { PROMPT: String.raw`PS C:\>` }, "powershell"],
            ["PROMPT=PS", { PROMPT: "PS" }, "powershell"],
            ["an empty SHELL and a PS prompt", { PROMPT: "PS", SHELL: "" }, "powershell"],
        ])("%s names the shell", (_name, extra, shell) => {
            expect.hasAssertions();

            const result = suite.expectParity(["completion"], { extra });

            expect(result.stdout).toBe(embedded(shell as (typeof SHELLS)[number]));
        });

        it.each([
            ["nothing set", {}],
            ["SHELL=/bin/sh", { SHELL: "/bin/sh" }],
            ["SHELL=/usr/bin/pwsh (powershell is never picked from a path)", { SHELL: "/usr/bin/pwsh" }],
            ["SHELL=/usr/bin/powershell", { SHELL: "/usr/bin/powershell" }],
            ["a shell path that names none does not fall through to PROMPT", { PROMPT: "PS", SHELL: "/bin/sh" }],
            ["an empty STARSHIP_SHELL hides SHELL", { SHELL: "/bin/zsh", STARSHIP_SHELL: "" }],
            ["a STARSHIP_SHELL that names none hides SHELL", { SHELL: "/bin/zsh", STARSHIP_SHELL: "nu" }],
            ["an empty SHELL", { SHELL: "" }],
            ["PSModulePath, which the handler never sees", { PSModulePath: String.raw`C:\Modules` }],
            ["PSModulePath and an empty SHELL", { PSModulePath: String.raw`C:\Modules`, SHELL: "" }],
            ["ComSpec, which the handler never sees", { ComSpec: String.raw`C:\Windows\System32\cmd.exe` }],
            ["ComSpec=cmd.exe", { ComSpec: "cmd.exe" }],
            ["a PROMPT without PS", { PROMPT: "$P$G" }],
            ["a PROMPT in lower case", { PROMPT: "ps" }],
            ["the camel-cased names as variables", { comSpec: "cmd.exe", psModulePath: "x", shell: "zsh", starshipShell: "zsh" }],
        ])("%s names no shell", (_name, extra) => {
            expect.hasAssertions();

            expect(outcome(suite.expectParity(["completion"], { extra }))).toStrictEqual(NOT_DETECTED);
        });

        it("names no shell with an explicit but empty --shell the way Node does (Node's)", () => {
            expect.hasAssertions();

            expect(outcome(suite.expectDelegation(["completion", "--shell="]))).toStrictEqual(NOT_DETECTED);
        });

        it.each([["SHELL", "/bin/zsh\u00E9"], ["STARSHIP_SHELL", "zsh\u00E9"]])("hands a %s that is not ASCII to Node", (name, value) => {
            expect.hasAssertions();

            suite.expectDelegation(["completion"], { extra: { [name]: value } });
        });
    });

    describe("handed to Node", () => {
        it.each([
            [["completion", "--runtime=bun"]],
            [["completion", "bash", "--runtime=bun"]],
            [["completion", "--shell=bash", "--runtime", "node"]],
            [["completion", "bash", "zsh"]],
            [["completion", "--shell"]],
            [["completion", "--shell="]],
            [["completion", "--shell=22"]],
            [["completion", "--shell=1e3"]],
            [["completion", "--shell=-x"]],
            [["completion", "--shell=a b"]],
            [["completion", "-s", "bash"]],
            [["completion", "bash", "--foo"]],
            [["completion", "--no-color", "bash"]],
            [["completion", "--"]],
            [["completion", "--", "bash"]],
            [["completion", "--shell=bash", "--shell=zsh"]],
            [["completion", "--cwd", ".", "bash"]],
        ])("%j", (args) => {
            expect.hasAssertions();

            suite.expectDelegation(args);
        });

        it("a second positional is Node's rejection, with the help", () => {
            expect.hasAssertions();

            const result = suite.expectDelegation(["completion", "bash", "zsh"]);

            expect(result.status).toBe(1);
            expect(result.stderr).toContain('Found unknown argument "zsh"');
        });

        it("outside CI, where Node may print notices of its own", () => {
            expect.hasAssertions();

            suite.expectDelegation(["completion", "--shell=bash"], { ci: false });
        });

        it.each([["DEBUG", "1"], ["CEREBRO_OUTPUT_LEVEL", "16"], ["PAIL_LOG_LEVEL", "debug"], ["NODE_ENV", "test"]])("with %s set", (name, value) => {
            expect.hasAssertions();

            suite.expectDelegation(["completion", "--shell=bash"], { extra: { [name]: value } });
        });

        it.each(DELEGATED_COLOUR_ENVIRONMENTS.map((extra) => [JSON.stringify(extra), extra] as const))("where the Node runtime warns about the colour variables (%s)", (_name, extra) => {
            expect.hasAssertions();

            suite.expectDelegation(["completion", "--shell=bash"], { extra });
        });

        it("below the workspace root", () => {
            expect.hasAssertions();

            suite.expectDelegation(["completion", "--shell=bash"], { directory: "packages/a", files: { "packages/a/package.json": '{"name":"a"}\n' } });
        });

        it("in a workspace with a vis.config", () => {
            expect.hasAssertions();

            const result = suite.expectDelegation(["completion", "--shell=bash"], { files: { "vis.config.ts": "export default {};\n" } });

            expect(result.stdout).toBe(embedded("bash"));
        });
    });
});
