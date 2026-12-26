import { describe, expect, it } from "vitest";

import { skipsHeapTuning } from "../../src/heap-tuning-skip";

describe(skipsHeapTuning, () => {
    it.each([[[]], [["--version"]], [["-v"]], [["completion", "zsh"]], [["dlx", "cowsay"]], [["exec", "tsc"]], [["fmt"]], [["x", "script.ts"]], [["__post-command", "0", "run", "build"]], [["run", "build", "--help"]], [["audit", "-h"]]])(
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

    describe("run, by the heap limit the process already has", () => {
        const MIB = 1024 * 1024;

        it.each([[["run", "build"]], [["run"]], [["run", "build", "--no-cache"]], [["run", "build", "-F", "./packages/*"]]])("skips the re-exec for %j with a 512 MiB limit", (args) => {
            expect.assertions(2);
            expect(skipsHeapTuning(args, 512 * MIB)).toBe(true);
            expect(skipsHeapTuning(args, 4096 * MIB)).toBe(true);
        });

        it.each([[["run", "build"]], [["run"]]])("keeps the re-exec for %j under 512 MiB, and when the limit is not given", (args) => {
            expect.assertions(3);
            expect(skipsHeapTuning(args, 512 * MIB - 1)).toBe(false);
            expect(skipsHeapTuning(args, 256 * MIB)).toBe(false);
            expect(skipsHeapTuning(args)).toBe(false);
        });

        it.each([[["cache", "clean"]], [["audit"]], [["sbom"]], [["graph"]], [["release"]], [["release", "publish"]], [["--cwd", "x", "run", "build"]]])(
            "keeps the re-exec for %j whatever the limit",
            (args) => {
                expect.assertions(1);
                expect(skipsHeapTuning(args, 16_384 * MIB)).toBe(false);
            },
        );
    });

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
