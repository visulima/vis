import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

import { findMonorepoRootSync as visulimaPackage_findMonorepoRootSync } from "@visulima/package";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { VisUserError } from "../../src/errors/vis-user-error";
import configLoaderPlugin from "../../src/plugins/config-loader";

// The no-workspace case cannot be reached from a test: the vis package sits inside this repository,
// which is itself a pnpm workspace. The workspace lookup is therefore controlled per test.
vi.mock("@visulima/package", async (importOriginal) => {
    const original = await importOriginal<typeof import("@visulima/package")>();

    return { ...original, findMonorepoRootSync: vi.fn(original.findMonorepoRootSync) };
});

const findMonorepoRootSync = vi.mocked(visulimaPackage_findMonorepoRootSync);
const actualPackage = await vi.importActual<typeof import("@visulima/package")>("@visulima/package");
const realFindMonorepoRootSync = actualPackage.findMonorepoRootSync;

describe("configLoaderPlugin with a config that fails to load", () => {
    let root: string;
    let originalArgv: string[];
    let originalRoot: string | undefined;

    beforeEach(() => {
        root = mkdtempSync(join(tmpdir(), "vis-config-failure-"));
        originalArgv = process.argv;
        originalRoot = process.env["VIS_MONOREPO_ROOT"];
        process.env["VIS_MONOREPO_ROOT"] = root;
        findMonorepoRootSync.mockImplementation(realFindMonorepoRootSync);
    });

    afterEach(() => {
        process.argv = originalArgv;

        if (originalRoot === undefined) {
            delete process.env["VIS_MONOREPO_ROOT"];
        } else {
            process.env["VIS_MONOREPO_ROOT"] = originalRoot;
        }

        rmSync(root, { force: true, recursive: true });
    });

    const toolboxFor = (options: Record<string, unknown> = {}) => {
        const logger = { debug: vi.fn(), error: vi.fn(), info: vi.fn(), warn: vi.fn() };

        return { logger, options } as never;
    };

    const runWithCommand = (command: string, toolbox: unknown): Promise<void> => {
        process.argv = ["node", "vis", command];

        return configLoaderPlugin.beforeCommand?.(toolbox as never) ?? Promise.resolve();
    };

    it("fails the command with the loader error and no hint to delete the file", async () => {
        expect.assertions(4);

        writeFileSync(join(root, "vis.config.ts"), 'throw new Error("config-exploded");\n');

        const error = await runWithCommand("run", toolboxFor()).catch((error_: unknown) => error_);

        expect(error).toBeInstanceOf(VisUserError);
        expect((error as Error).message).toContain("config-exploded");
        expect((error as Error).message).toContain("Fix the error above");
        expect((error as Error).message).not.toMatch(/rm |vis init/u);
    });

    it("lets doctor carry on with defaults and report the failure through visConfigError", async () => {
        expect.assertions(2);

        writeFileSync(join(root, "vis.config.ts"), 'throw new Error("config-exploded");\n');

        const toolbox = toolboxFor() as { visConfig?: unknown; visConfigError?: { message: string } };

        await runWithCommand("doctor", toolbox);

        expect(toolbox.visConfig).toStrictEqual({});
        expect(toolbox.visConfigError?.message).toContain("config-exploded");
    });

    it("fails the command when versionConstraint is not satisfied, instead of running it", async () => {
        expect.assertions(2);

        writeFileSync(join(root, "vis.config.ts"), 'export default { versionConstraint: ">=99.0.0" };\n');

        const error = await runWithCommand("run", toolboxFor()).catch((error_: unknown) => error_);

        expect(error).toBeInstanceOf(VisUserError);
        expect((error as Error).message).toContain("vis version too old");
    });

    it("outside a workspace, says the config is ignored and does not load it", async () => {
        expect.assertions(3);

        findMonorepoRootSync.mockImplementation(() => {
            throw new Error("No monorepo root could be found upwards from the directory /tmp/x using lerna, yarn, pnpm, or npm as indicators.");
        });
        delete process.env["VIS_MONOREPO_ROOT"];

        const configFile = join(root, "vis.config.ts");

        writeFileSync(configFile, 'throw new Error("never-loaded");\n');

        const toolbox = toolboxFor({ config: configFile }) as {
            logger: { warn: ReturnType<typeof vi.fn> };
            visConfig?: unknown;
        };

        await runWithCommand("secrets", toolbox);

        expect(toolbox.logger.warn).toHaveBeenCalledWith(expect.stringContaining(`No workspace found, so vis is ignoring ${configFile}`));
        expect(toolbox.visConfig).toStrictEqual({});
        expect(toolbox.logger.warn).toHaveBeenCalledTimes(1);
    });
});
