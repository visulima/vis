import { describe, expect, it } from "vitest";

import { hasZeroExecutedTests } from "../../src/task/zero-tests";

describe("task/hasZeroExecutedTests", () => {
    it("flags vitest when a -t filter matched nothing (the case from the issue)", () => {
        expect.assertions(1);

        const output = " Test Files  12 skipped (12)\n      Tests  233 skipped (233)\n   Start at  10:00:00\n   Duration  1.20s\n";

        expect(hasZeroExecutedTests(output)).toBe(true);
    });

    it("flags vitest's `Tests  no tests` line", () => {
        expect.assertions(1);

        expect(hasZeroExecutedTests(" Tests  no tests\n")).toBe(true);
    });

    it("flags vitest and jest no-file messages", () => {
        expect.assertions(2);

        expect(hasZeroExecutedTests("No test files found, exiting with code 1\n")).toBe(true);
        expect(hasZeroExecutedTests("No tests found, exiting with code 1\n")).toBe(true);
    });

    it("flags a jest summary with only skipped tests", () => {
        expect.assertions(1);

        expect(hasZeroExecutedTests("Tests:       233 skipped, 233 total\n")).toBe(true);
    });

    it("does not flag a run that executed tests", () => {
        expect.assertions(3);

        expect(hasZeroExecutedTests(" Tests  1 passed | 232 skipped (233)\n")).toBe(false);
        expect(hasZeroExecutedTests("Tests:       1 failed, 2 passed, 3 total\n")).toBe(false);
        expect(hasZeroExecutedTests("  Tests  5 passed (5)\n")).toBe(false);
    });

    it("reads counts through ANSI colour codes", () => {
        expect.assertions(2);

        expect(hasZeroExecutedTests("\u001B[32m Tests\u001B[39m  \u001B[2m233 skipped\u001B[22m (233)\n")).toBe(true);
        expect(hasZeroExecutedTests("\u001B[32m Tests\u001B[39m  \u001B[32m4 passed\u001B[39m (4)\n")).toBe(false);
    });

    it("recognises mocha, node:test and pytest summaries", () => {
        expect.assertions(5);

        expect(hasZeroExecutedTests("\n  0 passing (3ms)\n")).toBe(true);
        expect(hasZeroExecutedTests("\n  3 passing (3ms)\n  1 failing\n")).toBe(false);
        expect(hasZeroExecutedTests("# tests 4\n# pass 0\n# fail 0\n")).toBe(true);
        expect(hasZeroExecutedTests("============ no tests ran in 0.02s ============\n")).toBe(true);
        expect(hasZeroExecutedTests("============ 7 passed in 0.31s ============\n")).toBe(false);
    });

    it("never flags output it does not recognise, so non-test tasks are safe", () => {
        expect.assertions(4);

        expect(hasZeroExecutedTests(undefined)).toBe(false);
        expect(hasZeroExecutedTests("")).toBe(false);
        expect(hasZeroExecutedTests("Compiled 0 files in 40ms\n")).toBe(false);
        expect(hasZeroExecutedTests("Tests run: see the docs\n")).toBe(false);
    });
});
