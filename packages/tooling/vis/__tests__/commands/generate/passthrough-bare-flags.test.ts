import { describe, expect, it } from "vitest";

import { parsePassthroughOverrides, resolveBareFlags } from "../../../src/commands/generate/handler";
import { VisUserError } from "../../../src/errors/vis-user-error";
import type { Variable } from "../../../src/generate/types";

describe(parsePassthroughOverrides, () => {
    it("records a bare --name as a bare flag with the value true", () => {
        expect.assertions(2);

        const { bareFlags, overrides } = parsePassthroughOverrides(["--name"]);

        expect(bareFlags).toStrictEqual(["name"]);
        expect(overrides).toStrictEqual({ name: "true" });
    });

    it("does not record --name=value as bare, so a string value survives", () => {
        expect.assertions(2);

        const { bareFlags, overrides } = parsePassthroughOverrides(["--name=listMessages"]);

        expect(bareFlags).toStrictEqual([]);
        expect(overrides).toStrictEqual({ name: "listMessages" });
    });
});

describe(resolveBareFlags, () => {
    const variables: Record<string, Variable> = {
        force: { type: "boolean" },
        name: { prompt: "Name", required: true, type: "string" },
    };
    const resolve = (tokens: string[]): { overrides: Record<string, string>; warnings: string[] } => {
        const parsed = parsePassthroughOverrides(tokens);
        const warnings: string[] = [];

        resolveBareFlags(parsed, variables, (message) => warnings.push(message));

        return { overrides: parsed.overrides, warnings };
    };

    it("reads `--name value` like `--name=value` for a string option", () => {
        expect.assertions(2);

        expect(resolve(["--name", "listMessages"])).toStrictEqual({ overrides: { name: "listMessages" }, warnings: [] });
        expect(resolve(["--name=listMessages"]).overrides).toStrictEqual({ name: "listMessages" });
    });

    it("keeps the token after a boolean flag out of the value and warns that it was ignored", () => {
        expect.assertions(2);

        const { overrides, warnings } = resolve(["--force", "extra"]);

        expect(overrides).toStrictEqual({ force: "true" });
        expect(warnings).toHaveLength(1);
    });

    it("takes the value of the option it follows, not of the next flag", () => {
        expect.assertions(1);

        expect(resolve(["--force", "--name", "x"]).overrides).toStrictEqual({ force: "true", name: "x" });
    });

    it("fails a string option with no value instead of passing the string `true`", () => {
        expect.assertions(3);

        expect(() => resolve(["--name"])).toThrow(VisUserError);
        expect(() => resolve(["--name", "--force"])).toThrow("--name needs a value");
        // A value that starts with `-` cannot be told from a flag, so only the `=` form carries it.
        expect(() => resolve(["--name", "-x"])).toThrow("--name=<value>");
    });

    it("lets the last spelling of an option win", () => {
        expect.assertions(4);

        expect(resolve(["--name", "a", "--name=b"]).overrides).toStrictEqual({ name: "b" });
        expect(resolve(["--name=b", "--name", "a"]).overrides).toStrictEqual({ name: "a" });
        expect(() => resolve(["--name", "a", "--name"])).toThrow("--name needs a value");
        expect(resolve(["--name", "a", "--no-name"]).overrides).toStrictEqual({ name: "false" });
    });

    it("warns for an undeclared flag followed by a token, as it did before", () => {
        expect.assertions(1);

        expect(resolve(["--other", "value"]).warnings).toHaveLength(1);
    });
});
