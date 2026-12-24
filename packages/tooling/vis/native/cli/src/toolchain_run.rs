//! What `vis toolchain use` and `vis toolchain install` share: the commands of the managers they start, and the session that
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

/// `InstallInvocation`: what `install` runs for one pin, with the hint printed under it.
pub(crate) struct InstallInvocation {
    pub(crate) bin: &'static str,
    pub(crate) args: Vec<String>,
    pub(crate) hint: Option<&'static str>,
}

/// `buildInstallInvocation` with a pin, for a manager that is not `self-activate`: `None` when the manager cannot install the tool.
pub(crate) fn install_invocation(manager: &str, tool: &str, version: &str) -> Option<InstallInvocation> {
    let spec = format!("{tool}@{version}");
    let owned = |words: &[&str]| words.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>();
    let plain = |bin, args| Some(InstallInvocation { bin, args, hint: None });

    match manager {
        "asdf" => plain("asdf", owned(&["install", tool, version])),
        "corepack" => plain("corepack", owned(&["prepare", &spec, "--activate"])),
        "fnm" if tool == "node" => plain("fnm", owned(&["install", version])),
        "mise" => plain("mise", owned(&["install", &spec])),
        "nvm" => Some(InstallInvocation {
            bin: "nvm",
            args: Vec::new(),
            hint: Some("nvm is a shell function \u{2014} run `nvm install` / `nvm use` from your shell"),
        }),
        "proto" => plain("proto", owned(&["install", tool, version])),
        "volta" => plain("volta", owned(&["install", &spec])),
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

/// The lines a run prints, and the managers it starts between them. Lines go out in the order they were said even when both streams
/// end in one place (`2>&1`): what is pending is written whenever the next line is for the other stream.
pub(crate) struct Session {
    layout: Layout,
    command: &'static str,
    output: Output,
    /// Which stream the pending text is for (`true` for stderr), when there is any.
    pending: Option<bool>,
}

impl Session {
    pub(crate) fn new(layout: Layout, command: &'static str) -> Self {
        Self { layout, command, output: Output::default(), pending: None }
    }

    /// Adds one pail line, which [`all_fit`] has checked.
    pub(crate) fn say(&mut self, level: Level, message: &str) {
        let block = self.layout.block_report(level, message).unwrap_or_default();

        if self.pending.is_some_and(|stderr| stderr != level.to_stderr()) {
            self.flush();
        }

        self.pending = Some(level.to_stderr());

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
        self.pending = None;
    }

    /// Starts a manager in the workspace root `cwd` with the streams of this process and returns its exit status. The environment
    /// is Node's: what the process inherited plus what the Node CLI adds at startup, the root it found and cerebro's default output
    /// level (the variables of the launcher stay, as for every native command that runs a child).
    pub(crate) fn start(&mut self, bin: &str, args: &[String], cwd: &Path) -> i32 {
        self.flush();

        let mut command = Command::new(bin);

        command.args(args).current_dir(cwd).env("CEREBRO_OUTPUT_LEVEL", "32").env("VIS_MONOREPO_ROOT", cwd);

        // libuv starts a child with every signal handler at its default and nothing blocked, so a signal this process ignores (a
        // run started by `nohup` or from a script) is not ignored by the manager; `exec` would keep it.
        #[cfg(unix)]
        // SAFETY: the closure runs between `fork` and `exec` and only calls `signal` and `sigprocmask`, which are async-signal-safe.
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut command, || {
                for number in 1..32 {
                    if number != libc::SIGKILL && number != libc::SIGSTOP {
                        libc::signal(number, libc::SIG_DFL);
                    }
                }

                let mut set: libc::sigset_t = std::mem::zeroed();

                libc::sigemptyset(&mut set);
                libc::sigprocmask(libc::SIG_SETMASK, &set, std::ptr::null_mut());

                Ok(())
            });
        }

        command.status().map_or(1, |status| status.code().unwrap_or(1))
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

    #[test]
    fn each_manager_installs_the_way_it_does() {
        let install = |manager: &str, tool: &str| {
            install_invocation(manager, tool, "22.1.0").map(|run| (run.bin, run.args.join(" ")))
        };

        assert_eq!(install("proto", "node"), Some(("proto", "install node 22.1.0".to_owned())));
        assert_eq!(install("mise", "node"), Some(("mise", "install node@22.1.0".to_owned())));
        assert_eq!(install("asdf", "ruby"), Some(("asdf", "install ruby 22.1.0".to_owned())));
        assert_eq!(install("volta", "yarn"), Some(("volta", "install yarn@22.1.0".to_owned())));
        assert_eq!(install("corepack", "pnpm"), Some(("corepack", "prepare pnpm@22.1.0 --activate".to_owned())));
        assert_eq!(install("fnm", "node"), Some(("fnm", "install 22.1.0".to_owned())));
        assert_eq!(install("fnm", "npm"), None);
        assert_eq!(install("nvm", "node"), Some(("nvm", String::new())));
        assert_eq!(install("none", "node"), None);
    }
}
