import { describe, expect, it } from "vitest";

import { skipsHeapTuning } from "../../src/heap-tuning-skip";

describe(skipsHeapTuning, () => {
    it.each([[[]], [["--version"]], [["-v"]], [["completion", "zsh"]], [["dlx", "cowsay"]], [["exec", "tsc"]], [["fmt"]], [["x", "script.ts"]], [["run", "build", "--help"]], [["audit", "-h"]]])(
        "skips the re-exec for the light invocation %j",
        (args) => {
            expect.assertions(1);
            expect(skipsHeapTuning(args)).toBe(true);
        },
    );

    it.each([[["run", "build"]], [["cache", "clean"]], [["audit"]], [["sbom"]], [["graph"]], [["release"]], [["--cwd", "x", "run", "build"]]])(
        "keeps the re-exec for the heavy invocation %j",
        (args) => {
            expect.assertions(1);
            expect(skipsHeapTuning(args)).toBe(false);
        },
    );

    describe("read-only release commands", () => {
        it.each([
            [["release", "status"]],
            [["release", "status", "--json"]],
            [["release", "next-version", "--json"]],
            [["release", "check"]],
            [["release", "check", "--no-fail"]],
            [["release", "plan"]],
            [["release", "plan", "--channel", "next"]],
            [["release", "ci", "plan"]],
            [["release", "ci", "plan", "--json"]],
        ])("skips the re-exec for %j", (args) => {
            expect.assertions(1);
            expect(skipsHeapTuning(args)).toBe(true);
        });

        it.each([
            [["release", "check", "--strict"]],
            [["release", "check", "--strict=true"]],
            [["release", "plan", "--interactive"]],
            [["release", "plan", "-i"]],
            [["release", "plan", "-iw"]],
            [["release", "plan", "--interactive", "--write"]],
            [["release", "plan", "--write"]],
            [["release", "publish"]],
            [["release", "version"]],
            [["release", "add"]],
            [["release", "changelog"]],
            [["release", "ci", "check"]],
            [["release", "ci", "release"]],
            [["release", "ci"]],
            [["release", "--json", "status"]],
            [["version"]],
        ])("keeps the re-exec for %j", (args) => {
            expect.assertions(1);
            expect(skipsHeapTuning(args)).toBe(false);
        });
    });
});
