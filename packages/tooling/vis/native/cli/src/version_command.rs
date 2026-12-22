//! `vis version`, and its aliases `v` and `V` — the native fast path.
//!
//! The Node CLI has no handler of its own for it: it is cerebro's built-in command, which logs the package version
//! (`VIS_VERSION`, else the `package.json` of the install) at info level. Outside the colour and level settings the gate
//! below rules out that is the version and a newline on stdout, nothing on stderr, exit status 0.
//!
//! `vis --version` and `-V` are not this command: the binary answers them without a gate ([`crate::route::Dispatch`]),
//! because cerebro prints them before any plugin runs, where `version` goes through the config loader, the upgrade check
//! and the tips like every command. So `version` answers in the context the read-only commands answer in (a unix CI run
//! off a terminal at the root of a pnpm workspace with no `vis.config`, none of the settings that change what Node prints)
//! and goes to Node, before it prints anything, in every other one, and for any argument after the word: Node rejects
//! `vis version extra` as an unknown argument.

use std::ffi::OsString;
use std::process::exit;

use crate::node_context::context_decline;
use crate::node_contract;
use crate::output::write_stdout;
use crate::process::{delegate_because, Kind};

/// The text Node prints, or why Node has to answer.
fn answer(args: &[String]) -> Result<String, &'static str> {
    if args.len() != 1 {
        return Err("a `version` shape with arguments");
    }

    if let Some(reason) = context_decline() {
        return Err(reason);
    }

    Ok(format!("{}\n", node_contract::version()))
}

pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args) {
        Ok(text) => {
            write_stdout("version", "the version", text);

            exit(0)
        }
        Err(reason) => delegate_because(reason, Kind::Parity, raw_args),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_argument_after_the_word_is_nodes() {
        for words in [&["version", "extra"][..], &["v", "-x"], &["V", "--json"], &["version", "--help"]] {
            let args: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();

            assert_eq!(answer(&args), Err("a `version` shape with arguments"), "{words:?}");
        }
    }
}
