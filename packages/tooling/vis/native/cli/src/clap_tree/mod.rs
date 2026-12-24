//! One command's argument tree, built at run time from `manifest.json` and parsed with `clap`.
//!
//! The manifest is generated from the Node CLI's command definitions, so the tree is the same set of options the
//! Node parser (cerebro) knows: a leaf command with its own options, the global ones, and its one positional.
//! Only the leaf that was asked for is built, never the whole tree. `clap` is used for parsing alone (its `help`,
//! `usage`, `color` and `suggestions` features are off, and its help, version and help-subcommand are disabled):
//! help is rendered from the manifest by [`crate::help`], and the errors below are the Node CLI's text.
//!
//! What a command does with a token it does not know follows the Node CLI, which derives it from the definition:
//!
//! * A command with no positional is **strict**. Node prints one line for every token from the first unknown one to
//!   the end of the arguments and exits 1 (see [`suggest`]); [`Outcome::Rejected`] carries that text.
//! * A command with a positional is **tolerant**. Node hands the tokens it does not know to the handler, which
//!   decides, so the tree never judges them: a token it does not know is [`Outcome::Passthrough`], and any other
//!   `clap` error is [`Outcome::Decline`]. Both are a hand-over to Node, which the caller makes before anything
//!   else happens. The manifest says which commands are tolerant (`passthrough`, see [`is_strict`]).
//!
//! `clap` is stricter than Node in a few places, and Node accepts what it rejects: an option that needs a value and
//! gets none (`--format`), a value on a flag (`--json=1`), a value that looks like an option (`--format -x`). Every
//! `clap` error that is not an unknown argument is [`Outcome::Decline`], so those shapes still go to Node.
//!
//! What Node's parser does that the tree reproduces on purpose:
//!
//! * `-abc` is `-a -b -c` for the flags it knows (clap's short cluster), and a cluster with a flag it does not know
//!   is reported whole, as one argument.
//! * A one-letter alias is also a long option (`--v` is `--verbose`), which `clap` calls a long alias.
//! * A negative number is a value (`--count -5`), any other dash-led word is an option.
//! * A repeated option keeps its last value; `--cache` and `--no-cache` override each other.
//! * An option declared `multiple` takes every following word up to the next option.
//! * There is no abbreviation (`--js` is not `--json`) and no case folding (`--JSON` is unknown).
//!
//! Where the two parsers read a token differently the tree does not judge it either (see [`reads_differently`]).

mod suggest;
#[cfg(test)]
mod tests;

use clap::error::ErrorKind;
use clap::parser::ValueSource;
use clap::{Arg, ArgAction, ArgMatches, Command};

use crate::manifest::{self, ArgDef, Leaf, OptionDef};

/// What the tree makes of the arguments after a command's own words.
#[derive(Debug)]
pub(crate) enum Outcome {
    /// Every token is one the command knows. A flag that parsed is a flag the command declares, not one the
    /// native answer reproduces: [`Parsed::passed`] tells which were given.
    Parsed(Parsed),
    /// A strict command was given tokens it does not know. The run exits 1.
    Rejected(Rejection),
    /// A tolerant command was given a token it does not know. Node's handler reads those tokens (`rawUnknown`), so
    /// the run is Node's, whole, and no error is printed.
    Passthrough,
    /// Not a shape the tree decides: Node answers it.
    Decline,
}

/// What Node prints for the tokens a strict command does not know, and what was given before the first of them.
#[derive(Debug)]
pub(crate) struct Rejection {
    /// The lines Node prints on stderr (no final newline).
    pub(crate) text: String,
    /// The tokens before the first unknown one. A flag among them can change what Node does around the error
    /// (`--cwd`, `--debug`), so the caller checks them as it checks a parse that succeeded.
    pub(crate) before: Parsed,
}

/// The matches of a successful parse.
#[derive(Debug)]
pub(crate) struct Parsed(ArgMatches);

impl Parsed {
    /// The ids of the options and positionals given on the command line (not the ones left at a default), sorted.
    pub(crate) fn passed(&self) -> Vec<&str> {
        let mut ids: Vec<&str> = self
            .0
            .ids()
            .map(|id| id.as_str())
            .filter(|id| self.0.value_source(id) == Some(ValueSource::CommandLine))
            .collect();

        ids.sort_unstable();

        ids
    }

    /// The value of a string option, the last one when it is repeated.
    pub(crate) fn value(&self, name: &str) -> Option<&str> {
        self.0.get_many::<String>(name)?.next_back().map(String::as_str)
    }

    /// Every value of a string option, in the order given (none when it was not given).
    pub(crate) fn values(&self, name: &str) -> Vec<&str> {
        self.0.get_many::<String>(name).map_or_else(Vec::new, |values| values.map(String::as_str).collect())
    }

    /// Whether a flag was given.
    pub(crate) fn flag(&self, name: &str) -> bool {
        self.0.get_flag(name)
    }

    /// The words given for the positional `name`, in order (none when it was not given).
    #[cfg_attr(not(unix), allow(dead_code))]
    pub(crate) fn positionals(&self, name: &str) -> Vec<&str> {
        self.0
            .get_many::<String>(&positional_id(name))
            .map_or_else(Vec::new, |words| words.map(String::as_str).collect())
    }
}

/// A command with no positional rejects what it does not know; one with a positional, or one whose handler reads the
/// tokens it does not know (`passthrough` in the manifest), leaves that to its handler.
///
/// A positional makes a command tolerant whatever the flag says, so that a manifest that forgot the flag can only
/// make the tree hand a run over, never print an error Node does not.
pub(crate) fn is_strict(command: &manifest::Command) -> bool {
    !command.passthrough && command.argument.is_none() && command.arguments.is_empty()
}

/// The id of a positional. Prefixed because an option and a positional may share a name (`dlx` has both `package`s).
fn positional_id(name: &str) -> String {
    format!("positional:{name}")
}

fn option(definition: &OptionDef) -> Option<Arg> {
    let mut arg = Arg::new(definition.name.clone()).long(definition.name.clone());

    // A one-letter alias is a short flag, and a long option as well (`-v`, `--v`).
    if let Some(alias) = definition.alias.as_deref() {
        let mut letters = alias.chars();

        match (letters.next(), letters.next()) {
            (Some(letter), None) => arg = arg.short(letter).alias(alias.to_owned()),
            _ => return None,
        }
    }

    // A repeated option keeps its last value, the values of a `multiple` one add up. The positional does not override
    // itself (as `Command::args_override_self` would make it): a second word, with an option between the two, is a
    // word beyond it, which the command's handler reads.
    let own = definition.name.clone();

    Some(match definition.kind.as_str() {
        "boolean" => arg.action(ArgAction::SetTrue).overrides_with(own),
        "string" | "number" => {
            // A negative number is a value for every option, whatever its type (see the module comment).
            let arg = arg.value_name(definition.name.clone()).allow_negative_numbers(true);

            if definition.multiple {
                // Node's `multiple` takes every following word up to the next option.
                arg.action(ArgAction::Append).num_args(1..)
            } else {
                arg.action(ArgAction::Set).num_args(1).overrides_with(own)
            }
        }
        _ => return None,
    })
}

fn positional(definition: &ArgDef, trailing: bool) -> Arg {
    let arg = Arg::new(positional_id(&definition.name)).value_name(definition.name.clone());

    // The first word and everything after it, an option-looking one too, is the positional's (see [`parse_trailing`]).
    if trailing {
        return arg.action(ArgAction::Append).num_args(1..).trailing_var_arg(true);
    }

    // Never required: a missing positional is the handler's error to report, not the parser's.
    if definition.multiple {
        arg.action(ArgAction::Append).num_args(0..)
    } else {
        arg.action(ArgAction::Set).num_args(0..=1)
    }
}

/// The tree of one command: its own options, the `globals` it does not redeclare, and its positional.
///
/// `None` when the manifest holds something the tree cannot express (an option of an unknown kind, an alias of more
/// than one letter), which the tests rule out for every command.
#[cfg(test)]
pub(crate) fn build(command: &manifest::Command, globals: &[OptionDef]) -> Option<Command> {
    build_in(command, globals, false)
}

/// [`build`], with the positional taking everything from its first word on when `trailing` is set.
fn build_in(command: &manifest::Command, globals: &[OptionDef], trailing: bool) -> Option<Command> {
    let mut tree = Command::new(command.name.clone())
        .disable_help_flag(true)
        .disable_version_flag(true)
        .disable_help_subcommand(true);

    let own: Vec<&OptionDef> = command.options.iter().flatten().collect();
    let declared = |name: &str, alias: Option<&str>| {
        own.iter().any(|candidate| candidate.name == name || (alias.is_some() && candidate.alias.as_deref() == alias))
    };

    // A command may redeclare a global option (`secrets --quiet`, `staged --cwd`): its own declaration wins.
    let inherited = globals.iter().filter(|global| !declared(&global.name, global.alias.as_deref()));

    for definition in own.iter().copied().chain(inherited) {
        tree = tree.arg(option(definition)?);
    }

    // `--no-x` is `--x` turned off, and the one given last wins. Both are plain flags in the manifest.
    for definition in own.iter().filter(|definition| definition.kind == "boolean") {
        if let Some(positive) = definition.name.strip_prefix("no-") {
            if own.iter().any(|candidate| candidate.name == positive && candidate.kind == "boolean") {
                tree = tree.mut_arg(positive, |arg| arg.overrides_with(definition.name.clone()));
                tree = tree.mut_arg(definition.name.clone(), |arg| arg.overrides_with(positive.to_owned()));
            }
        }
    }

    if let Some(definition) = &command.argument {
        tree = tree.arg(positional(definition, trailing));
    }

    Some(tree)
}

/// Parses `tokens` (the arguments after the command's own words) with `tree`.
fn matches(tree: &Command, tokens: &[String]) -> Result<ArgMatches, clap::Error> {
    // The first word is the program name, which clap skips.
    tree.clone().try_get_matches_from(std::iter::once(String::new()).chain(tokens.iter().cloned()))
}

/// What `clap` says of a token the command does not take: one it has no option for, or a word after its positional
/// is full (next to it, or with an option between the two). Node reads both as tokens it does not know (the second is
/// one more `rawUnknown` entry, or one more word of the handler's argument list).
fn is_extra_token(kind: ErrorKind) -> bool {
    matches!(kind, ErrorKind::UnknownArgument | ErrorKind::TooManyValues | ErrorKind::ArgumentConflict)
}

fn is_unknown(result: Result<ArgMatches, clap::Error>) -> bool {
    result.is_err_and(|error| error.kind() == ErrorKind::UnknownArgument)
}

/// The index of the first token Node's parser does not know: the first one `clap` rejects as an unknown argument
/// (the shortest prefix of the arguments it rejects), or a `--`, which Node reports as an unknown option when the
/// command has no positional to take what follows.
fn first_unknown(tree: &Command, tokens: &[String]) -> Option<usize> {
    let terminator = tokens.iter().position(|token| token == "--");
    let end = terminator.unwrap_or(tokens.len());

    (0..end).find(|&last| is_unknown(matches(tree, &tokens[..=last]))).or(terminator)
}

/// Whether a token is one where Node's parser and `clap`'s read the same text differently, so the tree does not
/// judge it and Node answers:
///
/// * a dash and a digit that is not a number (`-5abc`): Node reads any such word as a value, `clap` only a number;
/// * a short cluster holding the short flag of an option that takes a value (`-fjson`): Node reads each letter as a
///   flag, `clap` reads the rest as the value;
/// * a short cluster with an `=` in it and a flag the command knows before it (`-y=`, `-yx=y`): Node reads each letter
///   as a flag and drops the rest, `clap` reads it as an unknown word (one with no known flag is reported whole);
/// * a multiple option with its value inline and a word after it (`--tag=a b`): Node goes on taking the words that
///   follow, `clap` stops;
/// * a flag the command declares that has a value inline (`--force=x`) or is followed by `true`, `false`, `0` or `1`
///   (`--force true`): before it looks for unknown tokens Node drops the value from the arguments, so it is neither
///   an error nor a word, wherever in the arguments the flag stands, `clap` reads it as an unknown word or value;
/// * `--5`, for a command with a number option: Node hands the number to the first of them.
fn reads_differently(command: &manifest::Command, globals: &[OptionDef], tokens: &[String]) -> bool {
    let options = || command.options.iter().flatten().chain(globals);
    let takes_value = |letter: char| {
        options().any(|definition| {
            definition.kind != "boolean" && definition.alias.as_deref() == Some(letter.to_string().as_str())
        })
    };

    let is_alias =
        |letter: char| options().any(|definition| definition.alias.as_deref() == Some(letter.to_string().as_str()));

    let has_number_option = options().any(|definition| definition.kind == "number");

    tokens.iter().enumerate().any(|(index, token)| {
        let Some(rest) = token.strip_prefix('-') else { return false };

        if flag_with_a_value_node_drops(command, globals, token, tokens.get(index + 1)) {
            return true;
        }

        if let Some(long) = rest.strip_prefix('-') {
            return (has_number_option && !long.is_empty() && long.bytes().all(|byte| byte.is_ascii_digit()))
                || (tokens.get(index + 1).is_some_and(|next| continues_a_list(next))
                    && long.split_once('=').is_some_and(|(name, _)| {
                        options().any(|definition| definition.multiple && definition.name == name)
                    }));
        }

        let negative = rest.starts_with(|first: char| first.is_ascii_digit());

        (negative && token.parse::<f64>().is_err())
            || rest.split_once('=').is_some_and(|(letters, _)| letters.chars().any(is_alias))
            || (rest.chars().count() > 1 && rest.chars().any(takes_value))
    })
}

/// Whether a word that follows an inline value (`--tag=a <word>`) is one Node adds to the option's list: a word that is
/// no option, and a negative number, which is a value.
fn continues_a_list(word: &str) -> bool {
    word.strip_prefix('-').is_none_or(|rest| rest.starts_with(|first: char| first.is_ascii_digit()))
}

/// Whether `token` is what Node's argument pre-parse (`/^-{1,2}(\w+)(=(.+))?$/` in cerebro) takes for a flag the command
/// declares, and it has a value Node then drops: one inline (`--force=x`), or one of `true`, `false`, `0` and `1` as the
/// next word. A name with a dash in it does not match the pattern (`--dry-run true` stays a flag and a word).
fn flag_with_a_value_node_drops(
    command: &manifest::Command,
    globals: &[OptionDef],
    token: &str,
    next: Option<&String>,
) -> bool {
    let name = token.trim_start_matches('-');
    let dashes = token.len() - name.len();
    let (name, inline) = name.split_once('=').map_or((name, false), |(name, value)| (name, !value.is_empty()));
    let word = !name.is_empty() && name.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');

    if !word || !(1..=2).contains(&dashes) {
        return false;
    }

    command.options.iter().flatten().chain(globals).any(|definition| {
        definition.kind == "boolean"
            && (definition.name == name || definition.alias.as_deref() == Some(name))
            && (inline || next.is_some_and(|next| matches!(next.as_str(), "true" | "false" | "0" | "1")))
    })
}

/// Parses `tokens` against `command`'s tree.
fn parse_command(command: &manifest::Command, globals: &[OptionDef], tokens: &[String]) -> Outcome {
    read_command(command, globals, tokens, false)
}

/// [`parse_command`]; with `trailing` the positional takes its first word and everything after it as it stands.
fn read_command(command: &manifest::Command, globals: &[OptionDef], tokens: &[String], trailing: bool) -> Outcome {
    // The words a trailing positional takes are the handler's own, so only the tokens before them are checked.
    if !trailing && reads_differently(command, globals, tokens) {
        return Outcome::Decline;
    }

    let Some(tree) = build_in(command, globals, trailing) else { return Outcome::Decline };
    let strict = is_strict(command);

    match matches(&tree, tokens) {
        Ok(found) if trailing => {
            let taken = command
                .argument
                .as_ref()
                .and_then(|argument| found.get_many::<String>(&positional_id(&argument.name)))
                .map_or(0, |values| values.len());

            // The tokens before the command and the command itself (an option may be followed by a word Node reads as
            // its value, `--parallel true`).
            let read = tokens.len() - taken + usize::from(taken > 0);

            if reads_differently(command, globals, &tokens[..read]) {
                Outcome::Decline
            } else {
                Outcome::Parsed(Parsed(found))
            }
        }
        Ok(found) if !strict || !tokens.iter().any(|token| token == "--") => Outcome::Parsed(Parsed(found)),
        // A tolerant command is never told it is wrong: Node's handler reads what the tree does not know.
        Err(error) if !strict && is_extra_token(error.kind()) => Outcome::Passthrough,
        Err(error) if !strict || error.kind() != ErrorKind::UnknownArgument => Outcome::Decline,
        // A strict command given tokens it does not know (or a bare `--`).
        _ => reject(&tree, command, globals, tokens).map_or(Outcome::Decline, Outcome::Rejected),
    }
}

/// Whether a token names a global option (`--debug`, `--cwd=x`, `-v`, a cluster with `-q` in it). Node reads those
/// wherever they stand, after an unknown token as well as before it: `--debug` after one turns its tracing on.
fn names_a_global(globals: &[OptionDef], token: &str) -> bool {
    let Some(rest) = token.strip_prefix('-') else { return false };
    let alias =
        |letter: char| globals.iter().any(|global| global.alias.as_deref() == Some(letter.to_string().as_str()));

    match rest.strip_prefix('-') {
        Some(long) => {
            let name = long.split_once('=').map_or(long, |(name, _)| name);

            globals.iter().any(|global| global.name == name || global.alias.as_deref() == Some(name))
        }
        None => rest.chars().any(alias),
    }
}

/// Whether a token is one dash and a name with another dash in it (`-dry-run`, not `-k=a-b` or `--dry-run`).
fn has_dash_in_short_name(token: &str) -> bool {
    token
        .strip_prefix('-')
        .is_some_and(|rest| !rest.starts_with('-') && rest.split('=').next().is_some_and(|name| name.contains('-')))
}

fn reject(tree: &Command, command: &manifest::Command, globals: &[OptionDef], tokens: &[String]) -> Option<Rejection> {
    let names: Vec<&str> = command.options.iter().flatten().map(|definition| definition.name.as_str()).collect();
    let first = first_unknown(tree, tokens)?;

    if tokens[first..].iter().any(|token| names_a_global(globals, token)) {
        return None;
    }

    // Node skips past an unknown option, and a `--` after it replaces what it has collected, so what it reports there
    // is not the tail of the arguments. It reads a word with one dash and another dash in its name (`-dry-run`) as a
    // value that ends the unknown option's run, so that is not the tail either.
    if tokens[first].starts_with('-')
        && tokens[first] != "--"
        && tokens[first + 1..].iter().any(|token| token == "--" || has_dash_in_short_name(token))
    {
        return None;
    }

    Some(Rejection {
        text: suggest::unknown_tokens(&tokens[first..], &names)?,
        // `None` when the tokens before it do not parse on their own (`--format -x`): Node's reading of those is not
        // one the tree reproduces.
        before: Parsed(matches(tree, &tokens[..first]).ok()?),
    })
}

/// [`parse`] for a command whose handler reads every word that comes before the first token it does not know as its
/// positional list, though the manifest declares a single positional (`create`: the template, then the project name,
/// which cerebro both hands over as one `argument` array). The words after an unknown token are `rawUnknown`, so they
/// stay a hand-over, as for [`parse`].
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn parse_variadic(path: &[&str], tokens: &[String]) -> Outcome {
    match Leaf::load(path) {
        Some(Leaf { mut command, globals }) => {
            if let Some(argument) = command.argument.as_mut() {
                argument.multiple = true;
            }

            parse_command(&command, &globals, tokens)
        }
        None => Outcome::Decline,
    }
}

/// [`parse`] for a command whose handler passes every word from the first positional on to a program it starts
/// (`exec`: the command, then its arguments). Node's parser stops reading options at that word: what follows it,
/// a `--tool-flag` or a `-x`, is the program's. The tree does the same, so the positional is the command and its
/// arguments, in order ([`Parsed::positionals`]), and only the tokens before the command are read as options. A token
/// before the command that the command does not know is [`Outcome::Passthrough`], as in [`parse`].
///
/// A word after the command can still be one Node's parser reads wherever it stands (an option the command declares,
/// a global one, a `--`): [`names_an_option`] says which, and the caller hands those over.
pub(crate) fn parse_trailing(path: &[&str], tokens: &[String]) -> Outcome {
    match Leaf::load(path) {
        Some(Leaf { mut command, globals }) => {
            if let Some(argument) = command.argument.as_mut() {
                argument.multiple = true;
            }

            read_command(&command, &globals, tokens, true)
        }
        None => Outcome::Decline,
    }
}

/// Whether any of `words` is a token Node's parser takes for an option of the command at `path` or a global one, wherever
/// it stands: `--name`, `--name=value` and the `--no-name` form of each long name, and any word with a short alias in it
/// (`-r`, `-rc`, `-x=c`), the one-letter alias as a long word (`--r`) and a word with one dash and another in its name (`-a-b`, which Node splits). A bare `--` is not one. For a command that passes its trailing words to a program, these
/// are the words Node reads itself instead.
pub(crate) fn names_an_option(path: &[&str], words: &[String]) -> bool {
    let Some(Leaf { command, globals }) = Leaf::load(path) else { return true };
    let options = || command.options.iter().flatten().chain(&globals);

    words.iter().any(|word| match word.strip_prefix("--") {
        Some(long) => {
            let name = long.split('=').next().unwrap_or(long);
            // Cerebro folds `--no-<name>` into every boolean option, so a negated word is read the same way.
            let bare = name.strip_prefix("no-").unwrap_or(name);

            // A one-letter alias is a long option as well (`--r` is `--recursive`).
            options().any(|option| {
                option.name == name || option.name == bare || option.alias.as_deref().is_some_and(|alias| alias == name)
            })
        }
        None => {
            word.strip_prefix('-').is_some_and(|short| {
                short
                    .chars()
                    .any(|letter| options().any(|option| option.alias.as_deref() == Some(letter.to_string().as_str())))
            }) || has_dash_in_short_name(word)
        }
    })
}

/// Parses the arguments after the words of the command at `path` (`["cache", "list"]`).
///
/// `path` must name a command exactly. A command the manifest does not know, or whose tree cannot be built, is
/// [`Outcome::Decline`]. A lean command (`dlx`, `exec`) has the globals of the lean entry, as its help does.
pub(crate) fn parse(path: &[&str], tokens: &[String]) -> Outcome {
    match Leaf::load(path) {
        Some(Leaf { command, globals }) => parse_command(&command, &globals, tokens),
        None => Outcome::Decline,
    }
}
