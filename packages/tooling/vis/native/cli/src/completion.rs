//! `vis completion` — the native fast path.
//!
//! The Node handler (`src/commands/completion/completion-command.ts`) takes a shell from `--shell`, from a positional
//! (cerebro makes `shell` the default option) or from the environment, and prints the script `@bomb.sh/tab` generates
//! for it. The generated scripts call back into the bare `vis` and hold nothing else of the machine, so the four of them
//! are embedded as they are: byte for byte what `tab.setup("vis", "vis", shell)` writes (the test
//! `the_embedded_scripts_are_what_tab_prints` in `__tests__/native/completion-parity.test.ts` compares them with the
//! installed package, so an upgrade of it fails there instead of drifting). They are `@bomb.sh/tab`'s output and are not
//! edited here, so a change to them belongs upstream.
//!
//! What this answers, in the context the read-only commands answer in (a unix CI run off a terminal at the root of a pnpm
//! workspace with no `vis.config`, none of the settings that change what Node prints):
//!
//! - `completion`, `completion <shell>`, `completion --shell <shell>` and `completion --shell=<shell>`, with a shell that
//!   is a plain word (a letter, then letters, digits, dashes and underscores). The script goes to stdout. A word that is
//!   no shell is `Invalid shell type` on stderr, exit status 1; nothing detected is `Could not detect current shell` on
//!   stderr and the usage line on stdout, exit status 0.
//! - Without a shell, `STARSHIP_SHELL`, else `SHELL`, names it: the first of `bash`, `zsh`, `fish` that the lower-cased
//!   value contains (`powershell` is never picked from it, and a value that names none does not fall through to the
//!   rest). Only with neither set (an empty value counts as set) does `PROMPT` containing `PS` mean `powershell`.
//!
//! Everything else goes to Node before it prints anything: `--runtime`, a second argument, a flag, `--help` (the
//! manifest's) and an environment value that is not ASCII.
//!
//! The handler also reads `PSModulePath` and `ComSpec`, but never sees them: cerebro hands a command only the variables it
//! declares, under camel-cased keys (`SHELL` is `shell`, `STARSHIP_SHELL` is `starshipShell`, `PSModulePath` is
//! `psmodulepath`, `ComSpec` is `comspec`), and the handler looks for `psModulePath` and `comSpec`. So neither can change
//! the answer, and `the environment variables` cases of the parity test pin that.

use std::env;
use std::ffi::OsString;
use std::process::exit;

use crate::node_context::context_decline;
use crate::output::{write_stdout, write_streams, write_streams_after_notice};
use crate::process::{delegate_because, Kind};

/// The shells, in the order the handler lists them (and picks from a shell path).
const SHELLS: [&str; 4] = ["bash", "zsh", "fish", "powershell"];

/// The generated script of each shell of [`SHELLS`].
const SCRIPTS: [&str; 4] = [
    include_str!("completion-scripts/bash.bash"),
    include_str!("completion-scripts/zsh.zsh"),
    include_str!("completion-scripts/fish.fish"),
    include_str!("completion-scripts/powershell.ps1"),
];

const NOT_DETECTED: &str = "Could not detect current shell\n";
const USAGE: &str = "Usage: vis completion --shell=<bash|zsh|fish|powershell>\n";

/// A shell word the Node CLI's parser hands over as the text it is, and that prints as it was typed: a letter, then
/// letters, digits, dashes and underscores, so no number, flag or value the parser reads otherwise.
fn is_plain_word(word: &str) -> bool {
    word.len() <= 32
        && word.bytes().next().is_some_and(|byte| byte.is_ascii_alphabetic())
        && word.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
}

/// The shell the arguments name: `Some(None)` for none, `Some(Some(word))` for one plain word, `None` for any other shape.
fn requested_shell(args: &[String]) -> Option<Option<&str>> {
    let given = match &args[1..] {
        [] => None,
        [one] => Some(one.strip_prefix("--shell=").unwrap_or(one)),
        [flag, value] if flag == "--shell" => Some(value.as_str()),
        _ => return None,
    };

    given.map_or(Some(None), |word| is_plain_word(word).then_some(Some(word)))
}

/// A variable as text: `Ok(None)` when unset, `Err` for a value that is not ASCII.
fn variable(name: &str) -> Result<Option<String>, ()> {
    match env::var(name) {
        Ok(value) if value.is_ascii() => Ok(Some(value)),
        Ok(_) | Err(env::VarError::NotUnicode(_)) => Err(()),
        Err(env::VarError::NotPresent) => Ok(None),
    }
}

/// The shell the handler detects from `starship` (`STARSHIP_SHELL`), `shell` (`SHELL`) and `prompt` (`PROMPT`).
fn detect(starship: Option<&str>, shell: Option<&str>, prompt: Option<&str>) -> Option<&'static str> {
    // `STARSHIP_SHELL ?? SHELL`: an empty value is a value, so it hides the other, and then names no shell.
    if let Some(path) = starship.or(shell).filter(|path| !path.is_empty()) {
        let lower = path.to_ascii_lowercase();

        return SHELLS[..3].iter().copied().find(|name| lower.contains(name));
    }

    prompt.filter(|prompt| prompt.contains("PS")).map(|_| "powershell")
}

/// The shell of the environment: `Ok(None)` when it names none, `Err` when a value is one Node reads differently.
fn detect_from_environment() -> Result<Option<&'static str>, ()> {
    let starship = variable("STARSHIP_SHELL")?;
    let shell = variable("SHELL")?;
    let prompt = variable("PROMPT")?;

    Ok(detect(starship.as_deref(), shell.as_deref(), prompt.as_deref()))
}

/// Answer `vis completion` natively, or delegate to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    let handed_over = |reason: &str| -> ! { delegate_because(reason, Kind::Parity, raw_args) };

    let Some(requested) = requested_shell(args) else {
        handed_over("a `completion` shape the binary does not answer");
    };

    if let Some(reason) = context_decline() {
        handed_over(reason);
    }

    let shell = match requested {
        Some(word) => Some(word),
        None => match detect_from_environment() {
            Ok(detected) => detected,
            Err(()) => handed_over("a shell variable that is not ASCII"),
        },
    };

    let Some(shell) = shell else {
        write_streams_after_notice("completion", NOT_DETECTED, USAGE, "");

        exit(0);
    };

    let Some(index) = SHELLS.iter().position(|name| *name == shell) else {
        write_streams(
            "completion",
            "",
            &format!("Invalid shell type: {shell}. Valid shells are: {}\n", SHELLS.join(", ")),
        );

        exit(1);
    };

    write_stdout("completion", "the completion script", SCRIPTS[index]);

    exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arguments(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn the_scripts_belong_to_their_shells() {
        assert!(SCRIPTS[0].starts_with("# bash completion for vis"));
        assert!(SCRIPTS[1].starts_with("#compdef vis"));
        assert!(SCRIPTS[2].starts_with("# fish completion for vis"));
        assert!(SCRIPTS[3].starts_with("# powershell completion for vis"));
    }

    #[test]
    fn the_shell_comes_from_one_flag_or_one_positional() {
        let requested = |words: &[&str]| requested_shell(&arguments(words)).map(|shell| shell.map(str::to_owned));

        assert_eq!(requested(&["completion"]), Some(None));
        assert_eq!(requested(&["completion", "zsh"]), Some(Some("zsh".to_owned())));
        assert_eq!(requested(&["completion", "--shell=fish"]), Some(Some("fish".to_owned())));
        assert_eq!(requested(&["completion", "--shell", "bash"]), Some(Some("bash".to_owned())));
        assert_eq!(requested(&["completion", "nu"]), Some(Some("nu".to_owned())));

        for other in [
            &["completion", "bash", "zsh"][..],
            &["completion", "--shell=bash", "--shell=zsh"],
            &["completion", "--runtime=bun"],
            &["completion", "bash", "--runtime=bun"],
            &["completion", "--shell"],
            &["completion", "--shell="],
            &["completion", "--shell=-x"],
            &["completion", "--shell=22"],
            &["completion", "--shell=a b"],
            &["completion", "-s", "bash"],
            &["completion", "--shell", "bash", "x"],
            &["completion", "--"],
        ] {
            assert_eq!(requested(other), None, "{other:?}");
        }
    }

    #[test]
    fn a_shell_path_names_the_first_shell_it_contains() {
        assert_eq!(detect(None, Some("/bin/zsh"), None), Some("zsh"));
        assert_eq!(detect(None, Some("/usr/BIN/Fish"), None), Some("fish"));
        assert_eq!(detect(None, Some("/bin/bash zsh"), None), Some("bash"));
        assert_eq!(detect(None, Some("/bin/zshbash"), None), Some("bash"));
        assert_eq!(detect(Some("zsh"), Some("/bin/bash"), None), Some("zsh"));
    }

    #[test]
    fn a_shell_path_that_names_none_does_not_fall_through() {
        assert_eq!(detect(None, Some("/usr/bin/pwsh"), Some("PS")), None);
        assert_eq!(detect(None, Some("/bin/sh"), None), None);
        assert_eq!(detect(Some("nu"), Some("/bin/zsh"), Some("PS")), None);
    }

    #[test]
    fn an_empty_value_hides_the_other_and_names_no_shell() {
        assert_eq!(detect(Some(""), Some("/bin/zsh"), None), None);
        assert_eq!(detect(None, Some(""), Some("PS")), Some("powershell"));
        assert_eq!(detect(Some(""), None, Some("$P$G")), None);
    }

    #[test]
    fn the_prompt_names_powershell_when_no_shell_path_is_set() {
        assert_eq!(detect(None, None, Some("PS C:\\>")), Some("powershell"));
        assert_eq!(detect(None, None, Some("ps")), None);
        assert_eq!(detect(None, None, None), None);
    }

    #[test]
    fn only_plain_words_are_shells_to_name() {
        for plain in ["nu", "Bash", "power-shell", "a_b", "x1"] {
            assert!(is_plain_word(plain), "{plain}");
        }

        for other in ["", "22", "-x", "a b", "é", "1e3", &"a".repeat(33)] {
            assert!(!is_plain_word(other), "{other:?}");
        }
    }
}
