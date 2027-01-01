import type { CommandExecute, Toolbox } from "@visulima/cerebro";
import { bold, cyan, dim } from "@visulima/colorize";
import { isAbsolute, resolve } from "@visulima/path";

import { VisUserError } from "../../errors/vis-user-error";
import { discoverTemplates } from "../../generate/discover";
import { collectOptions } from "../../generate/prompts";
import { fetchRemoteTemplate, isRemoteSource } from "../../generate/remote";
import { runTemplate } from "../../generate/runner";
import type { DiscoveredTemplate, Template, Variable } from "../../generate/types";
import { pail } from "../../io/logger";
import type { GenerateOptions } from "./index";

interface TemplateListEntry {
    description?: string;
    name: string;
    path: string;
    source: DiscoveredTemplate["source"];
}

const toListEntry = async (template: DiscoveredTemplate): Promise<TemplateListEntry> => {
    let description: string | undefined;

    try {
        const loaded = await template.load();

        description = loaded.about?.description;
    } catch {
        // Best-effort — listing must not fail if a single template throws on load.
    }

    return { description, name: template.name, path: template.path, source: template.source };
};

interface VariableSummary {
    default?: boolean | number | string | string[];
    multiple?: boolean;
    name: string;
    order?: number;
    prompt?: string;
    required?: boolean;
    type: Variable["type"];
    values?: string[];
}

const summarizeVariable = (name: string, variable: Variable): VariableSummary => {
    const summary: VariableSummary = {
        default: variable.default,
        name,
        order: variable.order,
        prompt: variable.prompt,
        required: variable.required,
        type: variable.type,
    };

    if (variable.type === "enum") {
        summary.multiple = variable.multiple;
        summary.values = variable.values;
    }

    return summary;
};

const describeTemplate = async (
    discovered: DiscoveredTemplate,
): Promise<{
    description: string;
    destination?: string;
    name: string;
    path: string;
    source: DiscoveredTemplate["source"];
    variables: VariableSummary[];
}> => {
    const loaded = await discovered.load();
    // Match the prompt sort: missing order behaves as 0, then alphabetical.
    const variables = Object.entries(loaded.options ?? {})
        .sort(([nameA, a], [nameB, b]) => {
            const orderA = a.order ?? 0;
            const orderB = b.order ?? 0;

            return orderA === orderB ? nameA.localeCompare(nameB) : orderA - orderB;
        })
        .map(([name, variable]) => summarizeVariable(name, variable));

    return {
        description: loaded.about?.description ?? "",
        destination: loaded.destination,
        name: discovered.name,
        path: discovered.path,
        source: discovered.source,
        variables,
    };
};

const printList = (templates: DiscoveredTemplate[]): void => {
    if (templates.length === 0) {
        pail.info("No templates found.");
        pail.notice("Create one at .vis/templates/<name>.ts (programmatic) or .vis/templates/<name>/ (moon-format with template.yml).");

        return;
    }

    pail.info("Available templates:");

    for (const template of templates) {
        const tag = dim(`(${template.source})`);

        process.stderr.write(`  ${bold(cyan(template.name))} ${tag}\n`);
    }
};

export const parsePassthroughOverrides = (
    extraArguments: string[],
): { bareFlags: string[]; overrides: Record<string, string>; remaining: string[]; spacedValues: Record<string, string> } => {
    const overrides: Record<string, string> = {};
    const remaining: string[] = [];
    const bareFlags: string[] = [];
    const spacedValues: Record<string, string> = {};
    // The last spelling of a key wins, so an earlier bare flag and its spaced value are forgotten.
    const settle = (key: string): void => {
        Reflect.deleteProperty(spacedValues, key);

        const position = bareFlags.indexOf(key);

        if (position !== -1) {
            bareFlags.splice(position, 1);
        }
    };

    for (let index = 0; index < extraArguments.length; index++) {
        const argument = extraArguments[index]!;

        if (!argument.startsWith("--")) {
            remaining.push(argument);
            continue;
        }

        const equalsIndex = argument.indexOf("=");

        if (equalsIndex === -1) {
            // Boolean flag: `--name`
            const key = argument.slice(2);

            if (key.startsWith("no-")) {
                settle(key.slice(3));
                overrides[key.slice(3)] = "false";
            } else {
                settle(key);
                overrides[key] = "true";
                bareFlags.push(key);

                // The token after a bare `--name` may be its value (`--name value`). Whether it is
                // depends on the option's declared type, which is known only once the template is
                // loaded, so it is kept here and settled by `resolveBareFlags`.
                const next = extraArguments[index + 1];

                if (next !== undefined && !next.startsWith("-")) {
                    spacedValues[key] = next;
                }
            }

            continue;
        }

        const key = argument.slice(2, equalsIndex);
        const value = argument.slice(equalsIndex + 1);

        settle(key);
        overrides[key] = value;
    }

    return { bareFlags, overrides, remaining, spacedValues };
};

/**
 * Settles the bare `--name` flags against the template's declared options. A bare flag is `"true"`,
 * which is right for a boolean option only. For any other option the token after it is its value
 * (`--name value`), so both spellings give the same result; with no such token the run fails rather
 * than pass the string `"true"`. A value that starts with `-` has to use `--name=-value`. For a
 * boolean or undeclared flag, a token after it is not a value: it is ignored, and that is warned.
 * @param parsed What `parsePassthroughOverrides` returned.
 * @param parsed.bareFlags The flags written without a value.
 * @param parsed.overrides The overrides by option name; updated in place with each value read from the token after its flag.
 * @param parsed.spacedValues The token after each bare flag, when it does not start with `-`.
 * @param variables The template's declared options.
 * @param onWarning Receives the warning for an ignored token.
 * @throws VisUserError when a non-boolean option is given without a value.
 */
export const resolveBareFlags = (
    parsed: { bareFlags: string[]; overrides: Record<string, string>; spacedValues: Record<string, string> },
    variables: Record<string, Variable>,
    onWarning: (message: string) => void,
): void => {
    for (const key of parsed.bareFlags) {
        const variable = variables[key];
        const spaced = parsed.spacedValues[key];

        if (variable && variable.type !== "boolean") {
            if (spaced === undefined) {
                throw new VisUserError(`--${key} needs a value. Write --${key}=<value> or --${key} <value>; a value that starts with "-" has to use the --${key}=<value> form.`);
            }

            parsed.overrides[key] = spaced;
        } else if (spaced !== undefined) {
            onWarning(`\`--${key} ${spaced}\` was read as boolean \`--${key}=true\` and \`${spaced}\` was ignored. For a value use \`--${key}=${spaced}\`.`);
        }
    }
};

const pickInteractive = async (templates: DiscoveredTemplate[]): Promise<string> => {
    const { createInterface } = await import("node:readline");
    const rl = createInterface({ input: process.stdin, output: process.stderr });

    try {
        process.stderr.write(`  ${bold(cyan("vis generate"))} ${dim("— pick a template")}\n\n`);

        for (const [index, template] of templates.entries()) {
            const prefix = bold(cyan(`  ${String(index + 1)}.`));

            process.stderr.write(`${prefix} ${template.name} ${dim(`(${template.source})`)}\n`);
        }

        return new Promise((_resolve, reject) => {
            rl.question(`\n  ${dim(`Enter choice (1-${String(templates.length)}):`)} `, (answer) => {
                const picked = Number.parseInt(answer.trim(), 10);

                if (Number.isInteger(picked) && picked >= 1 && picked <= templates.length) {
                    _resolve(templates[picked - 1]!.name);
                } else {
                    reject(new Error("Invalid choice."));
                }
            });
        });
    } finally {
        rl.close();
    }
};

const execute = async ({ argument, options, rawUnknown, visConfig, workspaceRoot: wsRoot }: Toolbox<Console, GenerateOptions>): Promise<void> => {
    const cwd = ((options as Record<string, unknown>).cwd as string | undefined) || wsRoot || process.cwd();
    const workspaceRoot = wsRoot ?? cwd;
    const generatorConfig = visConfig?.generator;
    const args: string[] = Array.isArray(argument) ? argument : argument ? [argument] : [];

    // --list short-circuits before remote fetch.
    if (options.list) {
        const discovered = discoverTemplates({
            extraDirectories: generatorConfig?.templates ?? [],
            onWarning: (message: string) => {
                pail.warn(message);
            },
            workspaceRoot,
        });

        if (options.json) {
            const entries = await Promise.all(discovered.map((t) => toListEntry(t)));

            process.stdout.write(`${JSON.stringify(entries, null, 2)}\n`);

            return;
        }

        printList(discovered);

        return;
    }

    // --describe short-circuits before remote fetch / produce.
    if (options.describe) {
        const wanted = args[0];

        if (!wanted) {
            throw new Error("`--describe` requires a template name. Run `vis generate --list` to see available templates.");
        }

        const discovered = discoverTemplates({
            extraDirectories: generatorConfig?.templates ?? [],
            onWarning: (message: string) => {
                pail.warn(message);
            },
            workspaceRoot,
        });
        const match = discovered.find((t) => t.name === wanted);

        if (!match) {
            throw new Error(`Template "${wanted}" not found. Run \`vis generate --list\` to see available templates.`);
        }

        const described = await describeTemplate(match);

        if (options.json) {
            process.stdout.write(`${JSON.stringify(described, null, 2)}\n`);

            return;
        }

        pail.info(`Template: ${bold(cyan(described.name))} ${dim(`(${described.source})`)}`);

        if (described.description) {
            pail.info(described.description);
        }

        if (described.destination) {
            pail.info(`Destination: ${dim(described.destination)}`);
        }

        if (described.variables.length === 0) {
            pail.info("No variables.");
        } else {
            pail.info("Variables:");

            for (const variable of described.variables) {
                const flags: string[] = [variable.type];

                if (variable.required) {
                    flags.push("required");
                }

                if (variable.default !== undefined) {
                    flags.push(`default=${JSON.stringify(variable.default)}`);
                }

                if (variable.values) {
                    flags.push(`values=${variable.values.join("|")}`);
                }

                process.stderr.write(`  ${bold(cyan(variable.name))} ${dim(`(${flags.join(", ")})`)}\n`);
            }
        }

        return;
    }

    // `rawUnknown` is cerebro's buffer of tokens command-line-args
    // couldn't assign — populated from the `--`-separated tail
    // (`vis generate pkg -- --foo=bar`). Fall back to an argv walk
    // on older cerebro versions that don't surface the field yet.
    let passthrough: string[] = [...(rawUnknown ?? [])];

    if (passthrough.length === 0) {
        const rawArgv = process.argv.slice(2);
        const argvDashIndex = rawArgv.indexOf("--");

        if (argvDashIndex !== -1) {
            passthrough = rawArgv.slice(argvDashIndex + 1);
        }
    }

    // Legacy safety net: if a future cerebro ever started forwarding
    // the tail into `args`, keep honoring it.
    const legacyDashIndex = args.indexOf("--");
    const legacyExtras = legacyDashIndex === -1 ? [] : args.slice(legacyDashIndex + 1);
    const ownArgs = legacyDashIndex === -1 ? args : args.slice(0, legacyDashIndex);
    const parsedOverrides = parsePassthroughOverrides([...legacyExtras, ...passthrough]);
    const { overrides } = parsedOverrides;

    let template: Template | undefined;
    let templateName: string | undefined;
    let templateDestination: string | undefined;

    const input = ownArgs[0];

    let remoteCleanup: (() => void) | undefined;

    if (input && isRemoteSource(input)) {
        const fetched = await fetchRemoteTemplate(input, {
            auth: generatorConfig?.auth,
            preferOffline: Boolean(options.preferOffline) || generatorConfig?.preferOffline,
        });

        remoteCleanup = fetched.cleanup;

        try {
            const discovered = discoverTemplates({ extraDirectories: [fetched.directory], workspaceRoot });
            const remoteTemplate = discovered.find((t) => t.path.startsWith(fetched.directory));

            if (!remoteTemplate) {
                throw new Error(`Downloaded template at ${fetched.directory} contains no template.yml or *.ts entrypoint.`);
            }

            // Load into memory BEFORE we let the tmp dir go — the moon
            // adapter pre-reads every template file at load time, so
            // the Template returned by `load()` is fully self-contained.
            template = await remoteTemplate.load();
            templateName = remoteTemplate.name;
            templateDestination = template.destination;
        } catch (error) {
            remoteCleanup();
            throw error;
        }
    } else {
        const discovered = discoverTemplates({
            extraDirectories: generatorConfig?.templates ?? [],
            onWarning: (message: string) => {
                pail.warn(message);
            },
            workspaceRoot,
        });

        if (discovered.length === 0) {
            throw new Error("No templates found. Create one at .vis/templates/<name>.ts or .vis/templates/<name>/template.yml.");
        }

        let wanted: string;

        if (input) {
            wanted = input;
        } else if ((options as Record<string, unknown>).interactive === false || !process.stdin.isTTY) {
            throw new Error("No template specified. Pass a template name (see `vis generate --list`) or run interactively in a terminal.");
        } else {
            wanted = await pickInteractive(discovered);
        }

        const match = discovered.find((t) => t.name === wanted);

        if (!match) {
            throw new Error(`Template "${wanted}" not found. Run 'vis generate --list' to see available templates.`);
        }

        template = await match.load();
        templateName = match.name;
        templateDestination = template.destination;
    }

    const toFlag = options.to;
    const dryRun = Boolean(options.dryRun);
    const force = Boolean(options.force);
    const useDefaults = Boolean(options.defaults);
    const skipScripts = Boolean(options.skipScripts);
    const isInteractive = (options as Record<string, unknown>).interactive !== false && Boolean(process.stdin.isTTY) && !useDefaults;

    let destinationInput: string;

    if (toFlag) {
        destinationInput = toFlag;
    } else if (templateDestination) {
        destinationInput = templateDestination;
    } else {
        destinationInput = ".";
    }

    const destination = isAbsolute(destinationInput) ? destinationInput : resolve(cwd, destinationInput);

    pail.info(`Template: ${bold(cyan(templateName))}`);
    pail.info(`Target:   ${dim(destination)}`);
    process.stderr.write("\n");

    const variables = template.options ?? {};

    resolveBareFlags(parsedOverrides, variables, (message) => {
        pail.warn(message);
    });

    const collectedOptions = await collectOptions({
        defaults: useDefaults,
        interactive: isInteractive,
        overrides,
        variables,
    });

    try {
        await runTemplate(template, {
            cwd,
            destination,
            dryRun,
            force,
            options: collectedOptions,
            skipScripts,
            workspaceRoot,
        });

        if (!dryRun) {
            process.stderr.write("\n");
            pail.success(`Template '${templateName}' applied.`);
        }
    } finally {
        remoteCleanup?.();
    }
};

// fallow-ignore-next-line unused-export -- lazy-loaded command entry (cerebro loader/lazyNamed dynamic import)
export default execute as CommandExecute<Toolbox>;
