import { describe, expect, it } from "vitest";

import { parsePassthroughOverrides } from "../../../src/commands/generate/handler";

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
