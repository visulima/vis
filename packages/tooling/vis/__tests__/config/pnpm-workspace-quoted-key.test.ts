import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { readPnpmWorkspacePatterns } from "../../src/config/workspace";

describe(readPnpmWorkspacePatterns, () => {
    let root: string;

    beforeEach(() => {
        root = mkdtempSync(join(tmpdir(), "vis-pnpm-quoted-key-"));
    });

    afterEach(() => {
        rmSync(root, { force: true, recursive: true });
    });

    it("reads packages when the key is unquoted", () => {
        expect.assertions(1);

        writeFileSync(join(root, "pnpm-workspace.yaml"), "packages:\n    - apps/*\n");

        expect(readPnpmWorkspacePatterns(root)).toStrictEqual(["apps/*"]);
    });

    it("reads packages when the key is double-quoted, which pnpm also accepts", () => {
        expect.assertions(1);

        writeFileSync(join(root, "pnpm-workspace.yaml"), '"packages":\n    - "apps/*"\n');

        expect(readPnpmWorkspacePatterns(root)).toStrictEqual(["apps/*"]);
    });

    it("reads packages when the key is single-quoted", () => {
        expect.assertions(1);

        writeFileSync(join(root, "pnpm-workspace.yaml"), "'packages':\n    - 'apps/*'\n    - '!apps/legacy'\n");

        expect(readPnpmWorkspacePatterns(root)).toStrictEqual(["apps/*", "!apps/legacy"]);
    });

    it("returns undefined when the file has no packages list", () => {
        expect.assertions(1);

        writeFileSync(join(root, "pnpm-workspace.yaml"), "overrides:\n    lodash: 4.17.21\n");

        expect(readPnpmWorkspacePatterns(root)).toBeUndefined();
    });
});
