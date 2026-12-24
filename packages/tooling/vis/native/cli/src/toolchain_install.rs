//! `vis toolchain install [--dry-run]`: install what the workspace pins and the machine does not have (`executeInstall` in
//! `src/commands/toolchain/handler.ts`). Every pin whose tool is missing or at another version goes to the manager that serves it
//! (the rows of `status`), once per tool with an explicit version (`proto install`, `mise install`, `volta install`, `asdf install`,
//! `fnm install`, `corepack prepare --activate`), which this starts; pins of `pnpm` and `yarn` that pnpm or yarn activates
//! themselves need nothing. With `--dry-run` the commands are printed and nothing runs. This command writes no file itself.
//!
//! Nothing is downloaded by this command: whatever a manager downloads is the manager's. A manager is started by name from `PATH`
//! in the workspace root with this process's streams and the environment of the Node CLI (see [`Session::start`]).
//!
//! The run is worked out before anything is printed, started or written, and goes to Node, before it does any of that, whenever
//! one of these holds:
//!
//! - the arguments are anything but `--dry-run` once;
//! - the pins are not the ones `status` reads (see [`crate::toolchain_status`]), the run is not in the context of the other
//!   `toolchain` commands, the output is coloured, or a line may not fit pail's layout;
//! - a manager is an executable file with neither a `#!` line nor a binary header, which both sides may start differently;
//! - a pin of `pnpm` or `yarn` goes to `self-activate` without being a `packageManager` pin (only a config that prefers
//!   `self-activate` does that, which is Node's already): Node then writes `package.json` itself, which only it does.
//!
//! Every manager found is asked for `--version` first, as Node does (a read-only query that Node repeats after a hand-over).

use std::env;
use std::ffi::OsString;
use std::path::PathBuf;

use crate::pail::{Layout, Level};
use crate::process::{delegate_because, Kind};
use crate::toolchain_cmd::{context, layout, Context, MANAGERS};
use crate::toolchain_run::{all_fit, install_invocation, starts_the_same, Session};
use crate::toolchain_status::{probe_managers, read_state, Row, Source};
use crate::toolchain_write::{self, Read};

/// One step of a manager's group.
enum Step {
    Say(Level, String),
    /// Something ran or was written: `ranAnything`.
    Ran,
    /// The group failed with status 1, and the run goes on.
    Fail,
    /// A manager is started; a non-zero status ends the group.
    Start {
        bin: &'static str,
        args: Vec<String>,
    },
}

/// The steps of each manager, in the order Node walks them.
struct Plan {
    groups: Vec<Vec<Step>>,
    messages: Vec<(Level, String)>,
}

fn flag(args: &[String]) -> Option<bool> {
    match args.get(2..)? {
        [] => Some(false),
        [word] if word == "--dry-run" => Some(true),
        _ => None,
    }
}

/// The rows grouped by the manager they go to, in the order of the first row of each (`groupByManager`).
fn group<'a>(rows: &[&'a Row]) -> Vec<(&'static str, Vec<&'a Row>)> {
    let mut groups: Vec<(&'static str, Vec<&'a Row>)> = Vec::new();

    for row in rows {
        match groups.iter_mut().find(|(name, _)| *name == row.manager.name) {
            Some((_, bucket)) => bucket.push(row),
            None => groups.push((row.manager.name, vec![row])),
        }
    }

    groups
}

/// The plan of `vis toolchain install`, or `None` when Node must answer.
#[allow(clippy::too_many_lines)]
fn plan(args: &[String]) -> Option<(Layout, PathBuf, Plan)> {
    let dry_run = flag(args)?;
    let Context { root, preferred, has_tools } = context(&env::current_dir().ok()?)?;

    if has_tools {
        return None;
    }

    let layout = layout(args)?;

    if layout.colour {
        return None;
    }

    let manifest = match toolchain_write::read(&root)? {
        Read::Missing => None,
        Read::Found(manifest) => Some(manifest),
    };
    let state = read_state(&root, manifest.as_ref(), preferred.as_deref())?;
    let mismatches: Vec<&Row> = state.rows.iter().filter(|row| !row.matches).collect();
    let say = |level, message: &str| Step::Say(level, message.to_owned());
    let mut plan = Plan { groups: Vec::new(), messages: Vec::new() };

    if mismatches.is_empty() {
        plan.groups.push(vec![say(Level::Success, "Everything already matches \u{2014} nothing to install.")]);
    } else if state.detected.is_empty()
        && mismatches.iter().any(|row| !matches!(row.manager.name, "self-activate" | "none"))
    {
        plan.groups.push(vec![
            say(Level::Error, &format!("No version manager detected. Install one of: {}.", MANAGERS.join(", "))),
            Step::Fail,
        ]);
    } else {
        for (name, rows) in group(&mismatches) {
            let mut steps = Vec::new();

            if name == "self-activate" {
                for row in rows {
                    let (tool, version) = (row.pin.tool, row.pin.version.as_str());

                    if row.pin.source == Source::PackageManager {
                        steps.push(say(
                            Level::Info,
                            &format!("$ ({tool} will self-activate from the package.json pin on next invocation)"),
                        ));
                    } else {
                        // The pin is not the one pnpm or yarn activates from: Node writes `packageManager` for it.
                        return None;
                    }

                    steps.push(say(Level::Notice, &format!("  {tool} {version} \u{2014} no install needed")));
                }
            } else if name == "none" {
                for row in rows {
                    steps.push(say(
                        Level::Warning,
                        &format!(
                            "Cannot install {} {} \u{2014} no manager can handle it.",
                            row.pin.tool, row.pin.version
                        ),
                    ));
                }

                steps.push(Step::Fail);
            } else if !state.detected.iter().any(|manager| manager.name == name && manager.installed) {
                steps.push(say(Level::Error, &format!("{name} is referenced but not on PATH \u{2014} install it first, then rerun `vis toolchain install`.")));
                steps.push(Step::Fail);
            } else {
                for row in rows {
                    let Some(invocation) = install_invocation(name, row.pin.tool, &row.pin.version) else { continue };

                    if invocation.bin == "nvm" && invocation.args.is_empty() {
                        steps.push(say(Level::Error, "nvm is a shell function \u{2014} run `nvm install` in your shell, then rerun `vis toolchain install`."));

                        if let Some(hint) = invocation.hint {
                            steps.push(say(Level::Notice, &format!("  {hint}")));
                        }

                        steps.push(Step::Fail);

                        continue;
                    }

                    steps.push(say(Level::Info, &format!("$ {} {}", invocation.bin, invocation.args.join(" "))));

                    if let Some(hint) = invocation.hint {
                        steps.push(say(Level::Notice, &format!("  {hint}")));
                    }

                    if dry_run {
                        steps.push(Step::Ran);

                        continue;
                    }

                    if !starts_the_same(invocation.bin, &root) {
                        return None;
                    }

                    steps.push(Step::Start { bin: invocation.bin, args: invocation.args });
                }
            }

            plan.groups.push(steps);
        }
    }

    plan.messages.push((Level::Success, "Toolchain installed.".to_owned()));

    for steps in &plan.groups {
        for step in steps {
            if let Step::Say(level, message) = step {
                plan.messages.push((*level, message.clone()));
            }
        }
    }

    if !all_fit(layout, &plan.messages) {
        return None;
    }

    // Node asks every manager it finds for its version before it does anything else; here it is the last check, so that a run
    // that goes to Node has started nothing but read-only queries (the managers are asked after the pinned tools, which no
    // output shows).
    probe_managers(&state.detected)?;

    Some((layout, root, plan))
}

/// Answers `vis toolchain install` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let Some((layout, root, plan)) = plan(args) else {
        delegate_because("a `toolchain install` shape the binary does not answer", Kind::Parity, raw_args)
    };
    let mut session = Session::new(layout, "toolchain install");
    let (mut exit_code, mut ran) = (0, false);

    for steps in plan.groups {
        for step in steps {
            match step {
                Step::Say(level, message) => session.say(level, &message),
                Step::Ran => ran = true,
                Step::Fail => exit_code = 1,
                Step::Start { bin, args } => {
                    ran = true;

                    let status = session.start(bin, &args, &root);

                    if status != 0 {
                        exit_code = status;

                        break;
                    }
                }
            }
        }
    }

    // The "nothing to install" line is a group of its own and ends the run like any other.
    if exit_code == 0 && ran {
        session.say(Level::Success, "Toolchain installed.");
    }

    session.end(exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_single_dry_run_flag_is_read() {
        let words = |rest: &[&str]| {
            ["toolchain", "install"].iter().chain(rest).map(|word| (*word).to_owned()).collect::<Vec<_>>()
        };

        assert_eq!(flag(&words(&[])), Some(false));
        assert_eq!(flag(&words(&["--dry-run"])), Some(true));

        for rejected in [&["--dry-run", "--dry-run"][..], &["--dry-run=true"], &["x"], &["--json"], &["-n"]] {
            assert_eq!(flag(&words(rejected)), None, "{rejected:?}");
        }
    }

    #[test]
    fn pins_are_grouped_by_the_first_row_of_a_manager() {
        use crate::toolchain_status::{Pin, Resolved};

        let row = |tool: &'static str, manager: &'static str| Row {
            pin: Pin { tool, version: "1".to_owned(), source: Source::Engines },
            actual: None,
            manager: Resolved { name: manager, installed: true, note: None },
            matches: false,
        };
        let rows = [row("node", "fnm"), row("pnpm", "volta"), row("npm", "fnm")];
        let refs: Vec<&Row> = rows.iter().collect();
        let groups = group(&refs);

        assert_eq!(
            groups.iter().map(|(name, rows)| (*name, rows.len())).collect::<Vec<_>>(),
            [("fnm", 2), ("volta", 1)]
        );
    }
}
