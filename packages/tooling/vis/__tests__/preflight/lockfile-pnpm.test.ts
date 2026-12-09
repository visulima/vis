import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, rmSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { checkLockfileFreshness } from "../../src/preflight/lockfile";

const hasPnpm = ((): boolean => {
    try {
        execFileSync("pnpm", ["--version"], { stdio: "ignore" });

        return true;
    } catch {
        return false;
    }
})();

const pnpm = (cwd: string, ...args: string[]): void => {
    execFileSync("pnpm", args, { cwd, env: { ...process.env, CI: "" }, stdio: "ignore" });
};

/** Moves `path` 5 s into the future, past the preflight's 1 s clock skew. */
const restamp = (path: string): void => {
    const later = new Date(Date.now() + 5000);

    utimesSync(path, later, later);
};

// Against the pnpm on PATH, with local `file:` dependencies so no registry is involved.
describe.skipIf(!hasPnpm)("lockfile preflight with a real pnpm install", () => {
    let root: string;

    const writeManifest = (dependency: string): void => {
        writeFileSync(join(root, "package.json"), JSON.stringify({ dependencies: { dep: `file:./${dependency}` }, name: "fixture", private: true }));
    };

    beforeEach(() => {
        root = mkdtempSync(join(tmpdir(), "vis-lockfile-pnpm-"));

        for (const dependency of ["a", "b"]) {
            mkdirSync(join(root, dependency));
            writeFileSync(join(root, dependency, "package.json"), JSON.stringify({ name: "dep", version: dependency === "a" ? "1.0.0" : "2.0.0" }));
        }

        writeManifest("a");
        pnpm(root, "install");
    });

    afterEach(() => {
        rmSync(root, { force: true, recursive: true });
    });

    it("passes once the suggested install ran over a lockfile that was only re-stamped", () => {
        expect.assertions(1);

        restamp(join(root, "pnpm-lock.yaml"));
        pnpm(root, "install", "--frozen-lockfile");

        expect(checkLockfileFreshness(root).failure).toBeUndefined();
    });

    it("still reports an install that a lockfile-only refresh left behind", () => {
        expect.assertions(1);

        writeManifest("b");
        pnpm(root, "install", "--lockfile-only");
        restamp(join(root, "pnpm-lock.yaml"));

        expect(checkLockfileFreshness(root).failure).toBe("stale-install");
    });
});
