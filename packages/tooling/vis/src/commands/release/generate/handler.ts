/**
 * `vis release generate` — auto-derive a change file from branch commits.
 *
 * Thin cerebro wrapper around {@link runGenerate}; the derivation itself
 * lives in `release/core/generate/run.ts` so `vis release ci release
 * --generate` can reuse it in-process (issue #864).
 *
 * Range resolution, in precedence order:
 *   1. `--from &lt;ref>`
 *   2. `--since-last-release` — the most recent `releaseTagPattern` tag
 *      reachable from HEAD (workspace-wide). No matching tag is an
 *      error unless `--allow-full-history` says the whole history is
 *      really what you want.
 *   3. the merge-base with `baseBranch`.
 */

import { relative } from "node:path";

import type { CommandExecute, Toolbox } from "@visulima/cerebro";

import { runGenerate } from "../../../release/core/generate/run";
import { applyUnreleasedDependencies, buildContext, findDependenciesWithUnreleasedChanges } from "../../../release/core/orchestrator";
import { describeDependenciesWithUnreleasedChanges, resolveUnreleasedDependenciesMode } from "../../../release/core/orchestrator/unreleased-changes";
import { createShellRunner } from "../../../release/core/shell-runner";
import type { ReleaseGenerateOptions } from "./index";

const execute = async ({ fs, logger, options, workspaceRoot }: Toolbox<Console, ReleaseGenerateOptions>): Promise<void> => {
    const cwd = workspaceRoot ?? process.cwd();
    const runner = createShellRunner();
    const ctx = await buildContext({ cwd, skipRegistryLookup: true });

    const { printConfigIfRequested } = await import("../../../release/core/print-config");

    if (printConfigIfRequested(options, ctx, logger)) {
        return;
    }

    const result = await runGenerate({
        allowFullHistory: options.allowFullHistory === true,
        channelPrerelease: ctx.channelPrerelease,
        config: ctx.config,
        cwd,
        dryRun: options.dryRun === true,
        from: options.from,
        fs,
        name: options.name,
        packages: ctx.packages,
        perPackageConfig: ctx.perPackageConfig,
        runner,
        sinceLastRelease: options.sinceLastRelease === true,
        workspaceDirs: ctx.workspaceDirs,
    });

    // `runGenerate` is pure core — it returns what happened, this layer
    // prints it. Notes/warnings first so they read as context for the
    // outcome that follows.
    for (const note of result.notes) {
        logger.info(note);
    }

    for (const warning of result.warnings) {
        logger.warn(warning);
    }

    if (result.status === "failed") {
        logger.error(result.error);
        process.exitCode = 1;

        return;
    }

    // An internal dependency of the release that is not in it but has commits since its own tag: warn, or release it too.
    const checkDependencies = async (): Promise<void> => {
        const mode = resolveUnreleasedDependenciesMode(ctx.config.unreleasedDependencies);

        if (mode === "off") {
            return;
        }

        if (result.status === "dry-run") {
            const planned: { name: string }[] = [...ctx.plan.releases];

            for (const name of result.bumps.keys()) {
                planned.push({ name });
            }

            const found = await findDependenciesWithUnreleasedChanges(ctx, planned, { runner });

            if (found.length > 0) {
                logger.warn(`${mode === "release" ? "[dry-run] would also add a patch release here:\n" : ""}${describeDependenciesWithUnreleasedChanges(found, mode === "release")}`);
            }

            return;
        }

        // The files just written are part of the plan the dependencies are judged against.
        const rebuild = async (): Promise<typeof ctx> => await buildContext({ cwd, skipRegistryLookup: true });
        const checked = await applyUnreleasedDependencies(result.status === "written" ? await rebuild() : ctx, { fileNamePrefix: "unreleased", rebuild, runner });

        if (checked.warning !== undefined) {
            logger.warn(checked.warning);
        }

        for (const path of checked.written) {
            logger.info(`Created ${relative(cwd, path)} (unreleased dependency: patch)`);
        }
    };

    if (result.status === "no-changes") {
        await checkDependencies();

        return;
    }

    if (result.status === "dry-run") {
        logger.info("[dry-run] would write:");
        logger.info(result.content);
        await checkDependencies();

        return;
    }

    for (const file of result.files) {
        logger.info(`Created ${relative(cwd, file.path)} (${file.package}: ${result.bumps.get(file.package)})`);
    }

    await checkDependencies();
};

// fallow-ignore-next-line unused-export -- lazy-loaded command entry (cerebro loader/lazyNamed dynamic import)
export default execute as CommandExecute<Toolbox>;
