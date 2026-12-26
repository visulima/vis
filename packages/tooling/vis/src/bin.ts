// Thin entry dispatcher. Keeps only the universal early setup that must run
// before ANY command, then lazy-loads the right code path. Lightweight commands
// (notably `vis x`) take a lean fast-path and never import the full CLI module
// graph (cerebro + 60 commands + plugins) — the dominant ~180ms of cold-start.
import { getHeapStatistics } from "node:v8";

import enableCompileCache from "@visulima/cerebro/compile-cache";
import { applyHeapTuning } from "@visulima/cerebro/heap-tuning";

import { skipsHeapTuning } from "./heap-tuning-skip";
import { injectVersion } from "./io/terminal";

// `applyHeapTuning()` re-execs Node with a bumped --max-old-space-size (~290ms,
// a full extra process boot). Skip it for commands that do no heavy in-process
// work (version/help/completion, the pure dispatchers dlx/exec, and the lean
// file runner x, and fmt, which resolves a config and hands the files to a child
// oxfmt process, the read-only `release` plan commands, and `run` when the default
// heap limit is already 512 MiB or more); heavy commands
// (cache, audit, sbom, graph, …) keep the bump. Deny-list, so any
// unlisted/new command defaults to tuned — safe. The list lives in
// `heap-tuning-skip.ts` so a test can reach it without running this entry.
const firstArgument = process.argv[2] ?? "";

if (!skipsHeapTuning(process.argv.slice(2), getHeapStatistics().heap_size_limit)) {
    applyHeapTuning();
}

// Honor --no-color before any colorized output is emitted.
if (process.argv.includes("--no-color")) {
    process.env["NO_COLOR"] = "1";
    process.env["FORCE_COLOR"] = "0";
}

// Inject VIS_VERSION for child processes before any command runs.
injectVersion();

// Enable V8 compile cache for faster subsequent startups.
enableCompileCache();

// Dispatch. `vis x` runs the target file in-process via a lean path that skips
// constructing the full CLI; everything else loads the full CLI lazily. Wrapped
// in an IIFE so there is no top-level await (Node 22 warns on unsettled TLA when
// cerebro's plugin lifecycle keeps a microtask in flight as the loop empties).
//
// Note: `--ca-cert` is applied by `runCli` (the full CLI) only — the lean
// `x`/`exec`/`dlx` paths don't sync advisories or hit the registry with vis's own
// client, so a custom CA bundle has nothing to apply to on those paths.
// eslint-disable-next-line unicorn/prefer-top-level-await, no-void -- the IIFE avoids Node's "unsettled top-level await" warning; void discards the promise
void (async () => {
    // PM-shim dispatch: the `.vis/shims/<pm>` wrappers call `vis __pm-shim <pm>
    // [args]`. Pure agreement-check + exec — take the lean path (no full CLI).
    if (firstArgument === "__pm-shim") {
        const { dispatchShim } = await import("./commands/shim/dispatch");

        dispatchShim(process.argv[3] ?? "", process.argv.slice(4));

        return;
    }

    // What the native CLI starts after a `vis run` on a terminal: the notices Node prints after a command. Lean on
    // purpose (no CLI is built) and exits when done: a registry query that is still open must not keep it alive.
    if (firstArgument === "__post-command") {
        // The binary stops this process at its own limit; this bounds it when the binary is gone (killed) before that.
        setTimeout(() => {
            // eslint-disable-next-line unicorn/no-process-exit -- the step is over whatever is still pending
            process.exit(0);
        }, 5000).unref();

        try {
            const { runPostCommandEntry } = await import("./post-command-entry");

            await runPostCommandEntry(process.argv.slice(3));
        } finally {
            // eslint-disable-next-line unicorn/no-process-exit -- the entry ends here whatever is still pending
            process.exit(0);
        }
    }

    // What the native CLI starts to show a failed task's output as the Node view does (the source-mapped block): the text
    // comes in on standard input and goes out on standard output. Lean on purpose, and ended at once whatever is pending.
    if (firstArgument === "__render-failure") {
        // The binary stops this process at its own limit; this bounds it when the binary is gone before that.
        setTimeout(() => {
            // eslint-disable-next-line unicorn/no-process-exit -- the step is over whatever is still pending
            process.exit(0);
        }, 15_000).unref();

        // The text goes through a pipe, where the colour library would find none; the view the block is for is a terminal
        // that draws colour (a run with NO_COLOR is not answered by the binary).
        if (!process.env["NO_COLOR"]) {
            process.env["FORCE_COLOR"] = "3";
        }

        try {
            const { runRenderFailureEntry } = await import("./render-failure-entry");

            await runRenderFailureEntry();
        } finally {
            // eslint-disable-next-line unicorn/no-process-exit -- the entry ends here whatever is still pending
            process.exit(0);
        }
    }

    // Config emitter for the native CLI: evaluates a vis.config and writes it as JSON.
    if (firstArgument === "__emit-config") {
        const { runEmitConfig } = await import("./config/emit");

        await runEmitConfig(process.argv.slice(3));

        return;
    }

    if (firstArgument === "x") {
        const { runLeanX } = await import("./commands/x/lean");

        await runLeanX(process.argv.slice(3));

        return;
    }

    // exec / dlx are pure child-dispatchers — take the lean entry (no 60-command
    // CLI, no config/security/post plugins, which don't apply to them).
    if (firstArgument === "exec" || firstArgument === "dlx") {
        const { runExecCli } = await import("./cli-exec");

        await runExecCli();

        return;
    }

    const { runCli } = await import("./cli-main");

    await runCli();
})();
