import { afterEach, describe, expect, it, vi } from "vitest";

import { runRenderFailureEntry } from "../src/render-failure-entry";
import { renderFailureOutput } from "../src/tui/failure-render";

const withStdin = (chunks: Buffer[] | Error): void => {
    Object.defineProperty(process, "stdin", {
        configurable: true,
        value: {
            async* [Symbol.asyncIterator]() {
                if (chunks instanceof Error) {
                    throw chunks;
                }

                yield* chunks;
            },
        },
    });
};

describe("the internal entry the native binary starts to show a failed task as the Node view does", () => {
    const originalStdin = Object.getOwnPropertyDescriptor(process, "stdin");
    const originalNoColor = process.env["NO_COLOR"];
    let written: string[];
    let stdout: ReturnType<typeof vi.spyOn>;

    const capture = (): void => {
        written = [];
        stdout = vi.spyOn(process.stdout, "write").mockImplementation(((text: string, callback?: () => void) => {
            written.push(text);
            callback?.();

            return true;
        }) as never);
    };

    afterEach(() => {
        stdout.mockRestore();

        if (originalStdin) {
            Object.defineProperty(process, "stdin", originalStdin);
        }

        if (originalNoColor === undefined) {
            delete process.env["NO_COLOR"];
        } else {
            process.env["NO_COLOR"] = originalNoColor;
        }
    });

    it("writes what `renderFailureOutput` makes of the text it is given, whole, however it arrives", async () => {
        expect.assertions(2);

        delete process.env["NO_COLOR"];
        capture();

        const text = "docs: rendering\nTypeError: x is not a function\n    at render (packages/docs/render.js:3:9)\n";
        const bytes = Buffer.from(text);

        withStdin([bytes.subarray(0, 7), bytes.subarray(7)]);

        await runRenderFailureEntry();

        expect(written).toStrictEqual([renderFailureOutput(text, { color: true, cwd: process.cwd() })]);
        expect(written[0]?.endsWith(text)).toBe(true);
    });

    it("leaves text that holds no JavaScript error as it is, multi-byte characters across chunks included", async () => {
        expect.assertions(1);

        capture();

        const text = "docs: ✖ broken — 日本語\n";
        const bytes = Buffer.from(text);

        withStdin([bytes.subarray(0, 8), bytes.subarray(8)]);

        await runRenderFailureEntry();

        expect(written).toStrictEqual([text]);
    });

    it("writes no colour when the environment asks for none", async () => {
        expect.assertions(1);

        process.env["NO_COLOR"] = "1";
        capture();
        withStdin([Buffer.from("Error: boom\n    at f (/nowhere/x.js:1:1)\n")]);

        await runRenderFailureEntry();

        // eslint-disable-next-line no-control-regex -- looking for the escape character
        expect(written.join("")).not.toMatch(/\u001B\[/u);
    });

    it("writes back what it had read when it cannot go on", async () => {
        expect.assertions(1);

        capture();
        withStdin(new Error("the pipe broke"));

        await runRenderFailureEntry();

        expect(written).toStrictEqual([""]);
    });
});
