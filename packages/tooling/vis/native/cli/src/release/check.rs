//! `vis release check` without `--strict`: the native port of `src/commands/release/check/handler.ts` for the shape that only
//! counts change files. Node builds the read-only context (`readOnly: true`, and unlike `status` without `skipRegistryLookup`),
//! reads the change files and prints one logger line (plain text, see [`super::console`]): `N change file(s) present. ✓` on
//! stdout, or the warning `No change files present. PR will not produce a release.` on stderr. The exit status is 0 either way.
//!
//! Without `skipRegistryLookup` Node also runs the configured current-version resolver and the npm OIDC gate of `buildContext`,
//! so the shape is answered only where neither can do anything:
//!
//! - every `release` key of class 2 holds its inert value in this shape, including `currentVersionResolver` (absent or `disk`),
//!   `detectCatalogChanges` (false) and `publish` (absent or empty), by [`super::config::check_keys`] with
//!   `skip_registry_lookup: false`; a per-package resolver lives in `vis-release`, which the context hands over beyond `managed`;
//! - none of `ACTIONS_ID_TOKEN_REQUEST_URL` and `NPM_ID_TOKEN` is set, whatever its value: `npmUsesOidc` is true only when one of
//!   them is non-empty (`NPM_TOKEN` alone never makes it true), and Node then runs `npm --version` and may fail the run. Handing
//!   over on the presence of either variable is wider than needed and cannot be wrong.
//!
//! Hand-overs before any output: `--strict` (git diff and globs), `--print-config[=…]`, `--hook`, an unknown, repeated or
//! value-less flag, a positional word, and every input [`super::context`] declines.

use std::env;
use std::ffi::OsString;

use super::config::Shape;
use super::console;
use super::context::{self, Request};
use crate::output::write_streams_after_notice;

/// The environment variables that can make `npmUsesOidc` true (`src/release/core/version-actions/auth.ts`).
const OIDC_VARIABLES: [&str; 2] = ["ACTIONS_ID_TOKEN_REQUEST_URL", "NPM_ID_TOKEN"];

/// Whether the only flag is `--no-fail` (at most once), which does not change a non-strict run: its exit status is 0 either way.
fn parse(args: &[String]) -> Option<()> {
    // A lossy argv conversion turns invalid UTF-8 into U+FFFD. Node would see the raw bytes.
    if args.iter().any(|argument| argument.contains('\u{FFFD}')) {
        return None;
    }

    match args.get(2..)? {
        [] => Some(()),
        [flag] if flag == "--no-fail" => Some(()),
        _ => None,
    }
}

/// Whether the OIDC gate of `buildContext` may apply: one of the variables that can make `npmUsesOidc` true is set.
pub(super) fn oidc_may_apply() -> bool {
    OIDC_VARIABLES.iter().any(|name| env::var_os(name).is_some())
}

/// The lines of one run: `(stderr, stdout)` without the unstable notice.
fn lines(change_files: usize) -> Result<(String, String), String> {
    if change_files == 0 {
        Ok((console::line("No change files present. PR will not produce a release.")?, String::new()))
    } else {
        Ok((String::new(), console::line(&format!("{change_files} change file(s) present. \u{2713}"))?))
    }
}

/// The answer as `(notice, stderr, stdout)`, or the reason Node has to give it.
fn answer(args: &[String]) -> Result<(String, String, String), String> {
    parse(args).ok_or("flags this port does not take")?;

    if oidc_may_apply() {
        return Err("an OIDC variable that may make `buildContext` run the npm gate".to_owned());
    }

    let root = context::quiet_workspace_root()?;
    // `check` does not pass `skipRegistryLookup`: the resolver of the release block runs, so class 2 keys must be inert for it.
    let request = Request {
        channel: None,
        shape: Shape { skip_registry_lookup: false, strict: false, reads_changelog: false },
        wants_branch: false,
    };
    let context = context::build(&root, &request).map_err(|decline| decline.code())?;
    let (stderr, stdout) = lines(context.change_file_count)?;

    Ok((context::unstable_notice(context.settings.acknowledge_unstable).to_owned(), stderr, stdout))
}

/// Answer `vis release check` (not `--strict`) natively, or delegate to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args) {
        Ok((notice, stderr, stdout)) => {
            write_streams_after_notice("release check", &notice, &stdout, &stderr);

            std::process::exit(0)
        }
        Err(reason) => crate::process::delegate_because(&reason, crate::process::Kind::of(&reason), raw_args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn only_a_single_no_fail_is_taken() {
        assert!(parse(&words("release check")).is_some());
        assert!(parse(&words("release check --no-fail")).is_some());

        for declined in [
            "--strict",
            "--no-fail --strict",
            "--no-fail --no-fail",
            "--print-config",
            "--print-config=debug",
            "--hook pre-commit",
            "--hook=pre-push",
            "--fail",
            "--bogus",
            "extra",
        ] {
            assert!(parse(&words(&format!("release check {declined}"))).is_none(), "{declined}");
        }

        assert!(parse(&words("release check \u{FFFD}")).is_none());
    }

    #[test]
    fn a_change_file_count_prints_on_stdout_and_none_warns_on_stderr() {
        assert_eq!(lines(3).unwrap(), (String::new(), "3 change file(s) present. \u{2713}\n".to_owned()));
        assert_eq!(
            lines(0).unwrap(),
            ("No change files present. PR will not produce a release.\n".to_owned(), String::new())
        );
    }
}
