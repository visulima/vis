//! What `vis docker init`, `vis docker prune` and `vis docker lint` share: the context they answer in, and the shape of the plain text
//! they take as a value.
//!
//! All three run in the context the other read-only commands answer: a unix CI run with neither stream on a terminal, none of
//! the settings that change what Node prints, the root of a pnpm workspace as Node's search finds it, and a
//! `vis.config` that is absent or a literal whose keys cannot change the projects (see [`crate::config_workspace`]).

use std::env;
use std::io::{self, IsTerminal};
use std::path::{Path, PathBuf};

use crate::config_workspace::{read_vetted, Consumer, Vetted};
use crate::node_context::{
    config_context_is_native, inherited_root_allows, monorepo_root, output_settings_are_default, quiet_context,
};
use crate::text::is_ascii_graphic;
use crate::vis_config::has_vis_config;

/// The workspace root of a run the docker commands can answer.
pub(crate) struct Context {
    pub(crate) root: PathBuf,
    /// The literal config of the root, when there is one.
    pub(crate) vetted: Option<Vetted>,
}

/// The context of a run from `cwd`, or `None` when Node must answer.
pub(crate) fn docker_context(cwd: &Path) -> Option<Context> {
    let root = monorepo_root(cwd)?;

    if !output_settings_are_default()
        || io::stdout().is_terminal()
        || !inherited_root_allows(&root, env::var_os("VIS_MONOREPO_ROOT").as_deref())
    {
        return None;
    }

    if has_vis_config(cwd) {
        // Node loads the config of the workspace root only, and the binary reads it from the root alone.
        if cwd != root || !config_context_is_native() {
            return None;
        }

        return Some(Context { vetted: Some(read_vetted(&root, Consumer::Graph)?), root });
    }

    quiet_context(cwd, &root).then_some(Context { root, vetted: None })
}

/// A value the parser of the Node CLI hands over as the text it is: printable ASCII with no space that starts with a
/// letter, a digit or `@`, so it is no flag, no number it could read otherwise, and nothing pail wraps in its own way.
pub(crate) fn plain_value(value: &str) -> bool {
    is_ascii_graphic(value) && value.bytes().next().is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'@')
}

/// A path relative to the workspace root, made only of plain segments: `@visulima/path`'s `join` leaves it as it is,
/// apart from a leading `./`, which it drops. `None` for an absolute path, an empty path and an empty, `.` or `..`
/// segment.
pub(crate) fn plain_relative(path: &str) -> Option<&str> {
    let path = path.strip_prefix("./").unwrap_or(path);

    (!path.is_empty() && !path.contains('\\') && path.split('/').all(|segment| !matches!(segment, "" | "." | "..")))
        .then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_is_plain_when_it_cannot_be_read_as_anything_else() {
        for plain in ["22", "app", "@scope/app", "a,b", "22.04"] {
            assert!(plain_value(plain), "{plain}");
        }

        for other in ["", "-x", "a b", ".5", "é", "a\tb", "/abs"] {
            assert!(!plain_value(other), "{other:?}");
        }
    }

    #[test]
    fn a_relative_path_keeps_only_plain_segments() {
        assert_eq!(plain_relative(".vis/docker"), Some(".vis/docker"));
        assert_eq!(plain_relative("./ctx"), Some("ctx"));

        for other in ["", "/abs", "a//b", "a/", "./", "a/../b", "..", ".", "a\\b", "a/./b"] {
            assert_eq!(plain_relative(other), None, "{other:?}");
        }
    }
}
