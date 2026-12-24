//! The environment a task's child gets, as the Node run hands it over under the default (`inherit`) policy: the
//! environment of the Node process, with what the run injects on top (`composeTaskEnv` in
//! `src/commands/run/task-env.ts`) and every `node_modules/.bin` from the task's directory up put in front of `PATH`
//! (`buildEnhancedPath` in `task-runner/src/path-utils.ts`).
//!
//! The Node process's environment is this one with what the Node CLI writes into its own (`CEREBRO_OUTPUT_LEVEL`,
//! `VIS_MONOREPO_ROOT`, `VIS_VERSION`), and, when the launcher started it, without what the launcher sets for this
//! binary alone (`VIS_FALLBACK_ENTRY`, `VIS_HANDBACK_STATUS`, `VIS_NODE`, `VIS_NODE_VERSION`: the Node it falls back
//! to runs in the launcher's own process, which never had them). `FORCE_COLOR` is left as it is: off a terminal Node only
//! passes on the value the environment already holds.

use std::collections::HashMap;
use std::env;
use std::path::Path;

/// What cerebro records as its output level for a run without `--quiet`, `--verbose`, `--debug` or `DEBUG`.
const DEFAULT_OUTPUT_LEVEL: &str = "32";

/// `MAX_ANCESTOR_WALK`: the most `node_modules/.bin` directories put in front of `PATH`.
const MAX_BIN_DIRECTORIES: usize = 64;

/// What the launcher sets for this binary and the Node CLI it falls back to never sees.
const LAUNCHER_ONLY: [&str; 4] = ["VIS_FALLBACK_ENTRY", "VIS_HANDBACK_STATUS", "VIS_NODE", "VIS_NODE_VERSION"];

/// The `PATH` of a child that runs in `directory`: each `node_modules/.bin` from it up to the root, nearest first,
/// then `path` when it is not empty.
fn enhanced_path(directory: &Path, path: &str) -> String {
    let mut entries: Vec<String> = directory
        .ancestors()
        .take(MAX_BIN_DIRECTORIES)
        .map(|ancestor| ancestor.join("node_modules").join(".bin").to_string_lossy().into_owned())
        .collect();

    if !path.is_empty() {
        entries.push(path.to_owned());
    }

    entries.join(":")
}

/// Whether the macOS Node runtime keeps `__CF_USER_TEXT_ENCODING` as it is: a value that starts with `0x`, this
/// user's id in hex and a colon. Any other value, and none, is replaced with one built from the user's settings, which
/// this binary does not read.
#[cfg(target_os = "macos")]
fn text_encoding_is_kept(value: Option<&str>) -> bool {
    // SAFETY: `getuid` cannot fail.
    let uid = unsafe { libc::getuid() };

    value
        .and_then(|value| value.strip_prefix("0x"))
        .and_then(|rest| rest.split_once(':'))
        .is_some_and(|(hex, _)| !hex.is_empty() && u32::from_str_radix(hex, 16) == Ok(uid))
}

/// The environment of the Node process this run stands for, as the Node CLI leaves it after its own startup, and as
/// every child it starts inherits it. `None` when it cannot be the one Node would hand over: a variable that is not
/// text, no `VIS_VERSION` to pass on, or (on macOS) a text encoding variable the Node runtime would rewrite.
pub(crate) fn node_environment(root: &Path) -> Option<HashMap<String, String>> {
    let mut environment = HashMap::new();

    for (name, value) in env::vars_os() {
        environment.insert(name.into_string().ok()?, value.into_string().ok()?);
    }

    // The launcher that names the hand-back status runs the Node CLI in its own process, which never had these; a
    // start without it hands a run to a Node started with this environment, these included (`leave_to_node`).
    if environment.get("VIS_HANDBACK_STATUS").is_some_and(|status| status.parse() == Ok(super::HANDBACK_STATUS)) {
        for name in LAUNCHER_ONLY {
            environment.remove(name);
        }
    }

    #[cfg(target_os = "macos")]
    if !text_encoding_is_kept(environment.get("__CF_USER_TEXT_ENCODING").map(String::as_str)) {
        return None;
    }

    environment.get("VIS_VERSION")?;
    environment.insert("CEREBRO_OUTPUT_LEVEL".to_owned(), DEFAULT_OUTPUT_LEVEL.to_owned());
    environment.insert("VIS_MONOREPO_ROOT".to_owned(), root.to_str()?.to_owned());

    Some(environment)
}

/// The whole environment of the child of a task that runs in `directory`, for a run started in `root` that grants
/// `slots` tasks at a time. `None` when it cannot be the one Node would hand over (see [`node_environment`]), or there
/// is no `PATH`.
pub(super) fn child_environment(root: &Path, directory: &Path, slots: usize) -> Option<HashMap<String, String>> {
    let mut environment = node_environment(root)?;
    let path = enhanced_path(directory, environment.get("PATH")?);
    let root = root.to_str()?.to_owned();

    environment.insert("INIT_CWD".to_owned(), root);
    environment.insert("VIS_TASK_SLOTS".to_owned(), slots.to_string());
    environment.insert("PATH".to_owned(), path);

    Some(environment)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_bin_directory_up_to_the_root_comes_first() {
        assert_eq!(
            enhanced_path(Path::new("/w/packages/p1"), "/usr/bin:/bin"),
            "/w/packages/p1/node_modules/.bin:/w/packages/node_modules/.bin:/w/node_modules/.bin:/node_modules/.bin:/usr/bin:/bin"
        );
        assert_eq!(enhanced_path(Path::new("/"), ""), "/node_modules/.bin");

        let deep: String = (0..80).map(|index| format!("/d{index}")).collect();
        let entries = enhanced_path(Path::new(&deep), "/bin");

        assert_eq!(entries.split(':').count(), MAX_BIN_DIRECTORIES + 1);
        assert!(entries.ends_with("/d16/node_modules/.bin:/bin"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_text_encoding_is_kept_only_for_this_user() {
        // SAFETY: `getuid` cannot fail.
        let uid = unsafe { libc::getuid() };

        assert!(text_encoding_is_kept(Some(&format!("0x{uid:X}:0x0:0x3"))));
        assert!(text_encoding_is_kept(Some(&format!("0x{uid:x}:anything"))));
        assert!(text_encoding_is_kept(Some(&format!("0x0{uid:X}:"))));
        assert!(!text_encoding_is_kept(Some(&format!("0x{uid:X}"))));
        assert!(!text_encoding_is_kept(Some(&format!("0x{:X}:0x0:0x3", uid + 1))));
        assert!(!text_encoding_is_kept(Some("garbage")));
        assert!(!text_encoding_is_kept(Some("")));
        assert!(!text_encoding_is_kept(None));
    }
}
