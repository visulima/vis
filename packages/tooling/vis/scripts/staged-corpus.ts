/**
 * The corpus the native `vis migrate lint-staged` and `vis migrate nano-staged` (`native/cli/src/migrate/staged.rs`) are proved
 * against: pre-commit hooks and `vis.config` files, and what the TypeScript handlers make of them, in
 * `native/cli/src/staged-corpus.json`.
 *
 * Each hook case is the text of a `pre-commit` hook and the text `rewritePreCommitHook` leaves (`null` when it leaves the
 * hook alone). Each config case is the text of a `vis.config.ts`, a `staged` block, whether `hasStagedConfigInVisConfig` sees
 * a `staged` key, and the text `insertStagedIntoVisConfig` leaves (`null` when it finds no place for the block and writes
 * nothing). Node's answer comes from the functions the handlers run, over real files in a temporary directory.
 *
 * The cases are seeded (`SEED`), so the file is the same on every run. A case flagged `odd` holds a shape the native side hands
 * to Node (a hook that names the tool next to a byte outside ASCII, a block that holds a `$`); every other case must be
 * answered natively, byte for byte.
 *
 * Do not hand-edit the output: `VIS_UPDATE_STAGED_CORPUS=1 pnpm exec vitest run __tests__/native/staged-corpus.test.ts`
 * rewrites it, and that test fails when the file drifts from the TypeScript implementation.
 */

import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import * as lintStaged from "../src/commands/migrate/lint-staged";
import * as nanoStaged from "../src/commands/migrate/nano-staged";

/** Fixed seed of the generated cases. Changing it rewrites every case. */
export const SEED = 20_261_129;

/** How many hook cases and config cases the file holds. */
export const HOOK_CASES = 1400;
export const CONFIG_CASES = 500;

export interface HookCase {
    input: string;
    odd: boolean;
    output: string | null;
    tool: string;
}

export interface ConfigCase {
    /** The `staged` block's source, a JSON object as text so that its key order is the file's. */
    config: string;
    hasStaged: boolean;
    input: string;
    odd: boolean;
    output: string | null;
}

export interface StagedCorpus {
    configs: ConfigCase[];
    hooks: HookCase[];
}

const TOOLS = [
    { module: lintStaged, name: "lint-staged" },
    { module: nanoStaged, name: "nano-staged" },
] as const;

/** `mulberry32`: a small seeded generator, so the corpus is the same on every run. */
const generator = (seed: number): (() => number) => {
    let state = seed;

    return () => {
        state = (state + 0x6d_2b_79_f5) | 0;

        let value = Math.imul(state ^ (state >>> 15), 1 | state);

        value = (value + Math.imul(value ^ (value >>> 7), 61 | value)) ^ value;

        return ((value ^ (value >>> 14)) >>> 0) / 4_294_967_296;
    };
};

const pick = <T>(random: () => number, items: readonly T[]): T => items[Math.floor(random() * items.length)] as T;

const ENVIRONMENTS = [
    "",
    "",
    "",
    "CI=1 ",
    "FORCE_COLOR=1 NODE_OPTIONS=--max-old-space-size=4096 ",
    "CI ",
    "A=b=c ",
    '_X1="q r" ',
    "lower=1 ",
    "FOO= ",
    "FOO=bar  BAZ=1\t",
    "A=pnpm ",
    "9X=1 ",
    "X-Y=1 ",
];
const RUNNERS = [
    "",
    "",
    "pnpm ",
    "pnpm exec ",
    "npx ",
    "yarn ",
    "yarn run ",
    "npm exec ",
    "npm run ",
    "bunx ",
    "bun run ",
    "bun x ",
    "pnpm  ",
    "pnpm\t",
    "npm   run ",
    "yarn exec ",
    "npx -y ",
    "pnpm dlx ",
    "bun ",
    "node ",
    "pnpm  exec ",
    "PNPM ",
];
const SUFFIXES = ["", "", " --quiet", " -c config.json", " && echo done", " ; foo", "  --x  ", "\t", " # note", " || true", "\r"];
const INDENTS = ["", "", "", "  ", "\t", "    ", " \t "];
const HEADS = ["", "#!/bin/sh\n", '#!/usr/bin/env sh\n. "$(dirname -- "$0")/_/husky.sh"\n\n', "# a comment about lint-staged\n", "set -e\nexport A=1\n"];
const TAILS = ["", "\n", "\nnpm test\n", "\n\n", "\nvis staged\n", "\npnpm exec lint-staged\n"];

const words = (tool: string): string[] => [tool, tool, tool, tool, `${tool}-extra`, `${tool}2`, `${tool}_x`, `x${tool}`, tool.replace("-", "_"), tool.toUpperCase()];

const ODD_BITS = ["é", " ", "﻿", " ", "　", "café "];

const hookText = (random: () => number, tool: string): string => {
    const line = `${pick(random, INDENTS)}${pick(random, ENVIRONMENTS)}${pick(random, RUNNERS)}${pick(random, words(tool))}${pick(random, SUFFIXES)}`;
    let text = `${pick(random, HEADS)}${line}${pick(random, TAILS)}`;

    if (random() < 0.12) {
        text = text.replaceAll("\n", "\r\n");
    }

    if (random() < 0.06) {
        text = `${text}${pick(random, INDENTS)}${pick(random, RUNNERS)}${tool} --second\n`;
    }

    if (random() < 0.05) {
        text = text.replace(" ", ` ${pick(random, ODD_BITS)}`);
    }

    if (random() < 0.03) {
        text = `${pick(random, ODD_BITS)}${text}`;
    }

    return text;
};

const VIS_CONFIGS = [
    "export default {};\n",
    "export default {\n    cache: true,\n};\n",
    'import { defineConfig } from "@visulima/vis/config";\n\nexport default defineConfig({\n    cache: true,\n});\n',
    'import { defineConfig } from "@visulima/vis/config";\nexport default defineConfig({});\n',
    "export  default\n{ cache: false }\n",
    "export default { a: 1 };\n",
    "export default defineConfig({ a: 1 });\n",
    "// defineConfig({ in a comment\nexport default { a: 1 };\n",
    'const c = defineConfig({ a: 1 });\nexport default defineConfig({ b: 2 });\n',
    "module.exports = { a: 1 };\n",
    "export const a = 1;\n",
    "export default defineConfig(\n{ a: 1 });\n",
    "export default { staged: {} };\n",
    "export default {\n    staged : { '*.ts': 'eslint' },\n};\n",
    "export default {\n    unstaged: 1,\n};\n",
    "// the staged: block comes later\nexport default {};\n",
    'export default { "staged": 1 };\n',
    "export default { stagedFiles: 1 };\n",
    "export default { staged : 1 };\n",
    "export default { _staged: 1 };\n",
    "export default { éstaged: 1 };\n",
    "export default { $staged: 1 };\n",
    "export default {\r\n    cache: true,\r\n};\r\n",
    "export default {}",
    "",
    "export default {}; export default {};\n",
    "export default { x: `export default {` };\n",
    "export default defineConfig({ x: 'defineConfig({' });\n",
    "// café\nexport default {};\n",
];

const BLOCKS: string[] = [
    '{"*.ts":"eslint --fix"}',
    '{"*.ts":["eslint --fix","prettier --write"],"*.md":"prettier --write"}',
    '{"*":[]}',
    '{"*.{ts,tsx}":["a","b","c"],"*.json":"x"}',
    '{"*.ts":["echo $PATH"]}',
    '{"*.ts":"echo $$"}',
    '{"*.ts":"echo $&"}',
    '{"a$b":"x"}',
    '{"*.ts":["a \\"quoted\\" b","tab\\there","back\\\\slash","café","\\u2028"]}',
    '{"*.js":{"x":[1,true,null,"s"]}}',
    '{"*.ts":1,"*.md":null,"*.json":false}',
    '{"*.ts":[1,["nested",2],{"k":"v"}]}',
    '{"b":"1","a":"2","c":"3"}',
    '{"":"empty key"}',
];

const quietLogger = { info: () => undefined, warn: () => undefined };

/** Node's answer for one hook: the text after `rewritePreCommitHook`, or `null`. */
const nodeHook = (directory: string, rewrite: (root: string, hooks: string) => boolean, input: string): string | null => {
    const hooks = join(directory, ".husky");

    mkdirSync(hooks, { recursive: true });
    writeFileSync(join(hooks, "pre-commit"), input);

    return rewrite(directory, ".husky") ? readFileSync(join(hooks, "pre-commit"), "utf8") : null;
};

const ASCII = /^[\u0000-\u007F]*$/;

export const generateCorpus = (): StagedCorpus => {
    const random = generator(SEED);
    const directory = mkdtempSync(join(tmpdir(), "vis-staged-corpus-"));
    const hooks: HookCase[] = [];
    const configs: ConfigCase[] = [];

    try {
        for (let index = 0; index < HOOK_CASES; index += 1) {
            const { module, name } = TOOLS[index % TOOLS.length] as (typeof TOOLS)[number];
            const input = hookText(random, name);
            const output = nodeHook(directory, module.rewritePreCommitHook, input);

            // The native side hands over a hook that names the tool and holds a byte outside ASCII.
            hooks.push({ input, odd: !ASCII.test(input) && input.includes(name) && !input.includes("vis staged"), output, tool: name });
        }

        for (let index = 0; index < CONFIG_CASES; index += 1) {
            const { module } = TOOLS[index % TOOLS.length] as (typeof TOOLS)[number];
            const input = index < VIS_CONFIGS.length * BLOCKS.length ? (VIS_CONFIGS[index % VIS_CONFIGS.length] as string) : pick(random, VIS_CONFIGS);
            const block = index < VIS_CONFIGS.length * BLOCKS.length ? (BLOCKS[Math.floor(index / VIS_CONFIGS.length) % BLOCKS.length] as string) : pick(random, BLOCKS);
            const path = join(directory, "vis.config.ts");

            writeFileSync(path, input);

            const hasStaged = module.hasStagedConfigInVisConfig(directory);
            const written = module.insertStagedIntoVisConfig(directory, JSON.parse(block) as Record<string, string | string[]>, quietLogger);
            const output = written ? readFileSync(path, "utf8") : null;

            // A block with a `$` is read by `replace` as a pattern where the native side would have to splice it in.
            configs.push({ config: block, hasStaged, input, odd: block.includes("$") && output !== null, output });
        }
    } finally {
        rmSync(directory, { force: true, recursive: true });
    }

    return { configs, hooks };
};

export const renderCorpus = (corpus: StagedCorpus): string => {
    const section = (key: string, items: unknown[]): string => `  ${JSON.stringify(key)}: [\n${items.map((entry) => `    ${JSON.stringify(entry)}`).join(",\n")}\n  ]`;

    return `{\n  "version": 1,\n${section("hooks", corpus.hooks)},\n${section("configs", corpus.configs)}\n}\n`;
};
