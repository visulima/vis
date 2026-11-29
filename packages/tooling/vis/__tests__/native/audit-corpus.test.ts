import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { CASES, generateCorpus, renderCorpus } from "../../scripts/audit-corpus";

/**
 * The native `vis audit` (`native/cli/src/audit/`) is checked against `native/cli/src/audit-corpus.json`: the documents
 * and exit status the TypeScript implementation gives for generated OSV answers (see `scripts/audit-corpus.ts`). This
 * file rebuilds the corpus and fails when the committed file differs. A change to `mapOsvVuln`, the severity rules or an
 * emitter fails here until the file is regenerated:
 * `VIS_UPDATE_AUDIT_CORPUS=1 pnpm exec vitest run __tests__/native/audit-corpus.test.ts`.
 *
 * The sort order of package names and advisory ids (`localeCompare`) is the locale's: the native side reproduces the root
 * collation and hands any other locale to Node, so the file is built, and compared, only where the locale is one that sorts like it.
 */

const packageRoot = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const corpusPath = join(packageRoot, "native", "cli", "src", "audit-corpus.json");
const rootCollation = /^(?:en|und)(?:-|$)/i.test(new Intl.Collator().resolvedOptions().locale);

describe.skipIf(!rootCollation)("native audit corpus", () => {
    it.runIf(process.env["VIS_UPDATE_AUDIT_CORPUS"] === "1")("regenerates the file when asked to", async () => {
        expect.assertions(1);

        writeFileSync(corpusPath, renderCorpus(await generateCorpus()));

        expect(readFileSync(corpusPath, "utf8")).toBe(renderCorpus(await generateCorpus()));
    });

    it("matches the TypeScript implementation byte for byte", async () => {
        expect.assertions(1);

        expect(readFileSync(corpusPath, "utf8")).toBe(renderCorpus(await generateCorpus()));
    });

    it("holds at least 1,000 cases with findings in every format, a scan a throw emptied, and a record the native side may decline", async () => {
        expect.assertions(9);

        const { cases } = await generateCorpus();
        const reported = cases.filter((entry) => entry.expected.count > 0 && !entry.threw);

        expect(cases.length).toBeGreaterThanOrEqual(1000);
        expect(cases).toHaveLength(CASES);

        for (const format of ["json", "sarif", "junit", "gitlab", "csaf"]) {
            expect(reported.filter((entry) => entry.format === format && !entry.expected.document.includes('"results": []') && entry.expected.count > 0).length).toBeGreaterThan(40);
        }

        expect(cases.filter((entry) => entry.threw).length).toBeGreaterThan(5);
        expect(cases.filter((entry) => entry.odd).length).toBeGreaterThan(20);
    });
});
