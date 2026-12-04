import type { Command } from "@visulima/cerebro";
import { createCerebro } from "@visulima/cerebro";
import { describe, expect, it } from "vitest";

import registerCommands from "../../src/register-commands";

// Every command the binary registers once (the lookup map also holds aliases).
const COMMANDS = ((): Command[] => {
    const cli = createCerebro("vis", { argv: [], packageName: "vis", packageVersion: "0.0.0-test" });

    registerCommands(cli);

    return [...new Set(cli.getCommands().values())] as Command[];
})();

const label = (command: Command): string => [...(command.commandPath ?? []), command.name].join(" ");

describe("registered commands", () => {
    it("should register commands", () => {
        expect.assertions(1);

        expect(COMMANDS.length).toBeGreaterThan(50);
    });

    // Help, completion and parsing run from the metadata on the command object; the handler module is only
    // imported when the command is dispatched. A `lazyNamed(() => import("./handler"), "wrongName")`
    // typo would register fine and fail only when a user runs the command, so resolve every one here.
    it.each(COMMANDS.map((command) => [label(command), command] as const))("`vis %s` resolves to a handler function", async (_name, command) => {
        expect.assertions(1);

        const loaded = await command.loader?.();
        const execute = command.execute ?? loaded?.default;

        expect(execute).toBeTypeOf("function");
    });

    it("should declare exactly one of execute and loader", () => {
        expect.assertions(1);

        const both = COMMANDS.filter((command) => command.execute !== undefined && command.loader !== undefined).map((command) => label(command));

        expect(both).toStrictEqual([]);
    });
});
