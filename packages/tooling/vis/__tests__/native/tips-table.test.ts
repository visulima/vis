import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { renderNativeTipTable, TIP_TABLE } from "../../src/util/tips-table";

/**
 * The native `vis run` prints the tips Node prints after a command, from `native/cli/src/tips.json`, which is the text
 * of the table in `src/util/tips-table.ts` (the table `src/util/tips.ts` evaluates too). A tip added, reworded,
 * re-weighted or given another rule fails here until the file is regenerated:
 * `VIS_UPDATE_TIP_TABLE=1 pnpm exec vitest run __tests__/native/tips-table.test.ts`.
 */

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const tablePath = join(packageRoot, "native", "cli", "src", "tips.json");

describe("native tip table", () => {
    it.runIf(process.env["VIS_UPDATE_TIP_TABLE"] === "1")("regenerates the file when asked to", () => {
        expect.assertions(1);

        writeFileSync(tablePath, renderNativeTipTable());

        expect(readFileSync(tablePath, "utf8")).toBe(renderNativeTipTable());
    });

    it("matches the TypeScript table byte for byte", () => {
        expect.assertions(1);

        expect(readFileSync(tablePath, "utf8")).toBe(renderNativeTipTable());
    });

    it("lists the tips in the order the Node CLI tries them", () => {
        expect.assertions(1);

        const fromFile = JSON.parse(readFileSync(tablePath, "utf8")) as { id: string }[];

        expect(fromFile.map((tip) => tip.id)).toStrictEqual(TIP_TABLE.map((tip) => tip.id));
    });
});
