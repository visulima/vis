import { renderFailureOutput } from "./tui/failure-render";

/** The most input taken: a task's output buffer holds far less (the runner keeps a bounded ring). */
const MAX_INPUT_BYTES = 8 * 1024 * 1024;

const readStdin = async (): Promise<string> => {
    const chunks: Buffer[] = [];
    let size = 0;

    for await (const chunk of process.stdin as AsyncIterable<Buffer>) {
        size += chunk.length;

        if (size > MAX_INPUT_BYTES) {
            throw new RangeError("input too large");
        }

        chunks.push(chunk);
    }

    return Buffer.concat(chunks).toString("utf8");
};

/** Resolves once everything is handed to the pipe: the process ends right after, and a pipe keeps only what it took by then. */
const write = (text: string): Promise<void> =>
    new Promise((resolve) => {
        process.stdout.write(text, () => {
            resolve();
        });
    });

/**
 * What the native binary starts to show a failed task as the Node view shows it: reads the task's output from standard
 * input and writes `renderFailureOutput` of it (the source-mapped block, a rule and the output) to standard output.
 *
 * Started as `vis __render-failure`. It is no command of the CLI (it is not registered, so help, completions and the
 * manifest do not list it). A call by hand renders the text it is given and reads the source files its frames name,
 * which is what the view does; it writes nothing and starts nothing. The text is written back unchanged when anything
 * goes wrong, and the process always ends with status 0.
 */
const runRenderFailureEntry = async (): Promise<void> => {
    let text = "";

    try {
        text = await readStdin();

        // The binary draws in colour only (a run with NO_COLOR is Node's), and the block is coloured as the view colours it.
        await write(renderFailureOutput(text, { color: !process.env["NO_COLOR"], cwd: process.cwd() }));
    } catch {
        await write(text);
    }
};

export { runRenderFailureEntry };
