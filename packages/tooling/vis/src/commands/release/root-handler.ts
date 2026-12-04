import type { CommandExecute, Toolbox } from "@visulima/cerebro";

/**
 * `vis release` with no subcommand — prints the subcommand listing.
 *
 * Rendering goes through cerebro's own help command so the output is
 * identical to `vis release --help`. It is invoked as a *method call*
 * (`helpCommand.execute(...)`, the same form `executeCommand` uses) because
 * `HelpCommand` is class-based and reads `this.commands`; and directly
 * rather than via `runtime.runCommand("help", …)` so the plugin lifecycle
 * — upgrade check, tips, sponsor notice — doesn't fire a second time.
 */
const execute = async (toolbox: Toolbox): Promise<void> => {
    const helpCommand = toolbox.runtime.getCommands().get("help");

    // `commandName: "help"` + the positional `["release"]` is exactly what
    // `vis help release` produces, which resolves to this command and renders
    // its Subcommands section.
    const helpToolbox = { ...toolbox, argument: ["release"], commandName: "help" };

    if (typeof helpCommand?.execute === "function") {
        await helpCommand.execute(helpToolbox);

        return;
    }

    // The CLI registers `help` with a loader (the renderer is imported on first use), so a command that
    // carries only a loader is resolved here; the built-in class-based command has an `execute` method.
    const lazyHelp = await helpCommand?.loader?.();

    if (lazyHelp === undefined) {
        toolbox.logger.info("Run \"vis release <subcommand> --help\" — for example \"vis release status --help\".");

        return;
    }

    await Promise.resolve(lazyHelp.default(helpToolbox));
};

export default execute as CommandExecute<Toolbox>;
