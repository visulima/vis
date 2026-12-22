import { writeFileSync } from "node:fs";

import type { Plugin } from "@visulima/cerebro";
import { bold, cyan, red, yellow } from "@visulima/colorize";
import { isAccessibleSync } from "@visulima/fs";
import { findMonorepoRootSync } from "@visulima/package";
import { join, resolve } from "@visulima/path";
import isInCi from "is-in-ci";

import { groupListing } from "../../bin/group-listing.mjs";
import { findVisConfigFile, loadVisConfig } from "../config/config";
import type { VisConfig } from "../config/workspace";
import { isUserError, VisUserError } from "../errors/vis-user-error";
import getPackageVersion from "../util/package-version";

const DENO_FILES = ["deno.json", "deno.jsonc", "deno.lock"];
const JS_LOCKFILES = ["bun.lock", "bun.lockb", "npm-shrinkwrap.json", "package-lock.json", "pnpm-lock.yaml", "yarn.lock"];

/**
 * Commands that run even when `vis.config.ts` is broken. `doctor` renders the failure itself,
 * `init` is how a user regenerates a config, and `implode` removes vis's files.
 */
const CONFIG_ERROR_TOLERANT_COMMANDS = new Set(["create", "doctor", "help", "implode", "init"]);

/**
 * Locate the workspace root from `cwd`. `findMonorepoRootSync` throws when nothing matches, which
 * is a normal outcome here (the caller decides what it means), so only that case returns `undefined`.
 * @param cwd Directory to search upwards from.
 * @returns The workspace root, or `undefined` outside a workspace.
 */
const findWorkspaceRoot = (cwd: string): string | undefined => {
    try {
        return findMonorepoRootSync(cwd).path;
    } catch (error: unknown) {
        if (error instanceof Error && error.message.startsWith("No monorepo root")) {
            return undefined;
        }

        throw error;
    }
};

/**
 * The lines that explain a config which failed to load. The hint points at the error, never at
 * deleting the file: a one-line mistake should not cost the whole config.
 * @param configFile Path of the config that failed.
 * @param message The loader's error message.
 * @returns Lines ready to print, without a trailing newline.
 */
const configFailureLines = (configFile: string, message: string): string[] => {
    const lines = [red(bold(`\u2716 Failed to load ${configFile}`)), `  ${message}`, ""];

    if (message.includes("Cannot find module")) {
        const moduleMatch = /Cannot find module '([^']+)'/.exec(message);
        const moduleName = moduleMatch?.[1] ?? "unknown";

        lines.push(`${yellow("\u2192 Hint:")} The module ${bold(moduleName)} could not be resolved.`);

        if (moduleName.includes("@visulima/vis")) {
            lines.push("  This usually means the package isn't installed or the export path changed.", `  Try: ${cyan("pnpm add @visulima/vis")}`);
        } else {
            lines.push(`  Try: ${cyan(`pnpm add ${moduleName}`)}`);
        }
    } else if (message.includes("SyntaxError") || message.includes("Unexpected token")) {
        lines.push(`${yellow("\u2192 Hint:")} The config file has a syntax error. Fix the line named above in ${configFile}.`);
    } else {
        lines.push(`${yellow("\u2192 Hint:")} Fix the error above in ${configFile}, then run the command again.`);
    }

    return lines;
};

/**
 * Deno is no longer a runtime or package manager vis supports. A Deno-only
 * project has no JS lockfile, so the installer falls back to pnpm; say so
 * instead of doing it silently.
 * @param logger Console-like sink for the warning.
 * @param root Workspace root to inspect (only that directory, not its parents).
 */
const warnIfDenoOnlyProject = (logger: Pick<Console, "warn">, root: string): void => {
    const hasDeno = DENO_FILES.some((file) => isAccessibleSync(join(root, file)));
    const hasJsLockfile = JS_LOCKFILES.some((file) => isAccessibleSync(join(root, file)));

    if (hasDeno && !hasJsLockfile) {
        logger.warn(
            `Deno is no longer supported. ${root} has Deno files but no JavaScript lockfile, so vis falls back to pnpm. Add your package manager's lockfile or pass --installer.`,
        );
    }
};

const configLoaderPlugin: Plugin = {
    beforeCommand: async (toolbox) => {
        try {
            const cwdOption = toolbox.options?.cwd as string | undefined;
            // `vis cache` is served as `vis help cache`, so the group name is not the command that runs.
            const command = groupListing(process.argv.slice(2))?.argv[0] ?? process.argv[2] ?? "";
            let configOption = toolbox.options?.config as string | undefined;

            // `vis secrets --config rules.json` predates `--rules-config`. On secrets, --config now means the
            // vis config, so a JSON path is moved to its old meaning here, with a warning, rather than failing.
            if (command === "secrets" && configOption && /\.json$/iu.test(configOption) && toolbox.options && !toolbox.options["rulesConfig"]) {
                toolbox.logger.warn(`--config ${configOption} on vis secrets is now --rules-config ${configOption}. Use --rules-config; --config is the vis config file.`);
                toolbox.options["rulesConfig"] = configOption;
                configOption = undefined;
            }

            const isHelpOrVersion = ["--help", "-h", "--version", "-V"].some((flag) => process.argv.includes(flag));
            let workspaceRoot: string | undefined;

            if (cwdOption) {
                workspaceRoot = resolve(process.cwd(), cwdOption);
            } else {
                // bin.ts resolved + stashed the monorepo root for its
                // own needs (terminal title). Reuse it instead of
                // walking the directory tree a second time.
                const cached = process.env["VIS_MONOREPO_ROOT"];

                workspaceRoot = cached && cached.length > 0 ? cached : findWorkspaceRoot(process.cwd());
            }

            if (workspaceRoot === undefined) {
                // Outside a workspace nothing reads vis.config.ts, so say so rather than let a
                // config's settings (secrets excludes, for one) be silently ignored.
                const ignoredConfig = configOption ? resolve(process.cwd(), configOption) : findVisConfigFile(process.cwd());

                if (ignoredConfig && !isHelpOrVersion) {
                    toolbox.logger.warn(`No workspace found, so vis is ignoring ${ignoredConfig}. Run this command inside a workspace to use it.`);
                }

                toolbox.visConfig = {};

                return;
            }

            toolbox.workspaceRoot = workspaceRoot;

            warnIfDenoOnlyProject(toolbox.logger, workspaceRoot);

            // --config wins over discovery: resolve against cwd so users
            // can point at any file regardless of workspaceRoot.
            const explicitConfigPath = configOption ? resolve(process.cwd(), configOption) : undefined;

            // Cache the config-file path so the three callers below
            // (load, error handler, first-run hint) share one
            // directory-scan instead of each running their own.
            let configFilePath = explicitConfigPath ?? findVisConfigFile(workspaceRoot);

            try {
                toolbox.visConfig = await loadVisConfig(workspaceRoot, explicitConfigPath ? { explicitConfigPath } : undefined);

                const constraint = (toolbox.visConfig as VisConfig | undefined)?.versionConstraint;

                if (constraint) {
                    // semver is only needed to check a configured constraint, so a run without one never loads it.
                    const { satisfies, validRange } = await import("semver");

                    if (!validRange(constraint)) {
                        throw new VisUserError(
                            [
                                red(bold("\u2716 Invalid versionConstraint")),
                                `  vis.config.ts has versionConstraint ${bold(JSON.stringify(constraint))}, which is not a valid semver range.`,
                            ].join("\n"),
                        );
                    }

                    if (!satisfies(getPackageVersion(), constraint)) {
                        throw new VisUserError(
                            [
                                red(bold("\u2716 vis version too old")),
                                `  vis.config.ts requires vis ${bold(constraint)}, but the current version is ${bold(getPackageVersion())}.`,
                                `  ${yellow("\u2192")} Upgrade: ${cyan("pnpm add -D @visulima/vis@latest")}`,
                            ].join("\n"),
                        );
                    }
                }
            } catch (configError: unknown) {
                // The version gates above throw user errors of their own; they are not load failures.
                if (isUserError(configError)) {
                    throw configError;
                }

                const configFile = configFilePath;
                const message = configError instanceof Error ? configError.message : String(configError);

                toolbox.visConfigError = { file: configFile ?? undefined, message };

                // A config that does not load fails the command. Running it on defaults would switch off
                // every gate it configures (secrets excludes, security policy, task inputs) while the run
                // still reports success. Only the commands that render the failure themselves carry on.
                if (!CONFIG_ERROR_TOLERANT_COMMANDS.has(command) && !isHelpOrVersion) {
                    throw new VisUserError(configFailureLines(configFile ?? "vis.config.ts", message).join("\n"));
                }

                // In an interactive terminal we let the command surface
                // the failure (e.g. doctor's ConfigBanner) so we don't
                // double-print the error block right above the TUI.
                // Non-TTY runs (CI, pipes) still get the loud diagnostic.
                const suppressInline = Boolean(process.stdout.isTTY) && !isInCi;

                if (configFile && !suppressInline) {
                    for (const line of configFailureLines(configFile, message)) {
                        toolbox.logger.error(line);
                    }

                    toolbox.logger.error("  Continuing with default settings.\n");
                }

                toolbox.visConfig = {};
            }

            // First-run detection: prompt to create config when missing
            const skipHint = new Set(["--help", "--version", "-h", "-V", "create", "help", "implode", "init"]);

            if (!skipHint.has(command) && !configFilePath && !isInCi) {
                if (process.stdin.isTTY) {
                    // The prompt is the only user of readline, so it is loaded here rather than at startup.
                    const { createInterface } = await import("node:readline");
                    const rl = createInterface({ input: process.stdin, output: process.stderr });
                    const answer = await new Promise<string>((_resolve) => {
                        rl.question(
                            "\u001B[36;1m?\u001B[0m \u001B[1mNo vis.config.ts found. Create one with best-practice security defaults?\u001B[0m \u001B[90m(\u001B[92mY\u001B[90m/n)\u001B[0m ",
                            _resolve,
                        );
                        rl.on("SIGINT", () => {
                            rl.close();
                            _resolve("n");
                        });
                    });

                    rl.close();

                    const shouldInit = !answer.trim() || answer.trim().toLowerCase() === "y" || answer.trim().toLowerCase() === "yes";

                    if (shouldInit) {
                        const configPath = join(workspaceRoot, "vis.config.ts");
                        const content = [
                            "import { defineConfig } from \"@visulima/vis/config\";",
                            "",
                            "// Secure defaults are applied automatically by defineConfig().",
                            "// You only need to add allowBuilds for packages with build scripts.",
                            "// Run 'vis check --security-config' to see all active settings.",
                            "export default defineConfig({",
                            "    security: {",
                            "        allowBuilds: {",
                            "            // \"esbuild\": true,",
                            "        },",
                            "    },",
                            "});",
                            "",
                        ].join("\n");

                        writeFileSync(configPath, content);
                        toolbox.logger.info(`\u2713 Created ${configPath}\n`);
                        toolbox.visConfig = await loadVisConfig(workspaceRoot);
                        configFilePath = configPath;
                    }
                } else {
                    toolbox.logger.warn("No vis.config.ts found. Run 'vis init' to create one with best-practice security defaults.");
                }
            }
        } catch (error: unknown) {
            if (isUserError(error)) {
                throw error;
            }

            if (error instanceof Error && !error.message.includes("monorepo root")) {
                toolbox.logger.warn(`Failed to detect workspace: ${error.message}`);
            }

            toolbox.visConfig = {};
        }
    },
    name: "config-loader",
};

export default configLoaderPlugin;
