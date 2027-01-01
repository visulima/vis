/**
 * Regression test for the `--`-passthrough bug.
 *
 * cerebro runs command-line-args with `stopAtFirstUnknown: true`, which
 * drops everything after `--` into `_unknown` instead of forwarding it
 * to the toolbox. `vis generate` and `vis create` both recover the
 * tail by reading `process.argv` directly.
 *
 * We exercise `parsePassthroughOverrides` + `process.argv` walking to
 * pin the contract: after `--`, `--key=value` becomes `{key: "value"}`,
 * `--flag` becomes `{flag: "true"}`, and `--no-flag` becomes
 * `{flag: "false"}`.
 */

import { describe, expect, it } from "vitest";

import { parsePassthroughOverrides } from "../../src/commands/generate/handler";

describe("`--` passthrough parsing", () => {
    it("converts --key=value tokens to overrides", () => {
        expect.assertions(1);

        expect(parsePassthroughOverrides(["--name=Button", "--style=primary"]).overrides).toStrictEqual({
            name: "Button",
            style: "primary",
        });
    });

    it("treats bare --flag as true and --no-flag as false", () => {
        expect.assertions(1);

        expect(parsePassthroughOverrides(["--verbose", "--no-install"]).overrides).toStrictEqual({
            install: "false",
            verbose: "true",
        });
    });

    it("keeps positional tokens separate", () => {
        expect.assertions(2);

        const { overrides, remaining } = parsePassthroughOverrides(["positional", "--flag", "another"]);

        expect(overrides).toStrictEqual({ flag: "true" });
        expect(remaining).toStrictEqual(["positional", "another"]);
    });

    it("keeps the token after a bare flag as a candidate value, for the template's declared type to settle", () => {
        expect.assertions(3);

        const result = parsePassthroughOverrides(["--name", "listMessages"]);

        // The parse alone cannot tell a string option from a boolean one; `resolveBareFlags` decides once the template is loaded.
        expect(result.overrides).toStrictEqual({ name: "true" });
        expect(result.bareFlags).toStrictEqual(["name"]);
        expect(result.spacedValues).toStrictEqual({ name: "listMessages" });
    });

    it("records no candidate value for `--no-flag` or a flag followed by another flag", () => {
        expect.assertions(1);

        expect(parsePassthroughOverrides(["--no-install", "--verbose", "--force"]).spacedValues).toStrictEqual({});
    });

    it("handles values containing `=`", () => {
        expect.assertions(1);

        expect(parsePassthroughOverrides(["--url=https://example.com/a=b"]).overrides).toStrictEqual({
            url: "https://example.com/a=b",
        });
    });

    it("emits an empty overrides object for empty input", () => {
        expect.assertions(1);

        expect(parsePassthroughOverrides([])).toStrictEqual({ bareFlags: [], overrides: {}, remaining: [], spacedValues: {} });
    });
});

describe("argv-level recovery walks (simulates the fix)", () => {
    const recoverPassthrough = (argv: string[]): string[] => {
        const index = argv.indexOf("--");

        return index === -1 ? [] : argv.slice(index + 1);
    };

    it("returns [] when there is no `--`", () => {
        expect.assertions(1);

        expect(recoverPassthrough(["generate", "package", "--dry-run"])).toStrictEqual([]);
    });

    it("returns everything after the first `--`", () => {
        expect.assertions(1);

        expect(recoverPassthrough(["generate", "package", "--dry-run", "--", "--name=x", "--style=primary"])).toStrictEqual(["--name=x", "--style=primary"]);
    });

    it("treats only the first `--` as the separator", () => {
        expect.assertions(1);

        expect(recoverPassthrough(["generate", "package", "--", "--cmd=bash -- -c", "true"])).toStrictEqual(["--cmd=bash -- -c", "true"]);
    });
});
