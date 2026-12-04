import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const mocks = vi.hoisted(() => {
    return {
        getPackument: vi.fn(),
        info: vi.fn(),
        presentMarshallFindings: vi.fn(async () => true),
        resolveExplicitPackages: vi.fn(async (packages: string[]) => packages.map((argument) => { return { name: argument.replace(/(?<=.)@.*$/, ""), version: "1.0.0" }; })),
        runAdd: vi.fn(() => 0),
        runMarshallPipeline: vi.fn(async () => {
            return {};
        }),
        runTyposquatCheck: vi.fn(async (names: string[]) => {
            return { ok: true, packages: names };
        }),
    };
});

vi.mock(import("../../../src/io/logger"), () => ({ pail: { debug: vi.fn(), error: vi.fn(), info: mocks.info, notice: vi.fn(), warn: vi.fn() } } as never));

vi.mock(import("../../../src/pm/pm-runner"), async () => {
    const { join: joinPath } = await import("node:path");
    const { readFileSync } = await import("node:fs");

    return {
        detectPm: () => {
            return { name: "pnpm", version: "10.0.0" };
        },
        findInstalledPackage: (from: string, name: string) => {
            const directory = joinPath(from, "node_modules", name);

            try {
                return { directory, manifest: JSON.parse(readFileSync(joinPath(directory, "package.json"), "utf8")) };
            } catch {
                return undefined;
            }
        },
        resolveInstaller: () => {
            return { name: "pnpm", version: "10.0.0" };
        },
        runAdd: mocks.runAdd,
        runInstall: vi.fn(() => 0),
    } as never;
});

// Only the `--to` path reads the workspace, the catalogs and the editorconfig, and loading them pulls in the native addons.
vi.mock(import("../../../src/config/workspace"), () => ({ discoverWorkspace: vi.fn() } as never));

vi.mock(import("../../../src/util/catalog"), () => ({ readCatalogs: vi.fn() } as never));

vi.mock(import("../../../src/util/conform-to-catalog"), () => ({ conformToCatalog: vi.fn() } as never));

vi.mock(import("../../../src/util/editorconfig"), () => ({ resolveIndentForExistingFile: vi.fn() } as never));

vi.mock(import("../../../src/runtime/command-runtime"), () => ({ resolveCommandRuntime: () => undefined, runtimeInstallerBackend: () => undefined } as never));

vi.mock(import("../../../src/security/typosquats"), () => ({ runTyposquatCheck: mocks.runTyposquatCheck } as never));

vi.mock(import("../../../src/security/marshalls/pipeline"), () => ({ runMarshallPipeline: mocks.runMarshallPipeline } as never));

vi.mock(import("../../../src/security/marshalls/decision-prompt"), () => ({ presentMarshallFindings: mocks.presentMarshallFindings } as never));

vi.mock(import("../../../src/security/marshalls/resolve-explicit"), () => ({ resolveExplicitPackages: mocks.resolveExplicitPackages, resolveLatestVersions: vi.fn(async () => new Map()) } as never));

vi.mock(import("../../../src/security/marshalls/packument"), () => ({ getPackument: mocks.getPackument } as never));

vi.mock(import("../../../src/commands/update/handler"), () => ({ readPmNativeMinimumReleaseAge: () => {
    return {};
} } as never));

const { default: add } = await import("../../../src/commands/add/handler");

const typesPackument = (versions: Record<string, { deprecated?: string }>) => {
    return {
        name: "@types/express",
        versions: Object.fromEntries(Object.entries(versions).map(([version, entry]) => [version, { version, ...entry }])),
    };
};

describe("vis add --save-types", () => {
    let directory: string;

    const installPackage = (name: string, manifest: Record<string, unknown>): void => {
        const packageDirectory = join(directory, "node_modules", name);

        mkdirSync(packageDirectory, { recursive: true });
        writeFileSync(join(packageDirectory, "package.json"), JSON.stringify(manifest));
    };

    const run = async (argument: string[], options: Record<string, unknown> = {}, workspaceRoot?: string): Promise<void> => {
        await add({
            argument,
            logger: console,
            options: { saveTypes: true, socketCheck: false, ...options },
            visConfig: undefined,
            workspaceRoot,
        } as never);
    };

    beforeEach(() => {
        directory = mkdtempSync(join(tmpdir(), "vis-add-types-"));
        writeFileSync(join(directory, "package.json"), JSON.stringify({ name: "app" }));
        vi.spyOn(process, "cwd").mockReturnValue(directory);

        for (const mock of Object.values(mocks)) {
            mock.mockClear();
        }

        mocks.runAdd.mockReturnValue(0);
        mocks.presentMarshallFindings.mockResolvedValue(true);
        installPackage("express", { main: "index.js", version: "4.19.2" });
        mocks.getPackument.mockResolvedValue(typesPackument({ "4.17.21": {}, "5.0.0": {} }));
    });

    afterEach(() => {
        vi.restoreAllMocks();
        rmSync(directory, { force: true, recursive: true });
        process.exitCode = undefined;
    });

    it("runs the manager a second time for the types, as a dev dependency on the installed major", async () => {
        expect.assertions(4);

        await run(["express"]);

        expect(mocks.runAdd).toHaveBeenCalledTimes(2);
        expect(mocks.runAdd.mock.calls[0]?.[1]).toMatchObject({ packages: ["express"], saveDev: false });
        expect(mocks.runAdd.mock.calls[1]?.[1]).toMatchObject({ exact: false, global: false, optional: false, packages: ["@types/express@4.17.21"], peer: false, saveDev: true });
        expect(process.exitCode).toBeUndefined();
    });

    it("reads the registry configuration of a standalone project from the working directory", async () => {
        expect.assertions(1);

        await run(["express"]);

        expect(mocks.getPackument).toHaveBeenCalledWith("@types/express", { workspaceRoot: directory });
    });

    it("still saves the types to devDependencies when the package itself is added with --save-peer", async () => {
        expect.assertions(2);

        await run(["express"], { savePeer: true });

        expect(mocks.runAdd.mock.calls[0]?.[1]).toMatchObject({ peer: true });
        expect(mocks.runAdd.mock.calls[1]?.[1]).toMatchObject({ peer: false, saveDev: true });
    });

    it("looks for the installed package where --workspace-root put it, not in the package it was run from", async () => {
        expect.assertions(3);

        const subPackage = join(directory, "packages", "app");

        mkdirSync(subPackage, { recursive: true });
        vi.spyOn(process, "cwd").mockReturnValue(subPackage);

        // The sub-package resolves an older major of its own; the root, which receives the add, has express 4.
        mkdirSync(join(subPackage, "node_modules", "express"), { recursive: true });
        writeFileSync(join(subPackage, "node_modules", "express", "package.json"), JSON.stringify({ version: "3.21.2" }));
        mocks.getPackument.mockResolvedValue(typesPackument({ "3.0.0": {}, "4.17.21": {} }));

        await run(["express"], { workspaceRoot: true }, directory);

        expect(mocks.runAdd).toHaveBeenCalledTimes(2);
        expect(mocks.runAdd.mock.calls[1]?.[1]).toMatchObject({ packages: ["@types/express@4.17.21"], saveDev: true, workspaceRoot: true });
        expect(process.exitCode).toBeUndefined();
    });

    it("passes the same script policy to the second run", async () => {
        expect.assertions(2);

        await run(["express"]);

        expect(mocks.runAdd.mock.calls[0]?.[4]).toMatchObject({ ignoreScripts: true });
        expect(mocks.runAdd.mock.calls[1]?.[4]).toMatchObject({ ignoreScripts: true });
    });

    it("sends the @types package through the typosquat and marshall checks like a typed package", async () => {
        expect.assertions(3);

        await run(["express"]);

        expect(mocks.runTyposquatCheck).toHaveBeenLastCalledWith(["@types/express"], undefined);
        expect(mocks.resolveExplicitPackages).toHaveBeenLastCalledWith(["@types/express@4.17.21"]);
        expect(mocks.runMarshallPipeline).toHaveBeenCalledTimes(2);
    });

    it("applies the --no-*-check flags to the @types package as well", async () => {
        expect.assertions(3);

        await run(["express"], { marshallCheck: false, typosquatCheck: false });

        expect(mocks.runTyposquatCheck).not.toHaveBeenCalled();
        expect(mocks.runMarshallPipeline).not.toHaveBeenCalled();
        expect(mocks.runAdd).toHaveBeenCalledTimes(2);
    });

    it("skips the types, and keeps the exit code, when a marshall check stops the @types package", async () => {
        expect.assertions(4);

        mocks.presentMarshallFindings.mockResolvedValueOnce(true).mockResolvedValueOnce(false);

        await run(["express"]);

        expect(mocks.runAdd).toHaveBeenCalledTimes(1);
        expect(mocks.info).toHaveBeenCalledWith("skipped @types/express: a pre-add check did not let it through");
        expect(process.exitCode).toBeUndefined();
        expect(mocks.runMarshallPipeline).toHaveBeenCalledTimes(2);
    });

    it("keeps the main add when the registry lookup throws", async () => {
        expect.assertions(3);

        mocks.getPackument.mockRejectedValue(new Error("connect ECONNREFUSED"));

        await run(["express"]);

        expect(mocks.runAdd).toHaveBeenCalledTimes(1);
        expect(mocks.info).toHaveBeenCalledWith("skipped @types/express: lookup failed (connect ECONNREFUSED)");
        expect(process.exitCode).toBeUndefined();
    });

    it("keeps the main add and the exit code when the second manager run fails", async () => {
        expect.assertions(3);

        mocks.runAdd.mockReturnValueOnce(0).mockReturnValueOnce(1);

        await run(["express"]);

        expect(mocks.runAdd).toHaveBeenCalledTimes(2);
        expect(mocks.info).toHaveBeenCalledWith("skipped @types/express: the package manager exited with code 1");
        expect(process.exitCode).toBeUndefined();
    });

    it("keeps the main add and the exit code when the second manager run throws", async () => {
        expect.assertions(2);

        mocks.runAdd.mockReturnValueOnce(0).mockImplementationOnce(() => {
            throw new Error("spawn pnpm ENOENT");
        });

        await run(["express"]);

        expect(mocks.info).toHaveBeenCalledWith("skipped @types/express: the package manager exited with code 1");
        expect(process.exitCode).toBeUndefined();
    });

    it("does not look for types when the main add failed", async () => {
        expect.assertions(3);

        mocks.runAdd.mockReturnValue(3);

        await run(["express"]);

        expect(mocks.runAdd).toHaveBeenCalledTimes(1);
        expect(mocks.getPackument).not.toHaveBeenCalled();
        expect(process.exitCode).toBe(3);
    });

    it("prints a skip line and succeeds when there is no @types release", async () => {
        expect.assertions(3);

        mocks.getPackument.mockResolvedValue(undefined);

        await run(["express"]);

        expect(mocks.runAdd).toHaveBeenCalledTimes(1);
        expect(mocks.info).toHaveBeenCalledWith("skipped @types/express: no such package on the registry");
        expect(process.exitCode).toBeUndefined();
    });

    it("does nothing extra without the flag", async () => {
        expect.assertions(3);

        await run(["express"], { saveTypes: false });

        expect(mocks.runAdd).toHaveBeenCalledTimes(1);
        expect(mocks.getPackument).not.toHaveBeenCalled();
        expect(mocks.info).not.toHaveBeenCalled();
    });

    it("does nothing extra when the added package is an @types package", async () => {
        expect.assertions(2);

        await run(["@types/express"]);

        expect(mocks.runAdd).toHaveBeenCalledTimes(1);
        expect(mocks.getPackument).not.toHaveBeenCalled();
    });

    it("leaves an @types package the project already lists as it is", async () => {
        expect.assertions(2);

        writeFileSync(join(directory, "package.json"), JSON.stringify({ dependencies: { "@types/express": "^4.0.0" } }));

        await run(["express"]);

        expect(mocks.runAdd).toHaveBeenCalledTimes(1);
        expect(mocks.getPackument).not.toHaveBeenCalled();
    });

    it.each([{ global: true }, { to: "web" }, { filter: ["app"] }])("rejects --save-types with %j before any manager runs", async (combination) => {
        expect.assertions(2);

        await expect(run(["express"], combination)).rejects.toThrow("--save-types cannot be combined");
        expect(mocks.runAdd).not.toHaveBeenCalled();
    });
});
