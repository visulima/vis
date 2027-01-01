/**
 * `release.unreleasedDependencies` against real git repositories.
 *
 * A released package can depend on an internal package that is not in the release but changed after its own
 * last tag; the published pair is then broken. The baseline is the dependency's own tag, not the range a
 * `generate` walks, so the tests tag packages at different commits.
 */

import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, writeFileSync } from "node:fs";
import { rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";

import { afterEach, describe, expect, it } from "vitest";

import { applyUnreleasedDependencies, buildContext } from "../../../src/release/core/orchestrator";
import { findDependenciesWithUnreleasedChanges } from "../../../src/release/core/orchestrator/unreleased-changes";
import { createShellRunner } from "../../../src/release/core/shell-runner";

const git = (cwd: string, ...args: string[]): string => execFileSync("git", args, { cwd, encoding: "utf8", stdio: "pipe" });

const write = (cwd: string, file: string, content: string): void => {
    mkdirSync(dirname(join(cwd, file)), { recursive: true });
    writeFileSync(join(cwd, file), content);
};

const commit = (cwd: string, subject: string, ...files: string[]): void => {
    for (const file of files) {
        write(cwd, file, `${subject}\n`);
    }

    git(cwd, "add", ".");
    git(cwd, "commit", "-q", "-m", subject);
};

const manifest = (name: string, dependencies: Record<string, string> = {}): string => `${JSON.stringify({ dependencies, name, version: "1.0.0" }, null, 4)}\n`;

/** `a` depends on `b`, `b` on `d`; `c` depends on nothing. All are tagged `&lt;name>@1.0.0` on the first commit, unless `untagged`. */
const setup = (release: Record<string, unknown> = {}, untagged: string[] = []): string => {
    const cwd = mkdtempSync(join(tmpdir(), "vis-unreleased-deps-"));

    write(cwd, "package.json", `${JSON.stringify({ name: "fixture-root", packageManager: "pnpm@10.32.1", private: true, version: "0.0.0" })}\n`);
    write(cwd, "pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n");
    write(cwd, ".gitignore", "node_modules\n");
    write(cwd, "packages/a/package.json", manifest("@scope/a", { "@scope/b": "workspace:^" }));
    write(cwd, "packages/b/package.json", manifest("@scope/b", { "@scope/d": "workspace:^" }));
    write(cwd, "packages/c/package.json", manifest("@scope/c"));
    write(cwd, "packages/d/package.json", manifest("@scope/d"));
    write(cwd, ".vis/release/.gitkeep", "");
    write(
        cwd,
        "vis.config.cjs",
        `module.exports = ${JSON.stringify({ release: { acknowledgeUnstable: true, defaultManaged: true, ignoreCommitPattern: ["^refactor"], ...release } })};\n`,
    );

    git(cwd, "init", "-q", "--initial-branch", "main");
    git(cwd, "config", "user.email", "test@test");
    git(cwd, "config", "user.name", "Test");
    git(cwd, "config", "commit.gpgsign", "false");
    git(cwd, "config", "tag.gpgsign", "false");
    git(cwd, "add", ".");
    git(cwd, "commit", "-q", "-m", "chore: initial");

    for (const name of ["a", "b", "c", "d"].filter((entry) => !untagged.includes(entry))) {
        git(cwd, "tag", `@scope/${name}@1.0.0`);
    }

    return cwd;
};

/** A pending change file, the way a human writes one: the release `a` goes out with. */
const addChangeFile = (cwd: string, name = "a"): void => {
    write(cwd, ".vis/release/pending.md", `---\n"@scope/${name}": patch\n---\n\nfix it\n`);
    git(cwd, "add", ".");
    git(cwd, "commit", "-q", "-m", "chore: add a change file");
};

const run = async (cwd: string) => {
    const runner = createShellRunner();
    const context = await buildContext({ cwd });

    return await applyUnreleasedDependencies(context, { fileNamePrefix: "t", rebuild: async () => await buildContext({ cwd }), runner });
};

describe("release.unreleasedDependencies", () => {
    let cwd: string | undefined;

    afterEach(async () => {
        if (cwd) {
            await rm(cwd, { force: true, maxRetries: 10, recursive: true, retryDelay: 100 });
            cwd = undefined;
        }
    });

    it("names the dependency, its dependents and the commits, though the commit type is one the release ignores", async () => {
        expect.hasAssertions();

        cwd = setup();
        commit(cwd, "refactor(b): add an export", "packages/b/src/index.ts");
        commit(cwd, "fix(a): use the export", "packages/a/src/index.ts");
        addChangeFile(cwd);

        const result = await run(cwd);

        expect(result.warning).toContain("@scope/b is not in this release but has 1 commit(s) since @scope/b@1.0.0, and @scope/a depends on it.");
        expect(result.warning).toContain("- refactor(b): add an export");
        expect(result.written).toStrictEqual([]);
    });

    it("compares against the dependency's own tag, not the newest tag of any package", async () => {
        expect.hasAssertions();

        cwd = setup();
        commit(cwd, "refactor(b): add an export", "packages/b/src/index.ts");
        commit(cwd, "fix(c): something else", "packages/c/src/index.ts");
        git(cwd, "tag", "@scope/c@1.0.1");
        addChangeFile(cwd);

        const result = await run(cwd);

        expect(result.warning).toContain("- refactor(b): add an export");
    });

    it("counts only what happened after the dependency's own tag", async () => {
        expect.hasAssertions();

        cwd = setup();
        commit(cwd, "feat(b): released with the tag", "packages/b/src/index.ts");
        git(cwd, "tag", "@scope/b@1.1.0");
        addChangeFile(cwd);

        const result = await run(cwd);

        expect(result.warning).toBeUndefined();
    });

    it("ignores changes that are only tests, snapshots, docs or Markdown", async () => {
        expect.hasAssertions();

        cwd = setup();
        commit(cwd, "test(b): cover it", "packages/b/src/index.test.ts", "packages/b/__tests__/x.ts");
        commit(cwd, "docs(b): explain it", "packages/b/README.md", "packages/b/docs/guide.mdx");
        addChangeFile(cwd);

        const { warning } = await run(cwd);

        expect(warning).toBeUndefined();
    });

    it("counts a commit that touches a test and code together", async () => {
        expect.hasAssertions();

        cwd = setup();
        commit(cwd, "fix(b): with its test", "packages/b/src/index.test.ts", "packages/b/src/index.ts");
        addChangeFile(cwd);

        const { warning } = await run(cwd);

        expect(warning).toContain("- fix(b): with its test");
    });

    it("lets changedFilePatterns decide what counts, when it is set", async () => {
        expect.hasAssertions();

        cwd = setup({ changedFilePatterns: ["src/**"] });
        commit(cwd, "chore(b): a script", "packages/b/scripts/build.js");
        addChangeFile(cwd);

        const { warning } = await run(cwd);

        expect(warning).toBeUndefined();

        commit(cwd, "fix(b): source", "packages/b/src/index.ts");

        const { warning: afterSource } = await run(cwd);

        expect(afterSource).toContain("- fix(b): source");
    });

    it("skips release commits, also when the tag sits below them (tagTarget: source)", async () => {
        expect.hasAssertions();

        cwd = setup({ tagTarget: "source" });
        commit(cwd, "chore(release): @scope/b@1.0.1 [skip ci]", "packages/b/package.json");
        commit(cwd, "release: version packages [skip ci]", "packages/b/src/version.ts");
        commit(cwd, "🚀 Versioned release (#12)", "packages/b/src/other.ts");
        addChangeFile(cwd);

        const { warning } = await run(cwd);

        expect(warning).toBeUndefined();
    });

    it("does not judge a dependency that has no release tag", async () => {
        expect.hasAssertions();

        cwd = setup({}, ["b"]);
        commit(cwd, "fix(b): never released", "packages/b/src/index.ts");
        addChangeFile(cwd);

        const { warning } = await run(cwd);

        expect(warning).toBeUndefined();
    });

    it("does not report a dependency that is in the release", async () => {
        expect.hasAssertions();

        cwd = setup();
        commit(cwd, "fix(b): fixed", "packages/b/src/index.ts");
        write(cwd, ".vis/release/pending.md", `---\n"@scope/a": patch\n"@scope/b": patch\n---\n\nboth\n`);
        git(cwd, "add", ".");
        git(cwd, "commit", "-q", "-m", "chore: add a change file");

        const { warning } = await run(cwd);

        expect(warning).toBeUndefined();
    });

    it("does not look at devDependencies", async () => {
        expect.hasAssertions();

        cwd = setup();
        write(cwd, "packages/a/package.json", `${JSON.stringify({ devDependencies: { "@scope/b": "workspace:^" }, name: "@scope/a", version: "1.0.0" })}\n`);
        git(cwd, "add", ".");
        git(cwd, "commit", "-q", "-m", "chore: a dev dependency");
        commit(cwd, "fix(b): changed", "packages/b/src/index.ts");
        addChangeFile(cwd);

        const { warning } = await run(cwd);

        expect(warning).toBeUndefined();
    });

    it("does nothing with the mode off", async () => {
        expect.hasAssertions();

        cwd = setup({ unreleasedDependencies: "off" });
        commit(cwd, "fix(b): changed", "packages/b/src/index.ts");
        addChangeFile(cwd);

        const result = await run(cwd);

        expect(result.warning).toBeUndefined();
        expect(result.written).toStrictEqual([]);
    });

    it("rejects a mode that is none of the three", async () => {
        expect.hasAssertions();

        cwd = setup({ unreleasedDependencies: "always" });
        addChangeFile(cwd);

        await expect(run(cwd)).rejects.toThrow('release.unreleasedDependencies must be "off", "warn" or "release"');
    });

    it("leaves a dependency a change file has decided about, `none` included", async () => {
        expect.hasAssertions();

        cwd = setup();
        commit(cwd, "fix(b): changed", "packages/b/src/index.ts");
        write(cwd, ".vis/release/pending.md", `---\n"@scope/a": patch\n"@scope/b": none\n---\n\nnot b\n`);
        git(cwd, "add", ".");
        git(cwd, "commit", "-q", "-m", "chore: add a change file");

        const { warning } = await run(cwd);

        expect(warning).toBeUndefined();
    });

    it("does not count a package nested in the dependency as a change to the dependency", async () => {
        expect.hasAssertions();

        cwd = setup();
        write(cwd, "pnpm-workspace.yaml", "packages:\n  - 'packages/*'\n  - 'packages/b/nested'\n");
        write(cwd, "packages/b/nested/package.json", manifest("@scope/nested"));
        git(cwd, "add", ".");
        git(cwd, "commit", "-q", "-m", "chore: a nested package");
        git(cwd, "tag", "@scope/nested@1.0.0");
        commit(cwd, "fix(nested): changed", "packages/b/nested/src/index.ts");
        addChangeFile(cwd);

        const { warning } = await run(cwd);

        expect(warning).toBeUndefined();
    });

    describe("in release mode", () => {
        it("adds a patch release with the commits as its changelog entry, and the dependencies of that dependency too", async () => {
            expect.hasAssertions();

            cwd = setup({ unreleasedDependencies: "release" });
            commit(cwd, "refactor(d): new helper", "packages/d/src/index.ts");
            commit(cwd, "refactor(b): use it", "packages/b/src/index.ts");
            addChangeFile(cwd);

            const result = await run(cwd);
            const releases = Object.fromEntries(result.context.plan.releases.map((release) => [release.name, release.type]));

            expect(releases).toStrictEqual({ "@scope/a": "patch", "@scope/b": "patch", "@scope/d": "patch" });
            expect(result.written.map((path) => path.split("/").pop()).toSorted()).toStrictEqual(["t-scope-b.md", "t-scope-d.md"]);
            expect(git(cwd, "diff", "--cached", "--name-only").trim().split("\n").toSorted()).toStrictEqual([".vis/release/t-scope-b.md", ".vis/release/t-scope-d.md"]);

            const planned = result.context.plan.releases.find((release) => release.name === "@scope/b");

            expect(planned?.changeFiles.map((file) => file.body).join("\n")).toContain("- refactor(b): use it");
            expect(result.warning).toContain("A patch release for it is added.");
        });

        it("gives two dependencies whose names slugify alike a file each", async () => {
            expect.hasAssertions();

            cwd = setup({ unreleasedDependencies: "release" });
            write(cwd, "packages/x/package.json", manifest("@a/b-c"));
            write(cwd, "packages/y/package.json", manifest("@a-b/c"));
            write(cwd, "packages/a/package.json", manifest("@scope/a", { "@a-b/c": "workspace:^", "@a/b-c": "workspace:^", "@scope/b": "workspace:^" }));
            git(cwd, "add", ".");
            git(cwd, "commit", "-q", "-m", "chore: two packages");
            git(cwd, "tag", "@a/b-c@1.0.0");
            git(cwd, "tag", "@a-b/c@1.0.0");
            commit(cwd, "fix(x): changed", "packages/x/src/index.ts");
            commit(cwd, "fix(y): changed", "packages/y/src/index.ts");
            addChangeFile(cwd);

            const result = await run(cwd);
            const names = new Set(result.context.plan.releases.map((release) => release.name));

            expect(names).toContain("@a/b-c");
            expect(names).toContain("@a-b/c");
            expect(result.written.map((path) => path.split("/").pop()).toSorted()).toStrictEqual(["t-a-b-c-2.md", "t-a-b-c.md"]);
        });

        it("finds nothing more once the dependency is in the release", async () => {
            expect.hasAssertions();

            cwd = setup({ unreleasedDependencies: "release" });
            commit(cwd, "fix(b): changed", "packages/b/src/index.ts");
            addChangeFile(cwd);

            await run(cwd);

            const again = await buildContext({ cwd });

            await expect(findDependenciesWithUnreleasedChanges(again, again.plan.releases, { runner: createShellRunner() })).resolves.toStrictEqual([]);
        });
    });
});
