/* eslint-disable no-template-curly-in-string, no-secrets/no-secrets -- the npmrc text under test holds `${VAR}` placeholders on purpose */
import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

import { afterAll, describe, expect, it } from "vitest";

import type { NpmConfigContext } from "../../src/npm-script-shell";
import { locateNpm, readScriptShellFromNpmConfig, resolveNpmScriptShell } from "../../src/npm-script-shell";

const roots: string[] = [];

const findRealNpm = (): ReturnType<typeof locateNpm> | undefined => {
    if (spawnSync("npm", ["--version"], { stdio: "ignore" }).status !== 0) {
        return undefined;
    }

    try {
        return locateNpm(process.env);
    } catch {
        // npm is a shim or a wrapper here: the reader hands over to npm, and there is nothing to compare.
        return undefined;
    }
};

const realNpm = findRealNpm();

interface Scenario {
    /** The directory to run in, relative to the root. */
    cwd?: string;
    env?: Record<string, string>;
    /** Files to write, relative to the root (`project/`, `home/`, `global/`). `{root}` expands to the root. */
    files?: Record<string, Buffer | string>;
    name: string;
}

interface Built {
    cwd: string;
    env: Record<string, string>;
    root: string;
}

/** What the runner does with the answer: an empty value and the words npm prints for "unset" mean no custom shell. */
const toShell = (value: string | null | undefined): string | undefined => (value && value !== "undefined" && value !== "null" ? value : undefined);

const build = (scenario: Scenario): Built => {
    const root = realpathSync(mkdtempSync(join(tmpdir(), "script-shell-")));
    const expand = (text: string): string => text.replaceAll("{root}", root);

    roots.push(root);
    mkdirSync(join(root, "home"), { recursive: true });
    mkdirSync(join(root, "project"), { recursive: true });
    writeFileSync(join(root, "project", "package.json"), "{}\n");

    for (const [file, content] of Object.entries(scenario.files ?? {})) {
        mkdirSync(dirname(join(root, file)), { recursive: true });
        writeFileSync(join(root, file), typeof content === "string" ? expand(content) : content);
    }

    // No ambient `npm_config_*`: the real npm and the reader see the same, hermetic environment.
    const env = {
        HOME: join(root, "home"),
        npm_config_globalconfig: join(root, "global", "npmrc"),
        PATH: process.env["PATH"] as string,
        ...Object.fromEntries(Object.entries(scenario.env ?? {}).map(([key, value]) => [key, expand(value)])),
    };

    return { cwd: join(root, scenario.cwd ?? "project"), env, root };
};

/** A made-up npm package: the reader needs only its directory and the path of the node binary. */
const withFakeNpm = ({ cwd, env, root }: Built): NpmConfigContext => {
    return {
        cwd,
        env,
        execPath: join(root, "bin", "node"),
        npmPath: join(root, "lib", "node_modules", "npm"),
    };
};

const withRealNpm = ({ cwd, env }: Built): NpmConfigContext => { return { cwd, env, ...(realNpm as ReturnType<typeof locateNpm>) }; };

const askNpm = (key: string, { cwd, env }: Built): string =>
    execFileSync("npm", ["config", "get", key], { cwd, encoding: "utf8", env, stdio: ["ignore", "pipe", "ignore"] }).trim();

// Each entry is compared with `npm config get script-shell` on the same files and variables.
const certain: Scenario[] = [
    { name: "nothing configured" },
    { files: { "project/.npmrc": "script-shell=/bin/bash\n" }, name: "project .npmrc" },
    { files: { "home/.npmrc": "script-shell=/bin/zsh\n" }, name: "user .npmrc" },
    { files: { "global/npmrc": "script-shell=/bin/ksh\n" }, name: "global npmrc" },
    {
        files: { "global/npmrc": "script-shell=/bin/ksh\n", "home/.npmrc": "script-shell=/bin/zsh\n", "project/.npmrc": "script-shell=/bin/bash\n" },
        name: "project, user and global: the project wins",
    },
    { files: { "global/npmrc": "script-shell=/bin/ksh\n", "home/.npmrc": "script-shell=/bin/zsh\n" }, name: "user and global: the user wins" },
    { env: { npm_config_script_shell: "/bin/dash" }, name: "env npm_config_script_shell" },
    { env: { NPM_CONFIG_SCRIPT_SHELL: "/bin/dash" }, name: "env NPM_CONFIG_SCRIPT_SHELL" },
    { env: { "npm_config_script-shell": "/bin/dash" }, name: "env npm_config_script-shell" },
    { env: { "NPM_CONFIG_SCRIPT-SHELL": "/bin/dash" }, name: "env NPM_CONFIG_SCRIPT-SHELL" },
    { env: { npm_config_script_shell: "/bin/dash" }, files: { "project/.npmrc": "script-shell=/bin/bash\n" }, name: "env beats the project file" },
    { env: { npm_config_script_shell: "" }, files: { "home/.npmrc": "script-shell=/bin/zsh\n" }, name: "empty env value is ignored" },
    { env: { npm_config_script_shell: "   " }, files: { "home/.npmrc": "script-shell=/bin/zsh\n" }, name: "whitespace env value shadows the user file" },
    { env: { npm_config_script_shell: "null" }, files: { "home/.npmrc": "script-shell=/bin/zsh\n" }, name: "env value null" },
    { env: { npm_config_script_shell: "  /bin/dash  " }, name: "env value with surrounding whitespace" },
    { files: { "home/.npmrc": "script-shell=/bin/zsh\n", "project/.npmrc": "script-shell=\n" }, name: "empty project value shadows the user file" },
    { files: { "home/.npmrc": "script-shell=/bin/zsh\n", "project/.npmrc": "script-shell=null\n" }, name: "null project value shadows the user file" },
    { files: { "project/.npmrc": "script-shell=undefined\n" }, name: "the word undefined" },
    { files: { "project/.npmrc": "script-shell =    /bin/bash   \n" }, name: "whitespace around key, equals sign and value" },
    { files: { "project/.npmrc": "script-shell=/bin/bash\r\nregistry=https://example.test/\r\n" }, name: "CRLF line endings" },
    { files: { "project/.npmrc": "# first\n; second\nscript-shell=/bin/bash\n; last\n" }, name: "comment lines" },
    { files: { "project/.npmrc": "script-shell=/bin/bash ; inline\n" }, name: "inline ; comment" },
    { files: { "project/.npmrc": "script-shell=/bin/bash # inline\n" }, name: "inline # comment" },
    { files: { "project/.npmrc": "script-shell=\"/bin/bash\"\n" }, name: "double-quoted value" },
    { files: { "project/.npmrc": "script-shell='/bin/bash'\n" }, name: "single-quoted value" },
    { files: { "project/.npmrc": "script-shell=\"  /bin/bash  \"\n" }, name: "quoted value with inner whitespace" },
    { files: { "project/.npmrc": "script-shell=/bin/sh\nscript-shell=/bin/bash\n" }, name: "the last duplicate wins" },
    {
        files: { "project/.npmrc": "//registry.npmjs.org/:_authToken=${NPM_TOKEN}\nscript-shell=/bin/bash\n" },
        name: "an unrelated ${VAR} in another value",
    },
    { cwd: "project/src/deep", files: { "project/.npmrc": "script-shell=/bin/bash\n", "project/src/deep/file.txt": "x" }, name: "run from a nested directory" },
    {
        cwd: "project/node_modules",
        files: { "project/.npmrc": "script-shell=/bin/bash\n", "project/node_modules/.keep": "x" },
        name: "run from inside node_modules",
    },
    { files: { "project/.npmrc": "script-shell=/bin/bash\n", "project/package.json": "{\"name\":\"a\"}" }, name: "a project package.json with a name" },
    {
        env: { NPM_CONFIG_USERCONFIG: "{root}/elsewhere/rc" },
        files: { "elsewhere/rc": "script-shell=/bin/zsh\n", "home/.npmrc": "script-shell=/bin/ksh\n" },
        name: "NPM_CONFIG_USERCONFIG",
    },
    {
        env: { npm_config_globalconfig: "", NPM_CONFIG_GLOBALCONFIG: "{root}/elsewhere/rc" },
        files: { "elsewhere/rc": "script-shell=/bin/zsh\n" },
        name: "NPM_CONFIG_GLOBALCONFIG",
    },
    {
        env: { npm_config_globalconfig: "", NPM_CONFIG_PREFIX: "{root}/prefix" },
        files: { "prefix/etc/npmrc": "script-shell=/bin/zsh\n" },
        name: "NPM_CONFIG_PREFIX moves the global npmrc",
    },
    {
        env: { npm_config_globalconfig: "", PREFIX: "{root}/prefix" },
        files: { "prefix/etc/npmrc": "script-shell=/bin/zsh\n" },
        name: "PREFIX moves the global npmrc",
    },
    {
        env: { npm_config_globalconfig: "" },
        files: { "home/.npmrc": "prefix={root}/prefix\n", "prefix/etc/npmrc": "script-shell=/bin/zsh\n" },
        name: "prefix in the user file moves the global npmrc",
    },
    { env: { HOME: "{root}/project" }, files: { "project/.npmrc": "script-shell=/bin/zsh\n" }, name: "the project .npmrc is the user .npmrc" },
    { files: { "project/.npmrc": "registry=https://example.test/\n@scope:registry=https://scope.test/\nca[]=x\n" }, name: "unrelated keys" },
];

// Cases the reader must hand to npm instead of answering.
const uncertain: Scenario[] = [
    { files: { "project/.npmrc": "script-shell=${MY_SHELL}\n" }, name: "${VAR} in the value" },
    { env: { npm_config_script_shell: "${MY_SHELL}" }, name: "${VAR} in an env value" },
    { files: { "project/.npmrc": "${KEY}=/bin/bash\n" }, name: "${VAR} in a key" },
    { files: { "project/.npmrc": "script-shell\n" }, name: "key without a value" },
    { files: { "project/.npmrc": "script-shell=true\n" }, name: "boolean value" },
    { files: { "project/.npmrc": "script_shell=/bin/bash\n" }, name: "underscore key in a file" },
    { files: { "project/.npmrc": "SCRIPT-SHELL=/bin/bash\n" }, name: "upper-case key in a file" },
    { files: { "project/.npmrc": "script-shell[]=/bin/bash\n" }, name: "array key" },
    { files: { "project/.npmrc": "[section]\nscript-shell=/bin/bash\n" }, name: "section header" },
    { files: { "project/.npmrc": "script-shell=C:\\bin\\bash.exe\n" }, name: "backslash in the value" },
    { files: { "project/.npmrc": Buffer.from([0x73, 0x68, 0x3d, 0xff, 0xfe, 0x0a]) }, name: "non-UTF-8 file" },
    { files: { "project/.npmrc": "\uFEFFscript-shell=/bin/bash\n" }, name: "byte order mark" },
    { files: { "project/.npmrc": "script-shell='true'\n" }, name: "single-quoted word that JSON decodes to a boolean" },
    { env: { npm_config_global: "true" }, name: "global mode" },
    { env: { npm_config_location: "global" }, name: "location global" },
    { env: { NPM_CONFIG_SCRIPT_SHELL: "/bin/a", npm_config_script_shell: "/bin/b" }, name: "two spellings of one variable" },
    { files: { "package.json": "{\"workspaces\":[\"project\"]}" }, name: "a workspace root above the project" },
    { files: { "package.json": "{not json" }, name: "an unreadable package.json above the project" },
    { files: { "global/npmrc/inner": "x" }, name: "an npmrc that is a directory" },
    { env: { NPM_CONFIG_USERCONFIG: "{root}/global/npmrc" }, name: "one file loaded as two layers" },
];

describe(readScriptShellFromNpmConfig, () => {
    afterAll(() => {
        for (const root of roots) {
            rmSync(root, { force: true, recursive: true });
        }
    });

    describe.runIf(realNpm !== undefined)("against the real `npm config get script-shell`", () => {
        it.each(certain)("should answer like npm: $name", (scenario) => {
            expect.assertions(2);

            const built = build(scenario);
            const fromFiles = readScriptShellFromNpmConfig(withRealNpm(built));

            // The reader had to be sure, otherwise it would not save the subprocess.
            expect(fromFiles).toBeDefined();
            expect(toShell(fromFiles)).toBe(toShell(askNpm("script-shell", built)));
        });

        it("should read the same files npm reads when nothing moves them", () => {
            expect.assertions(3);

            const built = build({ env: { npm_config_globalconfig: "" }, name: "defaults" });
            const { sources } = resolveNpmScriptShell(withRealNpm(built));

            expect(sources.global).toBe(askNpm("globalconfig", built));
            expect(sources.user).toBe(askNpm("userconfig", built));
            expect(sources.project).toBe(join(built.cwd, ".npmrc"));
        });

        it("should find the global npmrc through symlinks to node and npm", () => {
            expect.assertions(2);

            const built = build({ env: { npm_config_globalconfig: "" }, name: "symlinked launchers" });
            const bin = join(built.root, "bin");
            const real = realNpm as ReturnType<typeof locateNpm>;

            mkdirSync(bin);
            symlinkSync(real.execPath, join(bin, "node"));
            symlinkSync(join(real.npmPath, "bin", "npm-cli.js"), join(bin, "npm"));

            const linked = { ...built, env: { ...built.env, PATH: bin } };
            const context = { cwd: linked.cwd, env: linked.env, ...locateNpm(linked.env) };

            expect(context.execPath).toBe(real.execPath);
            expect(resolveNpmScriptShell(context).sources.global).toBe(askNpm("globalconfig", linked));
        });
    });

    // The reader hands every Windows lookup to npm, so only the Windows case itself applies there.
    describe.skipIf(process.platform === "win32")("without npm", () => {
        it.each(certain)("should be sure of: $name", (scenario) => {
            expect.assertions(1);

            expect(readScriptShellFromNpmConfig(withFakeNpm(build(scenario)))).toBeDefined();
        });

        it.each(uncertain)("should hand over to npm for: $name", (scenario) => {
            expect.assertions(1);

            expect(readScriptShellFromNpmConfig(withFakeNpm(build(scenario)))).toBeUndefined();
        });

        it("should read the built-in npmrc of the npm package, below the other layers", () => {
            expect.assertions(3);

            const built = build({ files: { "lib/node_modules/npm/npmrc": "script-shell=/bin/builtin\n" }, name: "builtin" });
            const context = withFakeNpm(built);

            expect(readScriptShellFromNpmConfig(context)).toBe("/bin/builtin");

            mkdirSync(join(built.root, "global"));
            writeFileSync(join(built.root, "global", "npmrc"), "script-shell=/bin/global\n");

            expect(readScriptShellFromNpmConfig(context)).toBe("/bin/global");
            expect(readScriptShellFromNpmConfig({ ...context, env: { ...context.env, npm_config_script_shell: "/bin/env" } })).toBe("/bin/env");
        });

        it("should default the global npmrc to <prefix>/etc/npmrc, where the prefix is two levels above node", () => {
            expect.assertions(1);

            const built = build({ env: { npm_config_globalconfig: "" }, files: { "prefix/etc/npmrc": "script-shell=/bin/zsh\n" }, name: "prefix" });

            expect(readScriptShellFromNpmConfig({ ...withFakeNpm(built), execPath: join(built.root, "prefix", "bin", "node") })).toBe("/bin/zsh");
        });
    });

    describe("on any platform", () => {
        it("should return undefined on Windows", () => {
            expect.assertions(1);

            expect(readScriptShellFromNpmConfig(withFakeNpm(build({ name: "windows" })), "win32")).toBeUndefined();
        });

        it("should return undefined when PATH holds no npm", () => {
            expect.assertions(1);

            expect(readScriptShellFromNpmConfig({ cwd: tmpdir(), env: { PATH: join(tmpdir(), "no-such-directory") } })).toBeUndefined();
        });
    });
});
