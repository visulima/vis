import { existsSync, readdirSync, readFileSync } from "node:fs";
import { resolve } from "node:path";

import { describe, expect, it } from "vitest";

import type { Manifest } from "../../scripts/generate-command-reference";
import { buildReference, commandPath, PAGE_FOR_COMMAND, pageFor, publicFirstWords, REFERENCE_FILE } from "../../scripts/generate-command-reference";

const PACKAGE_ROOT = resolve(__dirname, "../..");
const COMMANDS_DOCS = resolve(PACKAGE_ROOT, "docs/commands");

const manifest = JSON.parse(readFileSync(resolve(PACKAGE_ROOT, "native/cli/src/manifest.json"), "utf8")) as Manifest;

/** Commands that have no page in `docs/commands`, each with the reason. */
const COMMANDS_WITHOUT_PAGE: Record<string, string> = {
    completion: "generates shell scripts from two options; covered by the reference only",
    help: "built-in; covered by the reference only",
    shim: "three option-less subcommands; covered by the reference only",
    version: "built-in; covered by the reference only",
};

/** Pages whose name is neither a command, one of its aliases, nor a subcommand path, each with the reason. */
const PAGES_WITHOUT_COMMAND: Record<string, string> = {};

const pages = readdirSync(COMMANDS_DOCS)
    .filter((file) => file.endsWith(".mdx"))
    .map((file) => file.slice(0, -".mdx".length))
    .filter((page) => page !== "reference");

describe("command docs", () => {
    it("has a committed reference page that matches the manifest", () => {
        expect.assertions(1);

        expect(readFileSync(REFERENCE_FILE, "utf8")).toBe(buildReference());
    });

    it("gives every heading on the reference page its own anchor", () => {
        expect.assertions(1);

        const slugs = readFileSync(REFERENCE_FILE, "utf8")
            .split("\n")
            .filter((line) => /^#{2,3} /.test(line))
            .map((line) =>
                line
                    .replace(/^#+ /, "")
                    .toLowerCase()
                    .replaceAll(/[^\w\s-]/g, "")
                    .replaceAll(/\s/g, "-"),
            );

        expect(slugs.filter((slug, index) => slugs.indexOf(slug) !== index)).toStrictEqual([]);
    });

    it("has a page for every command, or an explicit reason why not", () => {
        expect.assertions(3);

        const undocumented = publicFirstWords(manifest).filter((word) => !existsSync(resolve(COMMANDS_DOCS, `${pageFor(word)}.mdx`)));

        expect(undocumented.filter((word) => COMMANDS_WITHOUT_PAGE[word] === undefined)).toStrictEqual([]);

        // An allowlist entry that gained a page, or lost its command, has to go.
        expect(Object.keys(COMMANDS_WITHOUT_PAGE).filter((word) => !undocumented.includes(word))).toStrictEqual([]);

        // A renamed page has to name a real command.
        expect(Object.keys(PAGE_FOR_COMMAND).filter((word) => !publicFirstWords(manifest).includes(word))).toStrictEqual([]);
    });

    it("has no page that names no command, alias or subcommand", () => {
        expect.assertions(2);

        // First words (a group like `hook` has subcommands only), joined subcommand paths (`ci-ignore`) and top-level aliases.
        const known = new Set<string>(publicFirstWords(manifest));

        for (const command of manifest.commands.filter((entry) => entry.hidden !== true)) {
            known.add(commandPath(command).replaceAll(" ", "-"));

            if ((command.commandPath ?? []).length === 0) {
                for (const alias of command.alias ?? []) {
                    known.add(alias);
                }
            }
        }

        for (const page of Object.values(PAGE_FOR_COMMAND)) {
            known.add(page);
        }

        const orphans = pages.filter((page) => !known.has(page));

        expect(orphans.filter((page) => PAGES_WITHOUT_COMMAND[page] === undefined)).toStrictEqual([]);
        expect(Object.keys(PAGES_WITHOUT_COMMAND).filter((page) => !orphans.includes(page))).toStrictEqual([]);
    });
});
