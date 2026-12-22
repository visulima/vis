import { describe, expect, it } from "vitest";

import { VisUserError } from "../../src/errors/vis-user-error";
import { assertNoUnknownFlags, findUnknownFlags } from "../../src/task/unknown-flags";

const knownFlags = ["fail-fast", "output-style", "skip-cache", "no-preflight", "parallel"];

describe(findUnknownFlags, () => {
    it("returns the flags cerebro could not assign, before any -- separator", () => {
        expect.assertions(1);

        expect(findUnknownFlags(["--fail-fats", "--skip-chache=1"])).toStrictEqual(["--fail-fats", "--skip-chache=1"]);
    });

    it("ignores tokens after -- because those are the task's arguments", () => {
        expect.assertions(1);

        expect(findUnknownFlags(["--", "--reporter=verbose"])).toStrictEqual([]);
    });

    it("ignores the flags the entry point reads before the command's option table", () => {
        expect.assertions(1);

        expect(findUnknownFlags(["--debug", "--no-color", "--cwd=.", "-V"])).toStrictEqual([]);
    });

    it("treats a lone dash as a positional, not a flag", () => {
        expect.assertions(1);

        expect(findUnknownFlags(["-"])).toStrictEqual([]);
    });
});

describe(assertNoUnknownFlags, () => {
    it("does nothing when every flag is declared", () => {
        expect.assertions(1);

        expect(() => assertNoUnknownFlags([], knownFlags)).not.toThrow();
    });

    it("rejects a misspelt flag with a did-you-mean naming the declared option", () => {
        expect.assertions(2);

        try {
            assertNoUnknownFlags(["--fail-fats"], knownFlags);
        } catch (error) {
            expect(error).toBeInstanceOf(VisUserError);
            expect((error as Error).message).toBe('Found unknown option "--fail-fats", did you mean --fail-fast?');
        }
    });

    it("reports a flag with no close match without a suggestion, and drops its value from the message", () => {
        expect.assertions(1);

        expect(() => assertNoUnknownFlags(["--definitely-not-a-flag=1"], knownFlags)).toThrow('Found unknown option "--definitely-not-a-flag"');
    });

    it("appends the pass-through hint once", () => {
        expect.assertions(1);

        expect(() => assertNoUnknownFlags(["--a-b", "--c-d"], knownFlags, "Use -- for task options.")).toThrow(
            'Found unknown option "--a-b"\nFound unknown option "--c-d"\nUse -- for task options.',
        );
    });
});
