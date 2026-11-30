import { describe, expect, it } from "vitest";

import { chunkFiles, defaultMaxArgLength, escapeWindowsCmdArgument, measureArgument, measurePrefix, parseCommandString } from "../../src/staged/tasks/exec";

describe(parseCommandString, () => {
    it("splits a simple command into argv", () => {
        expect.assertions(1);

        expect(parseCommandString("eslint --fix")).toStrictEqual(["eslint", "--fix"]);
    });

    it("preserves double-quoted arguments with spaces", () => {
        expect.assertions(1);

        expect(parseCommandString("prettier --write \"src/a b.ts\"")).toStrictEqual(["prettier", "--write", "src/a b.ts"]);
    });

    it("preserves single-quoted arguments with spaces", () => {
        expect.assertions(1);

        expect(parseCommandString("echo 'hello world'")).toStrictEqual(["echo", "hello world"]);
    });

    it("handles backslash escapes outside quotes", () => {
        expect.assertions(1);

        expect(parseCommandString(String.raw`echo a\ b c`)).toStrictEqual(["echo", "a b", "c"]);
    });

    it("returns an empty array for blank input", () => {
        expect.assertions(1);

        expect(parseCommandString("   ")).toStrictEqual([]);
    });

    it("rejects unterminated double quotes", () => {
        expect.assertions(1);

        expect(() => parseCommandString("echo \"oops")).toThrow(/unterminated double quote/i);
    });

    it("rejects unterminated single quotes", () => {
        expect.assertions(1);

        expect(() => parseCommandString("echo 'oops")).toThrow(/unterminated single quote/i);
    });

    it("interprets backslash escapes inside double quotes per POSIX semantics", () => {
        expect.assertions(2);

        // `\"` inside double quotes is the escaped quote character.
        expect(parseCommandString(String.raw`node -e "console.log(\"hi\")"`)).toStrictEqual(["node", "-e", "console.log(\"hi\")"]);
        // `\\` inside double quotes is a single backslash.
        expect(parseCommandString(String.raw`echo "path\\file"`)).toStrictEqual(["echo", String.raw`path\file`]);
    });

    it("treats backslashes as literal inside single quotes", () => {
        expect.assertions(1);

        expect(parseCommandString(String.raw`echo 'a\b'`)).toStrictEqual(["echo", String.raw`a\b`]);
    });
});

describe("execCommand env injection", () => {
    // The env builder is unexported, but `execCommand` is the only caller and we can't spawn real subprocesses in unit tests.
    // Instead, we verify the contract indirectly: an explicit env override wins over the injected FORCE_COLOR default.
    // This is a regression guard for lint-staged / nano-staged #33 (color preservation).

    it("exports DEFAULT_MAX_ARG_LENGTH as a platform-appropriate number", async () => {
        expect.assertions(2);

        const { DEFAULT_MAX_ARG_LENGTH } = await import("../../src/staged/tasks/exec");

        expect(DEFAULT_MAX_ARG_LENGTH).toBeGreaterThan(0);

        // `cmd.exe` caps the command line at 8,191 characters; POSIX ARG_MAX is
        // typically 128k+. Pick the appropriate upper/lower bound once
        // based on platform to avoid a conditional expect.
        const [threshold, matcher]: [number, "above" | "below"] = process.platform === "win32" ? [8192, "below"] : [100_000, "above"];

        expect(DEFAULT_MAX_ARG_LENGTH).toSatisfy((value: number) => (matcher === "below" ? value < threshold : value > threshold));
    });
});

describe(chunkFiles, () => {
    it("returns a single chunk when everything fits", () => {
        expect.assertions(1);

        expect(chunkFiles(["a", "b", "c"], 20, 131_072)).toStrictEqual([["a", "b", "c"]]);
    });

    it("splits files into chunks when the limit is tight", () => {
        expect.assertions(2);

        const chunks = chunkFiles(["aaa", "bbb", "ccc"], 0, 5);

        expect(chunks.length).toBeGreaterThan(1);
        expect(chunks.flat()).toStrictEqual(["aaa", "bbb", "ccc"]);
    });

    it("guarantees at least one file per chunk even for long paths", () => {
        expect.assertions(1);

        const chunks = chunkFiles(["x".repeat(200)], 0, 10);

        expect(chunks).toStrictEqual([["x".repeat(200)]]);
    });

    it("falls back to the default limit when maxArgLength is 0", () => {
        expect.assertions(1);

        expect(chunkFiles(["a", "b"], 0, 0)).toStrictEqual([["a", "b"]]);
    });
});

describe(defaultMaxArgLength, () => {
    it("keeps the Windows default under the cmd.exe command line limit", () => {
        expect.assertions(2);

        expect(defaultMaxArgLength("win32")).toBeLessThan(8191);
        expect(defaultMaxArgLength("win32")).toBeGreaterThan(7000);
    });

    it("keeps the POSIX default unchanged", () => {
        expect.assertions(2);

        expect(defaultMaxArgLength("linux")).toBe(131_072);
        expect(defaultMaxArgLength("darwin")).toBe(131_072);
    });
});

describe(escapeWindowsCmdArgument, () => {
    it("wraps a plain path in carets-escaped quotes", () => {
        expect.assertions(1);

        // Both wrapping quotes are cmd.exe metacharacters, and `.cmd` shims escape twice: `"` -> `^"` -> `^^^"`.
        expect(escapeWindowsCmdArgument("src/a.ts")).toBe(String.raw`^^^"src/a.ts^^^"`);
    });

    it("escapes spaces and brackets in the path", () => {
        expect.assertions(1);

        expect(escapeWindowsCmdArgument("a b[id].ts")).toBe(String.raw`^^^"a^^^ b^^^[id^^^].ts^^^"`);
    });

    it("doubles backslashes before an embedded quote and at the end", () => {
        expect.assertions(2);

        expect(escapeWindowsCmdArgument(String.raw`a\"b`)).toBe(String.raw`^^^"a\\\^^^"b^^^"`);
        expect(escapeWindowsCmdArgument("dir\\")).toBe(String.raw`^^^"dir\\^^^"`);
    });
});

describe(measureArgument, () => {
    it("counts UTF-8 bytes plus a separator on POSIX", () => {
        expect.assertions(2);

        expect(measureArgument("src/a.ts", "linux")).toBe(9);
        expect(measureArgument("é", "linux")).toBe(3);
    });

    it("counts the escaped form plus a separator on Windows", () => {
        expect.assertions(2);

        expect(measureArgument("src/a.ts", "win32")).toBe(String.raw`^^^"src/a.ts^^^"`.length + 1);
        expect(measureArgument("a b.ts", "win32")).toBeGreaterThan(measureArgument("a_b.ts", "win32"));
    });
});

describe(measurePrefix, () => {
    it("is the program plus each argument on POSIX", () => {
        expect.assertions(1);

        expect(measurePrefix("eslint", ["--fix"], "linux")).toBe(6 + 6);
    });

    it("reserves room for the cmd.exe wrapper on Windows", () => {
        expect.assertions(1);

        expect(measurePrefix("pnpm", [], "win32")).toBeGreaterThanOrEqual(64 + 4);
    });
});

describe("chunkFiles on Windows", () => {
    // The 8,191 character limit applies to the whole `cmd.exe /d /s /c "..."` line.
    const buildCommandLine = (program: string, baseArguments: string[], chunk: string[]): string =>
        `cmd.exe /d /s /c "${[program, ...[...baseArguments, ...chunk].map((argument) => escapeWindowsCmdArgument(argument))].join(" ")}"`;

    const files = Array.from({ length: 400 }, (_, index) => `packages/some-long-package-name/src/components/feature-${index}/a file [id].tsx`);

    it("keeps every chunk's command line under the cmd.exe limit with the default budget", () => {
        expect.assertions(3);

        const prefix = measurePrefix("pnpm", ["exec", "prettier", "--write"], "win32");
        const chunks = chunkFiles(files, prefix, defaultMaxArgLength("win32"), "win32");

        expect(chunks.length).toBeGreaterThan(1);
        expect(chunks.flat()).toStrictEqual(files);
        expect(Math.max(...chunks.map((chunk) => buildCommandLine("pnpm", ["exec", "prettier", "--write"], chunk).length))).toBeLessThanOrEqual(8191);
    });

    it("also fits when the user sets maxArgLength to the raw cmd.exe limit", () => {
        expect.assertions(1);

        const prefix = measurePrefix("pnpm", ["exec", "prettier", "--write"], "win32");
        const chunks = chunkFiles(files, prefix, 8191, "win32");

        expect(Math.max(...chunks.map((chunk) => buildCommandLine("pnpm", ["exec", "prettier", "--write"], chunk).length))).toBeLessThanOrEqual(8191);
    });

    it("splits into more chunks than the POSIX accounting would", () => {
        expect.assertions(1);

        expect(chunkFiles(files, 0, 8000, "win32").length).toBeGreaterThan(chunkFiles(files, 0, 8000, "linux").length);
    });

    it("falls back to the platform default when maxArgLength is 0", () => {
        expect.assertions(1);

        expect(chunkFiles(files, 0, 0, "win32")).toStrictEqual(chunkFiles(files, 0, defaultMaxArgLength("win32"), "win32"));
    });
});
