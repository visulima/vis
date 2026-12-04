import type { Cli } from "@visulima/cerebro";

/**
 * Registers the `help` command with a lazy handler.
 *
 * `Cli.run` imports the built-in help command (and the table renderer behind it, about half a
 * megabyte of JavaScript) on every run unless a command named `help` is already registered, which
 * makes `--version` pay for a renderer it never uses. This registers a command with the same name,
 * argument and options whose handler loads the real one on first use, so `help`, `--help` and the
 * group listings render exactly as before and every other run skips the import.
 * @param cli The cerebro instance the command is registered on; it is also the command map the
 * help renderer lists.
 */
const addLazyHelp = (cli: Cli<Console>): void => {
    cli.addCommand({
        argument: {
            description: "Command to show help for (subcommand path supported, e.g. `cli help docker build`)",
            name: "command",
            type: String,
        },
        loader: async () => {
            const { default: HelpCommand } = await import("@visulima/cerebro/command/help");
            const help = new HelpCommand(cli.getCommands());

            return {
                default: (toolbox) => {
                    help.execute(toolbox);
                },
            };
        },
        name: "help",
        options: [{ description: "Display only the specified group", name: "group", type: String }],
    });
};

export default addLazyHelp;
