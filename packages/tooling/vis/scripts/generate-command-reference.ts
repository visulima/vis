#!/usr/bin/env node
/**
 * Regenerate `docs/commands/reference.mdx`: one page that lists every public
 * `vis` command and subcommand with its aliases, argument and options (name,
 * alias, type, default, description).
 *
 * Usage:
 *   pnpm --filter @visulima/vis run generate:command-reference
 *
 * The page is rendered from `native/cli/src/manifest.json`, so run
 * `generate:command-manifest` first when a command or option changed. Do not
 * hand-edit the output: `__tests__/native/command-docs.test.ts` fails when it
 * drifts; `check:command-reference-drift` is the local equivalent.
 *
 * Hidden commands and options (the `--no-*` forms of negatable flags) are left
 * out; the description of the positive flag already names its negation.
 */

import { existsSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const PACKAGE_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const MANIFEST_FILE = resolve(PACKAGE_ROOT, "native/cli/src/manifest.json");
const COMMANDS_DOCS = resolve(PACKAGE_ROOT, "docs/commands");

export const REFERENCE_FILE = resolve(COMMANDS_DOCS, "reference.mdx");

/** Commands whose detail page carries a different file name than the command: `upgrade.mdx` documents `self-update` (the page predates the command's name). */
export const PAGE_FOR_COMMAND: Record<string, string> = { "self-update": "upgrade" };

/**
 * Options a command reads from its own argument list instead of declaring them, so the manifest does not carry them.
 * `vis x` reads these two only before the file name.
 */
const UNDECLARED_OPTIONS: Record<string, ManifestOption[]> = {
    x: [
        { defaultValue: false, description: "Run the file on plain Node with no augmentation. Read only before the file name.", name: "node", type: "boolean" },
        {
            description: "Run under `node` or `bun`. Overrides `VIS_RUNTIME` and the lockfile detection. Read only before the file name.",
            name: "runtime",
            type: "string",
        },
    ],
};

/** The `docs/commands/<page>.mdx` file stem for a command's first word. */
export const pageFor = (word: string): string => PAGE_FOR_COMMAND[word] ?? word;

interface ManifestOption {
    alias?: string;
    defaultValue?: unknown;
    description: string;
    hidden?: boolean;
    multiple?: boolean;
    name: string;
    required?: boolean;
    type?: string;
}

interface ManifestArgument {
    choices?: string[];
    description: string;
    hidden?: boolean;
    multiple?: boolean;
    name: string;
    required?: boolean;
}

interface ManifestCommand {
    alias?: string[];
    argument?: ManifestArgument;
    arguments?: ManifestArgument[];
    commandPath?: string[];
    description: string;
    group?: string;
    hidden?: boolean;
    lean?: boolean;
    name: string;
    options?: ManifestOption[];
}

export interface Manifest {
    commands: ManifestCommand[];
    globalOptions: ManifestOption[];
    leanGlobalOptions: ManifestOption[];
}

const UNGROUPED = "Other";

/** The space-joined path of a command (`hook install`). */
export const commandPath = (command: ManifestCommand): string => [...(command.commandPath ?? []), command.name].join(" ");

/** Every first word of the public (non-hidden) commands in the manifest. */
export const publicFirstWords = (manifest: Manifest): string[] => [
    ...new Set(manifest.commands.filter((command) => command.hidden !== true).map((command) => commandPath(command).split(" ")[0] as string)),
];

const escapeProse = (text: string): string =>
    text.replaceAll("\\", "\\\\").replaceAll(/[{}*<>|]/g, (character) => (character === "<" ? "&lt;" : character === ">" ? "&gt;" : `\\${character}`));

/**
 * Escape what MDX would read as markup or a table separator. Backtick code spans are
 * kept verbatim (MDX does not parse inside them) apart from `|`, which still ends a table cell.
 */
const escapeText = (text: string): string =>
    text
        .replaceAll(/\s*\n\s*/g, " ")
        .trim()
        .split(/(`[^`]*`)/)
        .map((part, index) => (index % 2 === 1 ? part.replaceAll("|", "\\|") : escapeProse(part)))
        .join("");

const formatDefault = (value: unknown): string => (value === undefined ? "" : `\`${JSON.stringify(value).replaceAll("|", "\\|")}\``);

const formatType = (option: ManifestOption): string => `${option.type ?? "string"}${option.multiple === true ? "[]" : ""}`;

const optionsTable = (options: ManifestOption[]): string[] => {
    const visible = options.filter((option) => option.hidden !== true);

    if (visible.length === 0) {
        return [];
    }

    return [
        "| Option | Alias | Type | Default | Description |",
        "| ------ | ----- | ---- | ------- | ----------- |",
        ...visible.map((option) => {
            const description = `${option.required === true ? "**Required.** " : ""}${escapeText(option.description)}`;

            return `| \`--${option.name}\` | ${option.alias === undefined ? "" : `\`-${option.alias}\``} | \`${formatType(option)}\` | ${formatDefault(option.defaultValue)} | ${description} |`;
        }),
        "",
    ];
};

const optionsOf = (command: ManifestCommand): ManifestOption[] => [...(command.options ?? []), ...(UNDECLARED_OPTIONS[commandPath(command)] ?? [])];

const argumentList = (command: ManifestCommand): ManifestArgument[] =>
    [...(command.argument === undefined ? [] : [command.argument]), ...(command.arguments ?? [])].filter((argument) => argument.hidden !== true);

const usageLine = (command: ManifestCommand): string => {
    const parts = ["vis", commandPath(command)];

    for (const argument of argumentList(command)) {
        const name = `${argument.name}${argument.multiple === true ? "..." : ""}`;

        parts.push(argument.required === true ? `<${name}>` : `[${name}]`);
    }

    // The native help prints `[options]` for any command whose manifest entry has an options list, even an empty one.
    if (command.options !== undefined || UNDECLARED_OPTIONS[commandPath(command)] !== undefined) {
        parts.push("[options]");
    }

    return parts.join(" ");
};

const compare = (left: string, right: string): number => (left < right ? -1 : left > right ? 1 : 0);

const commandSection = (command: ManifestCommand, detailPage: (word: string) => boolean): string[] => {
    const path = commandPath(command);
    // `vis <path>` keeps the anchor (`#vis-release`) apart from the group heading (`## Release`).
    const lines = [`### vis ${path}`, ""];

    if (command.description !== "") {
        lines.push(escapeText(command.description), "");
    }

    lines.push("```bash", usageLine(command), "```", "");

    if ((command.alias ?? []).length > 0) {
        lines.push(`**Aliases:** ${command.alias?.map((alias) => `\`${alias}\``).join(", ")}`, "");
    }

    for (const argument of argumentList(command)) {
        const choices = argument.choices === undefined ? "" : ` One of ${argument.choices.map((choice) => `\`${choice}\``).join(", ")}.`;

        lines.push(`**Argument** \`${argument.name}\`${argument.required === true ? " (required)" : ""}: ${escapeText(argument.description)}${choices}`, "");
    }

    lines.push(...optionsTable(optionsOf(command)));

    const word = path.split(" ")[0] as string;

    if (detailPage(word)) {
        lines.push(`See [\`vis ${word}\`](/docs/commands/${pageFor(word)}) for examples and details.`, "");
    }

    return lines;
};

/** Render the reference page from a parsed manifest. `detailPage` says whether `docs/commands/<word>.mdx` exists. */
const renderReference = (manifest: Manifest, detailPage: (word: string) => boolean): string => {
    const commands = manifest.commands.filter((command) => command.hidden !== true);
    const groups = new Map<string, ManifestCommand[]>();

    for (const command of commands) {
        const group = command.group ?? UNGROUPED;

        groups.set(group, [...(groups.get(group) ?? []), command]);
    }

    const leanNames = commands.filter((command) => command.lean === true).map((command) => command.name);
    const groupNames =[...groups.keys()].toSorted((left, right) => (left === UNGROUPED ? 1 : right === UNGROUPED ? -1 : compare(left, right)));

    const lines = [
        "---",
        'title: "Command reference"',
        'description: "Every vis command and subcommand with its aliases, arguments and options, generated from the command manifest."',
        "---",
        "",
        "{/* Generated by scripts/generate-command-reference.ts from native/cli/src/manifest.json. Do not edit by hand. */}",
        "",
        "# Command reference",
        "",
        "Every `vis` command and subcommand, grouped as in `vis --help`. Each entry lists its aliases, argument and options; follow the link under an entry for examples and details.",
        "",
        "## Global options",
        "",
        "These options are accepted by every command except those listed under [Lean commands](#lean-commands).",
        "",
        ...optionsTable(manifest.globalOptions),
        "### Lean commands",
        "",
        `${leanNames.map((name) => `\`vis ${name}\``).join(" and ")} start through a lean entry point and accept only these global options.`,
        "",
        ...optionsTable(manifest.leanGlobalOptions),
    ];

    for (const name of groupNames) {
        lines.push(`## ${name}`, "");

        const members = (groups.get(name) as ManifestCommand[]).toSorted((left, right) => compare(commandPath(left), commandPath(right)));

        for (const command of members) {
            lines.push(...commandSection(command, detailPage));
        }
    }

    return `${lines.join("\n").trimEnd()}\n`;
};

/** Render the page for the committed manifest, resolving detail pages on disk. */
export const buildReference = (): string =>
    renderReference(JSON.parse(readFileSync(MANIFEST_FILE, "utf8")) as Manifest, (word) => existsSync(resolve(COMMANDS_DOCS, `${pageFor(word)}.mdx`)));

if (process.argv[1] !== undefined && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
    writeFileSync(REFERENCE_FILE, buildReference());
    // eslint-disable-next-line no-console
    console.log(`Wrote ${REFERENCE_FILE}`);
}
