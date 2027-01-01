//! What Node prints after a command, printed by the binary: an upgrade notice, a tip, the sponsor line and the MCP promo,
//! in that order, with the state files that rate-limit them (`~/.vis/state`), written so that both CLIs read them.
//!
//! The step is a plan and then its execution. The plan reads the state files and the environment and decides all four
//! notices and every write, touching nothing; when any of it is something this code does not reproduce (a state file
//! that is not the shape Node writes, a version it cannot compare, an AI CLI config it cannot read, a proxy the registry
//! query would have to go through), the plan is [`Plan::NeedsNode`] and the caller hands the whole step to the Node CLI's
//! internal entry, which prints nothing natively before it. Otherwise the execution prints each notice, writes its file,
//! and last starts the refresh of the upgrade cache (see [`upgrade`]), which does not delay the prompt.
//!
//! The byte-for-byte match with Node is held by `tests/run_notices_pty.rs`, which runs both on a pty.

mod promo;
mod semver;
mod state;
mod style;
mod tips;
pub(super) mod upgrade;

use std::env;
use std::io::{IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// The arguments of a `run` that the notices look at, and the opt-outs the literal config holds.
pub(super) struct Run<'a> {
    /// `process.argv.slice(2)` of the Node run: `run <target>`.
    pub args: &'a [String],
    pub sponsor_off: bool,
    pub mcp_promote_off: bool,
    pub success: bool,
}

/// One notice: its text for standard error, and the state file it rewrites after it is printed.
pub(super) struct Notice {
    text: String,
    file: Option<(&'static str, String)>,
}

/// What the step will do.
pub(super) enum Plan {
    /// Print these notices and write their files, then start the refresh of the upgrade cache when `refresh`. Empty when
    /// nothing is due (which is most runs).
    Native { notices: Vec<Notice>, directory: PathBuf, refresh: bool },
    /// Node runs the step.
    NeedsNode,
}

/// Where Node keeps the rate-limit files: `~/.vis/state`, with `os.homedir()` taken from `HOME`. `None` for no or an empty
/// `HOME` (Node would ask the password database, which is not looked at here).
pub(super) fn state_dir() -> Option<PathBuf> {
    Some(home()?.join(".vis").join("state"))
}

fn home() -> Option<PathBuf> {
    env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from)
}

pub(super) fn now_ms() -> Option<i64> {
    i64::try_from(SystemTime::now().duration_since(UNIX_EPOCH).ok()?.as_millis()).ok()
}

/// `is-in-ci`: `CI` or `CONTINUOUS_INTEGRATION` is set, to anything but `0` and `false` (an empty value counts).
fn in_ci() -> bool {
    ["CI", "CONTINUOUS_INTEGRATION"]
        .iter()
        .any(|name| env::var_os(name).is_some_and(|value| value != "0" && value != "false"))
}

fn is_one(name: &str) -> bool {
    env::var_os(name).is_some_and(|value| value == "1")
}

/// Decides the step. `VIS_CLI_TEST` is not looked at here (the caller has: it is Node's "print no notice" switch).
pub(super) fn plan(run: &Run<'_>) -> Plan {
    // Every notice is for a person at a terminal, outside CI.
    if in_ci() || !std::io::stderr().is_terminal() {
        return Plan::Native { notices: Vec::new(), directory: PathBuf::new(), refresh: false };
    }

    let (Some(directory), Some(home), Some(now), Ok(root)) = (state_dir(), home(), now_ms(), env::current_dir()) else {
        return Plan::NeedsNode;
    };
    let command = run.args.first().map_or("", String::as_str);
    let quiet_flags = run.args.iter().any(|argument| matches!(argument.as_str(), "--silent" | "-s" | "--json"));
    let mut notices = Vec::new();
    let mut refresh = false;

    // 1. The upgrade notice.
    if !is_one("VIS_NO_UPDATE_CHECK") && !quiet_flags {
        let version = env::var("VIS_VERSION").ok().filter(|version| !version.is_empty());
        let inputs = upgrade::Inputs {
            now,
            version: version.as_deref(),
            // `NODE_USE_SYSTEM_CA` makes Node trust the operating system's roots, which the refresh's client does not.
            network_is_plain: crate::http::node_fetch::network_environment_is_plain()
                && env::var_os("NODE_USE_SYSTEM_CA").is_none(),
            ascii_arrow: env::var("TERM").is_ok_and(|term| term == "linux"),
        };

        match upgrade::decide(&directory, &inputs) {
            upgrade::Decision::Quiet => {}
            upgrade::Decision::Act { notice, refresh: due } => {
                refresh = due;

                if let Some((text, file)) = notice {
                    notices.push(Notice { text, file: Some(("upgrade-check.json", file)) });
                }
            }
            upgrade::Decision::NeedsNode => return Plan::NeedsNode,
        }
    }

    // 2. A tip.
    let facts = tips::Facts {
        args: run.args,
        command,
        has_dockerfile: root.join("Dockerfile").exists(),
        has_dockerignore: root.join(".dockerignore").exists(),
        has_vercel_config: root.join("vercel.json").exists() || root.join(".vercel").exists(),
        // A workspace the binary answers has a config.
        has_vis_config: true,
        success: run.success,
    };
    let mut draws = tips::Draws::from_environment(env::var("VIS_PARITY_RANDOM").ok().as_deref());

    match tips::decide(&directory, &facts, now, &mut draws) {
        tips::Decision::Quiet => {}
        tips::Decision::Show { text, file } => notices.push(Notice { text, file: Some(("tips.json", file)) }),
        tips::Decision::NeedsNode => return Plan::NeedsNode,
    }

    // 3. The sponsor line, and 4. the MCP promo: after a successful run, unless switched off.
    if run.success && !is_one("VIS_NO_SPONSOR") && !run.sponsor_off {
        match promo::sponsor(&directory, now) {
            promo::Decision::Quiet => {}
            promo::Decision::Show { text, file } => notices.push(Notice { text, file: Some(("sponsor.json", file)) }),
            promo::Decision::NeedsNode => return Plan::NeedsNode,
        }
    }

    if run.success && !is_one("VIS_NO_MCP_PROMOTE") && !run.mcp_promote_off && !quiet_flags && !mcp_excludes(command) {
        match promo::mcp(&directory, &home, now) {
            promo::Decision::Quiet => {}
            promo::Decision::Show { text, file } => {
                notices.push(Notice { text, file: Some(("mcp-promote.json", file)) })
            }
            promo::Decision::NeedsNode => return Plan::NeedsNode,
        }
    }

    Plan::Native { notices, directory, refresh }
}

/// `EXCLUDED_COMMANDS` of `src/util/mcp-promote.ts`: commands where a nudge is noise.
fn mcp_excludes(command: &str) -> bool {
    matches!(command, "--help" | "--version" | "-h" | "-V" | "ai" | "help" | "implode" | "mcp")
}

/// Prints and writes what the plan says, in Node's order, and stops before the next notice when `interrupted` says a
/// signal arrived. The refresh of the upgrade cache starts last, and not at all after a signal.
pub(super) fn execute(notices: Vec<Notice>, directory: &Path, refresh: bool, interrupted: &dyn Fn() -> bool) {
    let mut stderr = std::io::stderr();

    for notice in notices {
        if interrupted() {
            return;
        }

        // One write per notice, as Node's `process.stderr.write` is; a failed one (a terminal that went away) is not an error.
        let _ = stderr.write_all(notice.text.as_bytes());
        let _ = stderr.flush();

        if let Some((name, text)) = &notice.file {
            state::write(directory, name, text);
        }
    }

    if refresh && !interrupted() {
        upgrade::refresh();
    }
}

/// A fresh directory under the temporary one, for the tests of the modules.
#[cfg(test)]
pub(super) fn scratch(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("vis-notices-{}-{name}", std::process::id()));

    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    dir
}
