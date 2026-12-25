import { existsSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { basename, delimiter, dirname, join } from "node:path";

/**
 * The native `vis run` rules out npm's `script-shell` setting only for an npm it can read: the first `npm` on `PATH` has to be a link to
 * npm's own `npm-cli.js`. A version manager that wraps `npm` in a script (mise's wrapper, which reshims after a global install) is one it
 * cannot read, so every run goes to Node, and the tests of the native answer see a hand-over where CI, with a plain npm, sees none.
 *
 * Where the first `npm` is no such link and the npm that ships with the Node running the tests is there, the `PATH` of the tests starts
 * with a link to it. Everywhere else (CI, a plain install, Windows) nothing changes.
 */
const firstOnPath = (name: string): string | undefined => (process.env["PATH"] ?? "").split(delimiter).filter(Boolean).map((directory) => join(directory, name)).find((candidate) => existsSync(candidate));

const bundledNpm = join(dirname(dirname(realpathSync(process.execPath))), "lib", "node_modules", "npm", "bin", "npm-cli.js");
const current = firstOnPath("npm");

if (process.platform !== "win32" && existsSync(bundledNpm) && (current === undefined || basename(realpathSync(current)) !== "npm-cli.js")) {
    const directory = mkdtempSync(join(tmpdir(), "vis-plain-npm-"));

    symlinkSync(bundledNpm, join(directory, "npm"));
    process.env["PATH"] = `${directory}${delimiter}${process.env["PATH"] ?? ""}`;
    process.once("exit", () => {
        rmSync(directory, { force: true, recursive: true });
    });
}
