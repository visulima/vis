//! What `vis toolchain use` shares with the other commands that start a manager: the commands of the managers they start, and the session that
//! prints the pail lines in order with the output of the manager they run in between.
//!
//! A manager is started the way `runInvocation` does: `spawnSync(bin, args, { cwd, stdio: "inherit" })`, so the manager writes to
//! the same streams as the command and the exit status is its own (`1` for a signal or a start that failed). What was printed
//! before a manager starts is flushed first, so the two streams read in the order Node gives them.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::output::{write_streams, Output};
use crate::pail::{Layout, Level};
use crate::toolchain::resolve_command;
use crate::toolchain_cmd::starts_alike;

/// `UseInvocation`: what `use` runs, and the file it says it changes.
pub(crate) struct UseInvocation {
    pub(crate) bin: &'static str,
    pub(crate) args: Vec<String>,
    /// `configChange`: the file and the hint printed beside it.
    pub(crate) change: Option<(&'static str, String)>,
}

/// `buildUseInvocation` for a manager that is not `self-activate`: what pins `tool@version` with it, or `None` when it cannot.
pub(crate) fn use_invocation(manager: &str, tool: &str, version: &str) -> Option<UseInvocation> {
    let spec = format!("{tool}@{version}");
    let pins = |file: &'static str| Some((file, format!("Pins {tool} {version}")));
    let owned = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();

    match manager {
        "asdf" => {
            Some(UseInvocation { bin: "asdf", args: owned(&["local", tool, version]), change: pins(".tool-versions") })
        }
        "corepack" if matches!(tool, "npm" | "pnpm" | "yarn") => Some(UseInvocation {
            bin: "corepack",
            args: owned(&["use", &spec]),
            change: Some(("package.json", format!("Writes packageManager: \"{spec}\""))),
        }),
        "fnm" if tool == "node" => Some(UseInvocation { bin: "fnm", args: owned(&["use", version]), change: None }),
        "mise" => Some(UseInvocation { bin: "mise", args: owned(&["use", "--", &spec]), change: pins(".mise.toml") }),
        "nvm" if tool == "node" => Some(UseInvocation {
            bin: "nvm",
            args: Vec::new(),
            change: Some((".nvmrc", "Write version to .nvmrc manually (nvm doesn't persist).".to_owned())),
        }),
        "proto" => {
            Some(UseInvocation { bin: "proto", args: owned(&["pin", tool, version]), change: pins(".prototools") })
        }
        "volta" => Some(UseInvocation {
            bin: "volta",
            args: owned(&["pin", &spec]),
            change: Some(("package.json", format!("Writes volta.{tool}"))),
        }),
        _ => None,
    }
}

/// Whether the binary a manager name resolves to is one both sides start the same way (see [`starts_alike`]); a name that
/// resolves to nothing fails to start for both. The manager starts in the workspace root, so a relative `PATH` entry (or an
/// empty one, the working directory) names a binary of the root, which is looked at only when the run is in the root itself.
pub(crate) fn starts_the_same(bin: &str, root: &Path) -> bool {
    let relative = std::env::var("PATH").is_ok_and(|path| path.split(':').any(|entry| !entry.starts_with('/')));

    if relative && std::env::current_dir().ok().as_deref() != Some(root) {
        return false;
    }

    resolve_command(bin).is_none_or(|path| starts_alike(&path))
}

/// Whether every message is one pail prints in this layout, so that nothing has to be given up once a manager has run.
pub(crate) fn all_fit(layout: Layout, messages: &[(Level, String)]) -> bool {
    messages.iter().all(|(level, message)| layout.block_report(*level, message).is_some())
}

/// The lines a run prints, and the managers it starts between them.
pub(crate) struct Session {
    layout: Layout,
    command: &'static str,
    output: Output,
}

impl Session {
    pub(crate) fn new(layout: Layout, command: &'static str) -> Self {
        Self { layout, command, output: Output::default() }
    }

    /// Adds one pail line, which [`all_fit`] has checked.
    pub(crate) fn say(&mut self, level: Level, message: &str) {
        let block = self.layout.block_report(level, message).unwrap_or_default();

        if level.to_stderr() {
            self.output.stderr.push_str(&block);
        } else {
            self.output.stdout.push_str(&block);
        }
    }

    /// Writes what is pending to both streams.
    pub(crate) fn flush(&mut self) {
        write_streams(self.command, &self.output.stdout, &self.output.stderr);
        self.output.stdout.clear();
        self.output.stderr.clear();
    }

    /// Starts a manager in the workspace root `cwd` with the streams of this process and returns its exit status. The environment
    /// is Node's: what the process inherited plus what the Node CLI adds at startup, the root it found and cerebro's default output
    /// level (the variables of the launcher stay, as for every native command that runs a child).
    pub(crate) fn start(&mut self, bin: &str, args: &[String], cwd: &Path) -> i32 {
        self.flush();

        Command::new(bin)
            .args(args)
            .current_dir(cwd)
            .env("CEREBRO_OUTPUT_LEVEL", "32")
            .env("VIS_MONOREPO_ROOT", cwd)
            .status()
            .map_or(1, |status| status.code().unwrap_or(1))
    }

    /// Writes what is pending and ends the run with `code`.
    pub(crate) fn end(mut self, code: i32) -> ! {
        self.output.exit_code = code;
        self.output.emit(self.command)
    }
}

/// `join(workspaceRoot, name)` as Node prints it.
pub(crate) fn printed_join(root: &Path, name: &str) -> Option<(PathBuf, String)> {
    let path = root.join(name);
    let text = crate::node_context::printed_path(&path)?;

    crate::text::is_ascii_graphic(&text).then_some((path, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_manager_pins_the_way_it_does() {
        let pin = |manager: &str, tool: &str| {
            use_invocation(manager, tool, "22.1.0")
                .map(|run| (run.bin, run.args.join(" "), run.change.map(|(file, _)| file)))
        };

        assert_eq!(pin("proto", "node"), Some(("proto", "pin node 22.1.0".to_owned(), Some(".prototools"))));
        assert_eq!(pin("mise", "rust"), Some(("mise", "use -- rust@22.1.0".to_owned(), Some(".mise.toml"))));
        assert_eq!(pin("volta", "pnpm"), Some(("volta", "pin pnpm@22.1.0".to_owned(), Some("package.json"))));
        assert_eq!(pin("asdf", "go"), Some(("asdf", "local go 22.1.0".to_owned(), Some(".tool-versions"))));
        assert_eq!(pin("fnm", "node"), Some(("fnm", "use 22.1.0".to_owned(), None)));
        assert_eq!(pin("nvm", "node"), Some(("nvm", String::new(), Some(".nvmrc"))));
        assert_eq!(pin("corepack", "yarn"), Some(("corepack", "use yarn@22.1.0".to_owned(), Some("package.json"))));
        assert_eq!(pin("corepack", "node"), None);
        assert_eq!(pin("fnm", "npm"), None);
        assert_eq!(pin("nvm", "pnpm"), None);
        assert_eq!(pin("none", "node"), None);
    }
}
