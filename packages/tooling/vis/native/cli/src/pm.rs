//! Native `vis pm <subcommand> [args...]` — package-manager utility passthrough
//! (cache, publish, audit, list, view, config, …).
//!
//! Matches the Node handler (src/commands/pm/handler.ts): detect the PM, map the
//! subcommand via `resolve_pm_command`, and exec it. `pm` defines no options, so
//! everything after the subcommand is forwarded to the PM (the Node handler was
//! fixed to do the same instead of dropping flags).
//!
//! Node does three things first that this path does not reproduce, so each of them hands the call to
//! Node before anything is printed: the cross-manager dispatch of `dispatchSubcommand`
//! (`src/pm/pm-subcommand-dispatch.ts`: `yarn npm publish`, the pnpm 11 removals, the subcommands a
//! manager lacks), a working directory that is not the workspace root (Node runs the manager there), and
//! the installer choice (`VIS_INSTALLER`, `aube` on `PATH`, a config pin, Corepack).

use std::env;
use std::ffi::OsString;
use std::path::Path;

use vis_core::detect::detect_package_manager;
use vis_core::resolve::resolve_pm_command;

use crate::error::{self, WrapperError};
use crate::pm_detect::{corepack_applies, installer_selected_by_environment};
use crate::pm_family::uses_global_option;
use crate::pm_run::run_resolved;
use crate::process::Kind;

const USAGE: &str = "No subcommand specified. Available: cache, publish, audit, list, view, config, whoami, login, logout, pack, owner, dist-tag, search, fund, ping, token, deprecate, rebuild, prune, plugin";

/// The subcommands `dispatchSubcommand` knows. For a manager that models them like the others it
/// answers `passthrough`, but which managers and versions that holds for is Node's to decide.
const DISPATCHED: [&str; 15] = [
    "audit", "config", "dist-tag", "login", "logout", "owner", "ping", "pkg", "plugin", "prune", "publish", "rebuild",
    "search", "token", "whoami",
];

/// Entry point. `args` is the full invocation including the leading `pm`, `raw_args` the same argv as
/// the OS gave it (what a hand-off to Node replays). Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    // `DEBUG` and `CEREBRO_*` make Node trace the command before it runs; this path prints none of that.
    if !crate::node_context::debug_output_is_default() {
        crate::process::delegate_because(
            "`DEBUG` or `CEREBRO_*` makes Node trace the command",
            crate::process::Kind::Parity,
            raw_args,
        );
    }

    error::finish(try_run(args, raw_args))
}

/// Why Node, not this path, must run the command, or `None` when this path does: the config needs Node (it is not a
/// literal, which is user JavaScript, or it sets something only Node handles), the subcommand is in Node's dispatch table,
/// the working directory is not the workspace root Node runs the manager in, or Node's installer choice may differ from
/// the lockfile detection used here.
fn left_to_node(args: &[String], subcommand: &str, cwd: &Path) -> Option<(&'static str, Kind)> {
    let config = crate::vis_config::read(cwd);

    if let Some(left) = config_left_to_node(&config) {
        return Some(left);
    }

    let config_decides_installer =
        config != crate::vis_config::ConfigState::Absent && crate::vis_config::native_backend_pin(&config).is_some();

    let parity = DISPATCHED.contains(&subcommand)
        || !crate::node_context::native_root_is_cwd(cwd, env::var_os("VIS_MONOREPO_ROOT").as_deref())
        || installer_selected_by_environment()
        || uses_global_option(args)
        || config_decides_installer
        || corepack_applies(cwd);

    parity.then_some(("a `pm` subcommand, directory or installer choice that Node decides", Kind::Parity))
}

/// The hand-over the config forces by itself: user JavaScript when Node has to evaluate it, a parity gap when it is a
/// literal with a setting only Node handles (a Node-only key, an `install` it must run).
fn config_left_to_node(config: &crate::vis_config::ConfigState) -> Option<(&'static str, Kind)> {
    if *config == crate::vis_config::ConfigState::Dynamic {
        return Some(("vis.config is not a literal, so Node evaluates it", Kind::Js));
    }

    crate::vis_config::requires_node(config).then_some((crate::process::reason::CONFIG_STATIC_NODE_ONLY, Kind::Parity))
}

/// Runs the subcommand and returns the exit status to adopt, or the failure to report.
fn try_run(args: &[String], raw_args: &[OsString]) -> Result<i32, WrapperError> {
    let cwd = env::current_dir().unwrap_or_else(|_| ".".into());

    // Node's config loader speaks before the command, a missing subcommand included.
    let Some(notice) = crate::pm_run::config_notice(&cwd, args) else {
        crate::process::delegate_because(
            "whether Node says it ignores the `vis.config` of this directory is not read here",
            Kind::Parity,
            raw_args,
        );
    };

    let Some(subcommand) = args.get(1).map(String::as_str) else {
        crate::pm_run::print_config_notice(notice);

        return Err(WrapperError::usage("pm", USAGE));
    };

    let extra = args[2..].to_vec();

    if let Some((reason, kind)) = left_to_node(args, subcommand, &cwd) {
        crate::process::delegate_because(reason, kind, raw_args);
    }

    crate::pm_run::print_config_notice(notice);

    let cwd = cwd.to_string_lossy().into_owned();
    let detected = detect_package_manager(&cwd, None);

    let resolved = resolve_pm_command(&detected.name, &detected.version.unwrap_or_default(), subcommand, extra)
        .map_err(|error| WrapperError::usage("pm", error.to_string()))?;

    run_resolved("pm", &resolved, Path::new(&cwd))
}

#[cfg(test)]
mod tests {
    use super::{config_left_to_node, DISPATCHED};
    use crate::process::{reason, Kind};
    use crate::vis_config::ConfigState;

    #[test]
    fn a_config_is_user_javascript_only_when_node_evaluates_it() {
        let literal = |value: serde_json::Value| ConfigState::Static(value);

        assert_eq!(
            config_left_to_node(&ConfigState::Dynamic),
            Some(("vis.config is not a literal, so Node evaluates it", Kind::Js))
        );
        // A Node-only key, or an `install` Node must run, names the config and is a parity gap, not a subcommand choice.
        for config in [
            serde_json::json!({ "security": {} }),
            serde_json::json!({ "runtime": "bun" }),
            serde_json::json!({ "install": { "corepack": true } }),
        ] {
            assert_eq!(
                config_left_to_node(&literal(config.clone())),
                Some((reason::CONFIG_STATIC_NODE_ONLY, Kind::Parity)),
                "{config}"
            );
        }

        assert_eq!(config_left_to_node(&ConfigState::Absent), None);
        assert_eq!(config_left_to_node(&literal(serde_json::json!({ "tasks": {} }))), None);
    }

    /// The subcommands handed to Node are the `case` labels of Node's dispatch table.
    #[test]
    fn the_dispatch_list_matches_the_table_node_reads() {
        let table = include_str!("../../../src/pm/pm-subcommand-dispatch.ts");
        let mut cases: Vec<&str> =
            table.lines().filter_map(|line| line.trim().strip_prefix("case \"")?.split('"').next()).collect();

        cases.sort_unstable();

        let mut listed = DISPATCHED.to_vec();

        listed.sort_unstable();

        assert_eq!(listed, cases);
    }
}
