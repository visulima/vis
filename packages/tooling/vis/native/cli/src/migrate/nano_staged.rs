//! `vis migrate nano-staged` — the native port of `src/commands/migrate/nano-staged.ts`, dry run and apply together. The
//! flow is [`super::staged`], which `lint-staged` shares; this module holds the names of the tool.

use std::ffi::OsString;

use super::staged::{self, Staged};
use super::tool::{self, Context, Declined, Plan};

const TOOL: Staged = Staged {
    name: "nano-staged",
    json_configs: &[".nano-staged.json", ".nanostagedrc"],
    other_configs: &[
        ".nano-staged.mjs",
        ".nano-staged.cjs",
        ".nano-staged.js",
        "nano-staged.config.mjs",
        "nano-staged.config.cjs",
        "nano-staged.config.js",
        "nano-staged.config.mts",
        "nano-staged.config.cts",
        "nano-staged.config.ts",
    ],
    rc: ".nanostagedrc",
};

/// Answers `vis migrate nano-staged` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    tool::run("nano-staged", "\u{2500}\u{2500} Migrating nano-staged \u{2500}\u{2500}", flow, args, raw_args)
}

fn flow(context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    staged::flow(&TOOL, context, plan)
}
