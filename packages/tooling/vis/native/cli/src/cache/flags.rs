//! The flag syntax the native cache commands accept. Every `cache` subcommand is parsed by the tree that `manifest.json`
//! describes (see [`parse`] and [`crate::clap_tree`]); the commands outside `cache` that read their words with [`split`]
//! and [`take_value`] accept `--name value` and `--name=value`, each flag once, with a value that does not start like
//! another flag.

use crate::clap_tree::{self, Outcome, Parsed};

/// What the manifest's tree makes of the arguments after `cache <subcommand>`.
pub(crate) struct Arguments {
    /// The tokens the command declares. For a rejection these are the ones before the first unknown token, which count
    /// as a parse that succeeded does: a global option there changes what Node does around its error.
    pub(crate) parsed: Parsed,
    /// The lines Node prints on stderr (exit 1) for the tokens a strict command does not declare.
    pub(crate) rejection: Option<String>,
}

/// Parses `args` (`cache`, the subcommand, then its own tokens) against the command's tree.
///
/// `None` is a hand-over to Node, for everything the native answer does not reproduce:
///
/// - a declared option outside `flags` and `values` (the globals included);
/// - a value or positional word that is empty or starts with a dash, an option given twice (an array in Node, while
///   the tree keeps the last one), and a `--` (the tree takes what follows it as words, Node reads it differently);
/// - a shape `clap` rejects and Node accepts (`--type` with no value, `--dry-run=1`), which the tree reports as a
///   hand-over.
///
/// `flags`, `values` and `positional` name what the command declares, so reading them cannot fail. A command with a
/// positional is tolerant: a token it does not declare is the handler's, so the run is Node's and never an error.
pub(crate) fn parse(
    subcommand: &str,
    args: &[String],
    flags: &[&str],
    values: &[&str],
    positional: Option<&str>,
) -> Option<Arguments> {
    if args.get(1).map(String::as_str) != Some(subcommand) {
        return None;
    }

    parse_command(&["cache", subcommand], args.get(2..)?, flags, values, positional)
}

/// [`parse`] for the command at `path` (`["hook", "list"]`) and the `tokens` after its own words.
pub(crate) fn parse_command(
    path: &[&str],
    tokens: &[String],
    flags: &[&str],
    values: &[&str],
    positional: Option<&str>,
) -> Option<Arguments> {
    parse_aliased(path, tokens, flags, values, positional, &[])
}

/// [`parse_command`] for a command whose options have a one-letter alias: `shorts` lists them as `(name, letter)`, so
/// that `-y --yes`, and `-yy`, count as an option given twice.
pub(crate) fn parse_aliased(
    path: &[&str],
    tokens: &[String],
    flags: &[&str],
    values: &[&str],
    positional: Option<&str>,
    shorts: &[(&str, char)],
) -> Option<Arguments> {
    let (parsed, rejection) = match clap_tree::parse(path, tokens) {
        Outcome::Parsed(parsed) => (parsed, None),
        Outcome::Rejected(rejection) => (rejection.before, Some(rejection.text)),
        Outcome::Passthrough | Outcome::Decline => return None,
    };

    let words = positional.map_or_else(Vec::new, |name| parsed.positionals(name));
    let declared = |id: &&str| {
        flags.contains(id) || values.contains(id) || positional.is_some_and(|name| *id == format!("positional:{name}"))
    };
    let plain = |value: &str| !value.is_empty() && !value.starts_with('-');
    let occurrences = |name: &str| {
        let letter = shorts.iter().find(|(long, _)| *long == name).map(|(_, letter)| *letter);

        tokens.iter().map(|token| occurrences(token, name, letter)).sum::<usize>()
    };

    if !parsed.passed().iter().all(declared)
        || (positional.is_some() && tokens.iter().any(|token| token == "--"))
        || !words.iter().all(|word| plain(word))
        || values.iter().any(|name| parsed.value(name).is_some_and(|value| !plain(value)))
        || flags.iter().chain(values).any(|name| occurrences(name) > 1)
    {
        return None;
    }

    Some(Arguments { parsed, rejection })
}

/// How many times `token` names the option `name`: `--name` or `--name=value`, and the one-letter alias in a short
/// cluster (`-D`, `-DP`).
fn occurrences(token: &str, name: &str, letter: Option<char>) -> usize {
    if names(token, name) {
        return 1;
    }

    match (letter, token.strip_prefix('-')) {
        (Some(letter), Some(cluster)) if !cluster.starts_with('-') => {
            cluster.split('=').next().map_or(0, |letters| letters.chars().filter(|found| *found == letter).count())
        }
        _ => 0,
    }
}

/// Whether `token` is `--name` or `--name=value`.
fn names(token: &str, name: &str) -> bool {
    token
        .strip_prefix("--")
        .and_then(|rest| rest.strip_prefix(name))
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
}

/// `--name=value` as `("--name", Some("value"))`, and a token without `=` as itself.
pub(crate) fn split(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((name, value)) => (name, Some(value)),
        None => (token, None),
    }
}

/// Reads the value of a flag into `slot`: the inline one, else the next token. `None` for a shape cerebro interprets:
/// a missing, empty or dash-led value, and a flag given twice (an array there).
pub(crate) fn take_value<'a>(
    slot: &mut Option<&'a str>,
    inline: Option<&'a str>,
    tokens: &mut impl Iterator<Item = &'a String>,
) -> Option<()> {
    let value = match inline {
        Some(value) => value,
        None => tokens.next()?.as_str(),
    };

    if slot.is_some() || value.is_empty() || value.starts_with('-') {
        return None;
    }

    *slot = Some(value);

    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read<'a>(args: &'a [String], inline: Option<&'a str>) -> Option<Option<&'a str>> {
        let mut slot = None;
        let mut tokens = args.iter();

        take_value(&mut slot, inline, &mut tokens)?;

        Some(slot)
    }

    #[test]
    fn a_flag_splits_at_the_first_equals_sign() {
        assert_eq!(split("--format=json"), ("--format", Some("json")));
        assert_eq!(split("--cache-dir=a=b"), ("--cache-dir", Some("a=b")));
        assert_eq!(split("--format"), ("--format", None));
    }

    #[test]
    fn the_value_is_inline_or_the_next_token() {
        let next = ["json".to_owned()];

        assert_eq!(read(&next, None), Some(Some("json")));
        assert_eq!(read(&next, Some("table")), Some(Some("table")));
    }

    #[test]
    fn a_missing_empty_or_dash_led_value_is_cerebros() {
        let (dash, empty) = (["-x".to_owned()], [String::new()]);

        assert_eq!(read(&[], None), None);
        assert_eq!(read(&dash, None), None);
        assert_eq!(read(&empty, None), None);
        assert_eq!(read(&[], Some("")), None);
        assert_eq!(read(&[], Some("-x")), None);
    }

    #[test]
    fn a_repeated_flag_is_cerebros() {
        let mut slot = Some("json");

        assert_eq!(take_value(&mut slot, Some("table"), &mut [].iter()), None);
        assert_eq!(slot, Some("json"));
    }
}
