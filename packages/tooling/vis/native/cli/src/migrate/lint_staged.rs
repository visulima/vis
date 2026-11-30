//! `vis migrate lint-staged` — the native port of `src/commands/migrate/lint-staged.ts`, dry run and apply together. The
//! flow is [`super::staged`], which `nano-staged` shares; this module holds the names of the tool.

use std::ffi::OsString;

use super::staged::{self, Staged};
use super::tool::{self, Context, Declined, Plan};

const TOOL: Staged = Staged {
    name: "lint-staged",
    json_configs: &[".lintstagedrc.json", ".lintstagedrc"],
    other_configs: &[
        ".lintstagedrc.yaml",
        ".lintstagedrc.yml",
        ".lintstagedrc.mjs",
        "lint-staged.config.mjs",
        ".lintstagedrc.cjs",
        "lint-staged.config.cjs",
        ".lintstagedrc.js",
        "lint-staged.config.js",
        ".lintstagedrc.ts",
        "lint-staged.config.ts",
        ".lintstagedrc.mts",
        "lint-staged.config.mts",
        ".lintstagedrc.cts",
        "lint-staged.config.cts",
    ],
    rc: ".lintstagedrc",
};

/// Answers `vis migrate lint-staged` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    tool::run("lint-staged", "\u{2500}\u{2500} Migrating lint-staged \u{2500}\u{2500}", flow, args, raw_args)
}

fn flow(context: &Context, plan: &mut Plan) -> Result<(), Declined> {
    staged::flow(&TOOL, context, plan)
}
