import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it } from "vitest";

import { discoverPackageJsonFiles } from "../../../src/commands/sort-package-json/handler";
import { VisUserError } from "../../../src/errors/vis-user-error";

let root: string;

const writeJson = (relativePath: string, data: unknown): void => {
    const fullPath = join(root, relativePath);

    mkdirSync(join(fullPath, ".."), { recursive: true });
    writeFileSync(fullPath, `${JSON.stringify(data, undefined, 2)}\n`);
};

describe("sort-package-json positional paths", () => {
    beforeEach(() => {
        root = mkdtempSync(join(tmpdir(), "vis-sort-targets-"));
        writeJson("package.json", { name: "root" });
        writeFileSync(join(root, "pnpm-workspace.yaml"), "packages:\n  - 'packages/*'\n");
        writeJson("packages/foo/package.json", { name: "foo" });
        writeJson("templates/t1/package.json", { name: "t1" });
        writeJson("templates/t1/nested/package.json", { name: "nested" });
        writeJson("templates/t1/node_modules/dep/package.json", { name: "dep" });
    });

    afterEach(() => {
        rmSync(root, { force: true, recursive: true });
    });

    it("keeps the workspace set when no path is given", () => {
        expect.assertions(1);

        const { files } = discoverPackageJsonFiles(root, []);

        expect(files.map((file) => file.replace(`${root}/`, ""))).toStrictEqual(["package.json", "packages/foo/package.json"]);
    });

    it("processes exactly the named file, even though it is outside the workspace", () => {
        expect.assertions(1);

        const target = join(root, "templates/t1/package.json");
        const { files } = discoverPackageJsonFiles(root, [], [target]);

        expect(files).toStrictEqual([target]);
    });

    it("expands a directory to every manifest beneath it, skipping node_modules", () => {
        expect.assertions(1);

        const { files } = discoverPackageJsonFiles(root, [], [join(root, "templates")]);

        expect(files.map((file) => file.replace(`${root}/`, "")).sort()).toStrictEqual(["templates/t1/nested/package.json", "templates/t1/package.json"]);
    });

    it("still applies --ignore to the named files", () => {
        expect.assertions(1);

        const { files } = discoverPackageJsonFiles(root, ["**/nested/**"], [join(root, "templates")]);

        expect(files.map((file) => file.replace(`${root}/`, ""))).toStrictEqual(["templates/t1/package.json"]);
    });

    it("rejects a path that does not exist, naming it", () => {
        expect.assertions(2);

        try {
            discoverPackageJsonFiles(root, [], [join(root, "missing/package.json")]);
        } catch (error) {
            expect(error).toBeInstanceOf(VisUserError);
            expect((error as Error).message).toContain("No such file or directory");
        }
    });
});
