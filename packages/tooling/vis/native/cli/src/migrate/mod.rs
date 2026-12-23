//! The `vis migrate` flows the native binary answers: `verify`, which reads files and writes none, `turborepo`, which
//! writes `vis.config.ts` and appends to `.gitignore`, and the tool flows of [`tool`] (`gitleaks`, `secretlint`, `sherif`,
//! `kingfisher`, and `lint-staged` and `nano-staged` through [`staged`]), which read and rewrite `package.json`, the hooks
//! and the tool's own files. None of them prints through pail: the handlers use the plain `console` of the cerebro toolbox,
//! so no colour, width or clock enters their output.

use std::path::Path;

use serde_json::{Map, Value};

use crate::vis_config::{self, ConfigState};

pub(crate) mod gitleaks;
pub(crate) mod kingfisher;
pub(crate) mod lint_staged;
pub(crate) mod nano_staged;
pub(crate) mod secretlint;
pub(crate) mod sherif;
mod staged;
mod tool;
pub(crate) mod turborepo;
pub(crate) mod verify;

/// What `hook migrate` shares with the flows: the reads and the layout of a rewritten `package.json`.
pub(crate) use tool::{accessible, document, indent_for, read_text, Declined};

/// The `vis.config` of the workspace as the migrate flows may read it, or `None` when only Node reads it exactly: absent
/// (an empty map), or a literal in the working directory with no key Node's loader acts on. `security` is not one: the
/// loader only merges it with the defaults, and the plugin that reads it runs for the install commands, so it is dropped
/// from the map returned.
pub(crate) fn readable_config(cwd: &Path) -> Option<Map<String, Value>> {
    match vis_config::read(cwd) {
        ConfigState::Absent => Some(Map::new()),
        ConfigState::Static(Value::Object(mut config)) => {
            config.remove("security");

            let readable = vis_config::config_file_in(cwd)
                .is_some_and(|path| path.extension().is_some_and(|extension| extension != "json"))
                && !vis_config::requires_node(&ConfigState::Static(Value::Object(config.clone())));

            readable.then_some(config)
        }
        _ => None,
    }
}

/// The reason the `vis.config` of `cwd` is handed to Node ([`readable_config`] is `None`), or `None` when it is readable:
/// user JavaScript for a config Node must evaluate, a parity gap for a literal with a setting only Node handles.
pub(super) fn config_unreadable(cwd: &Path) -> Option<&'static str> {
    readable_config(cwd).is_none().then(|| {
        crate::process::config_reason(
            &vis_config::read(cwd),
            crate::process::reason::CONFIG_ONLY_NODE_READS,
            crate::process::reason::CONFIG_STATIC_NODE_ONLY,
        )
    })
}
