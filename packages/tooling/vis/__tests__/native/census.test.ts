import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

import { afterAll, describe, expect, it } from "vitest";

import { aggregate, normalizeReason, parseLog, renderJson, renderMarkdown } from "../../scripts/decline-census";

const SAMPLE = [
    "list\tP\ta shape the binary does not answer",
    "list\tP\ta shape the binary does not answer",
    "init\tJ\tstdin is a terminal: Node asks the questions",
    "fmt\tR\ta command Node owns for good",
    "list\tP\ta shape the binary does not answer",
    "dlx\tP\tthe binary `/tmp/vis-12345/bin` exited with status 4242",
    "dlx\tP\tthe binary `/private/var/x-99999/bin` exited with status 7777",
    "",
].join("\n");

describe("the decline census", () => {
    describe("aggregation", () => {
        it("counts identical hand-overs together, most hit first, with totals per kind", () => {
            const { handovers, invalid } = parseLog(SAMPLE);
            const census = aggregate(handovers);

            expect(invalid).toStrictEqual([]);
            expect(census.rows).toStrictEqual([
                { command: "list", count: 3, kind: "P", reason: "a shape the binary does not answer" },
                { command: "dlx", count: 2, kind: "P", reason: "the binary `<path>` exited with status <n>" },
                { command: "init", count: 1, kind: "J", reason: "stdin is a terminal: Node asks the questions" },
                { command: "fmt", count: 1, kind: "R", reason: "a command Node owns for good" },
            ]);
            expect(census.totals).toStrictEqual({ J: 1, P: 5, R: 1 });
        });

        it("renders a markdown table and the same rows as JSON", () => {
            const census = aggregate(parseLog(SAMPLE).handovers);
            const markdown = renderMarkdown(census);

            expect(markdown).toContain("| Command | Kind | Reason | Count |");
            expect(markdown).toContain("| `list` | P | a shape the binary does not answer | 3 |");
            expect(markdown).toContain("P 5, J 1, R 1");
            expect(JSON.parse(renderJson(census)).rows).toHaveLength(4);
        });

        it("takes the machine-specific text out of a reason", () => {
            expect(normalizeReason("could not read /Users/someone/project/vis.config.ts")).toBe("could not read <path>");
            expect(normalizeReason(String.raw`could not read C:\work\a\b.json`)).toBe("could not read <path>");
            expect(normalizeReason("pid 123456 on port 80")).toBe("pid <n> on port 80");
            expect(normalizeReason("commit 0123456789abcdef0123")).toBe("commit <hex>");
            expect(normalizeReason("a `package.json/x` and and/or")).toBe("a `package.json/x` and and/or");
        });
    });

    describe("validation", () => {
        it("fails on a kind that is not R, J or P", () => {
            const { handovers, invalid } = parseLog("list\tX\ta reason\nlist\t\ta reason\nlist\tp\ta reason\n");

            expect(handovers).toStrictEqual([]);
            expect(invalid.map((entry) => entry.line)).toStrictEqual([1, 2, 3]);
            expect(invalid[0]?.problem).toContain("is not a kind");
        });

        it("fails on an empty reason", () => {
            const { handovers, invalid } = parseLog("list\tP\t\nlist\tP\t   \n");

            expect(handovers).toStrictEqual([]);
            expect(invalid.map((entry) => entry.problem)).toStrictEqual(["the reason is empty", "the reason is empty"]);
        });

        it("fails on a line with a missing or extra field, and on an empty command", () => {
            const { handovers, invalid } = parseLog("list\tP\nlist\tP\ta\tb\n\tP\ta reason\n");

            expect(handovers).toStrictEqual([]);
            expect(invalid).toHaveLength(3);
        });

        it("lists the malformed lines in the markdown", () => {
            const { handovers, invalid } = parseLog("list\tX\ta reason\n");

            expect(renderMarkdown(aggregate(handovers), invalid)).toContain("line 1: \"X\" is not a kind");
        });
    });

    describe("command line", () => {
        const scratch = mkdtempSync(join(tmpdir(), "vis-census-"));
        const script = fileURLToPath(new URL("../../scripts/decline-census.ts", import.meta.url));

        afterAll(() => {
            rmSync(scratch, { force: true, recursive: true });
        });

        it("writes the markdown and the JSON, and exits 0 on a clean log", () => {
            const log = join(scratch, "clean.log");

            writeFileSync(log, SAMPLE);

            const result = spawnSync(process.execPath, [script, log, join(scratch, "clean-out")], { encoding: "utf8" });

            expect(result.status).toBe(0);
            expect(result.stdout).toContain("| `list` | P |");
            expect(JSON.parse(readFileSync(join(scratch, "clean-out", "decline-census.json"), "utf8")).totals).toStrictEqual({ J: 1, P: 5, R: 1 });
            expect(readFileSync(join(scratch, "clean-out", "decline-census.md"), "utf8")).toBe(result.stdout);
        });

        it("exits 1 on a malformed log, after writing the table", () => {
            const log = join(scratch, "bad.log");

            writeFileSync(log, "list\tP\tfine\nlist\tQ\tno kind\n");

            const result = spawnSync(process.execPath, [script, log, join(scratch, "bad-out")], { encoding: "utf8" });

            expect(result.status).toBe(1);
            expect(readFileSync(join(scratch, "bad-out", "decline-census.md"), "utf8")).toContain("Malformed log lines (1)");
        });

        it("treats a missing log as an empty census", () => {
            const result = spawnSync(process.execPath, [script, join(scratch, "absent.log"), join(scratch, "absent-out")], { encoding: "utf8" });

            expect(result.status).toBe(0);
            expect(result.stdout).toContain("_none_");
        });
    });
});
