import type { Command } from "@visulima/cerebro";
import { createCerebro } from "@visulima/cerebro";
import HelpCommand from "@visulima/cerebro/command/help";
import { describe, expect, it, vi } from "vitest";

import registerCommands from "../../src/register-commands";
import addLazyHelp from "../../src/util/lazy-help";

const createLoggerMock = () => {
    return {
        debug: vi.fn(),
        error: vi.fn(),
        info: vi.fn(),
        log: vi.fn(),
        raw: vi.fn(),
        warn: vi.fn(),
    };
};

// Runs `argv` and returns what was printed, with `Cli.run` adding its own help command or ours.
const render = async (argv: string[], lazy: boolean): Promise<{ errors: unknown[]; output: string }> => {
    const logger = createLoggerMock();
    const cli = createCerebro("vis", { argv, logger: logger as unknown as Console, packageName: "vis", packageVersion: "0.0.0-test" });

    registerCommands(cli);

    if (lazy) {
        addLazyHelp(cli);
    }

    await cli.run({ shouldExitProcess: false });

    return { errors: logger.error.mock.calls, output: logger.raw.mock.calls.flat().join("\n") };
};

describe(addLazyHelp, () => {
    it("should register the same name, argument and options as the built-in help command", () => {
        expect.assertions(1);

        const cli = createCerebro("vis", { argv: [], packageName: "vis", packageVersion: "0.0.0-test" });

        addLazyHelp(cli);

        // Registered through `addCommand` on both sides: cerebro annotates the options it registers.
        const reference = createCerebro("vis", { argv: [], packageName: "vis", packageVersion: "0.0.0-test" });

        reference.addCommand(new HelpCommand(reference.getCommands()));

        const lazy = cli.getCommands().get("help") as Command;
        const builtIn = reference.getCommands().get("help") as Command;

        expect({ argument: lazy.argument, name: lazy.name, options: lazy.options }).toStrictEqual({
            argument: builtIn.argument,
            name: builtIn.name,
            options: builtIn.options,
        });
    });

    it("should leave the command position unchanged: help is registered after every other command", () => {
        expect.assertions(1);

        const cli = createCerebro("vis", { argv: [], packageName: "vis", packageVersion: "0.0.0-test" });

        registerCommands(cli);
        addLazyHelp(cli);

        expect([...cli.getCommands().keys()].at(-1)).toBe("help");
    });

    it.each([["help"], ["--help"], ["help", "check"], ["check", "--help"], ["help", "--group", "Workspace"], ["help", "cache"], ["cache", "list", "--help"], ["release"]])(
        "should render `vis %s` byte for byte like the built-in help command",
        async (...argv) => {
            expect.assertions(3);

            const builtIn = await render(argv, false);
            const lazy = await render(argv, true);

            expect(lazy.output.length).toBeGreaterThan(0);
            expect(lazy.output).toBe(builtIn.output);
            expect(lazy.errors).toStrictEqual(builtIn.errors);
        },
    );
});
