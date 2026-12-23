//! The command manifest: every `vis` command, as generated from the TypeScript
//! command definitions by `scripts/generate-command-manifest.ts`.
//!
//! The JSON is embedded at build time and parsed on demand, so the help, unknown
//! command and completion paths never touch Node.

use memchr::memmem;
use serde::Deserialize;

const MANIFEST_JSON: &str = include_str!("manifest.json");

#[derive(Debug, Deserialize)]
pub struct Manifest {
    pub commands: Vec<Command>,
    #[serde(rename = "globalOptions")]
    pub global_options: Vec<OptionDef>,
    #[serde(rename = "helpOptions")]
    pub help_options: Vec<OptionDef>,
    /// Global options shown by commands that run through the lean entry (`dlx`, `exec`).
    #[serde(rename = "leanGlobalOptions")]
    pub lean_global_options: Vec<OptionDef>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Command {
    pub name: String,
    #[serde(rename = "commandPath")]
    pub command_path: Vec<String>,
    pub alias: Vec<String>,
    /// Every key the command is filed under (leaf name, aliases, or its full path).
    pub keys: Vec<String>,
    pub description: String,
    pub group: Option<String>,
    pub hidden: bool,
    /// Served by the lean entry, whose `--help` lists fewer global options.
    pub lean: bool,
    /// `None` when the definition declares no options at all; `Some(vec![])` still prints `[options]`.
    pub options: Option<Vec<OptionDef>>,
    pub argument: Option<ArgDef>,
    pub arguments: Vec<ArgDef>,
    /// Node hands the tokens this command does not know to its handler (`rawUnknown`) instead of rejecting them,
    /// so the native parser never judges them. True for every command with a positional, and for the commands
    /// whose handler reads `rawUnknown`; the generator derives it.
    pub passthrough: bool,
    pub env: Vec<EnvDef>,
    pub examples: Vec<Example>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct OptionDef {
    pub name: String,
    pub alias: Option<String>,
    pub description: String,
    pub hidden: bool,
    pub multiple: bool,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "typeLabel")]
    pub type_label: Option<String>,
    /// The value Node uses when the option is not given: a boolean, a number, a string or an array of those.
    #[serde(rename = "defaultValue")]
    pub default_value: Option<serde_json::Value>,
    /// The options that cannot be given together with this one (`update --latest` and `--target`).
    pub conflicts: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct ArgDef {
    pub name: String,
    pub description: String,
    pub hidden: bool,
    pub multiple: bool,
    pub required: bool,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "typeLabel")]
    pub type_label: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct EnvDef {
    pub name: String,
    pub description: String,
    pub hidden: bool,
}

/// One entry of a command's `examples`: a bare line or a `[command, description]` row.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Example {
    Line(String),
    Row(Vec<String>),
}

/// What routing a word to a command needs, so the cheap [`Routes`] and the full [`Command`]
/// resolve identically.
pub trait Routed {
    fn name(&self) -> &str;
    fn command_path(&self) -> &[String];
    fn alias(&self) -> &[String];
    fn keys(&self) -> &[String];
    fn hidden(&self) -> bool;

    /// Full path words: the parent path followed by the name (`["cache", "list"]`).
    fn path(&self) -> Vec<&str> {
        self.command_path().iter().map(String::as_str).chain(std::iter::once(self.name())).collect()
    }

    fn path_string(&self) -> String {
        self.path().join(" ")
    }
}

macro_rules! impl_routed {
    ($type:ty) => {
        impl Routed for $type {
            fn name(&self) -> &str {
                &self.name
            }

            fn command_path(&self) -> &[String] {
                &self.command_path
            }

            fn alias(&self) -> &[String] {
                &self.alias
            }

            fn keys(&self) -> &[String] {
                &self.keys
            }

            fn hidden(&self) -> bool {
                self.hidden
            }
        }
    };
}

impl_routed!(Command);
impl_routed!(Route);

/// A command reduced to what routing needs. Deserializing these skips the options,
/// arguments and examples that make up most of the manifest.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub struct Route {
    name: String,
    #[serde(rename = "commandPath")]
    command_path: Vec<String>,
    alias: Vec<String>,
    keys: Vec<String>,
    hidden: bool,
}

/// The manifest as far as routing goes, for invocations that only need to know whether
/// a word is a command.
#[derive(Debug, Deserialize)]
pub struct Routes {
    pub commands: Vec<Route>,
}

impl Routes {
    pub fn load() -> Self {
        serde_json::from_str(MANIFEST_JSON).expect("embedded command manifest is valid JSON")
    }
}

/// Resolve a command the way the Node CLI does: the longest full path among the
/// leading words, else the first word as a key (name or alias).
pub fn resolve<'c, C: Routed>(commands: &'c [C], words: &[&str]) -> Option<&'c C> {
    (1..=words.len()).rev().find_map(|length| {
        let candidate = words[..length].join(" ");

        commands.iter().find(|command| command.path_string() == candidate).or_else(|| {
            if length == 1 {
                by_key(commands, &candidate)
            } else {
                None
            }
        })
    })
}

/// `commands.get(key)` as cerebro's lookup map answers it.
pub fn by_key<'c, C: Routed>(commands: &'c [C], key: &str) -> Option<&'c C> {
    commands.iter().find(|command| command.keys().iter().any(|candidate| candidate == key))
}

/// Visible commands whose path starts with `prefix` and is longer than it.
pub fn subcommands_of<'c, C: Routed>(commands: &'c [C], prefix: &[&str]) -> Vec<&'c C> {
    commands
        .iter()
        .filter(|command| {
            !command.hidden()
                && command.command_path().len() >= prefix.len()
                && command.command_path().iter().zip(prefix).all(|(left, right)| left == right)
        })
        .collect()
}

/// One command with the global options it takes, read without building the other 143.
///
/// [`Manifest::load`] builds every command (over 7 million instructions, a sixth of what a native `list` run
/// costs), so a command that needs only its own entry reads it from the text: the generator writes the file with two
/// spaces of indentation, which puts each command's own `name` at six and each command object at four, and an
/// entry is parsed and its path checked, so a text that is laid out otherwise finds nothing and the whole manifest is
/// read instead. `every_leaf_reads_as_the_whole_manifest_does` in the tests holds both ways to the same answer.
#[derive(Debug, PartialEq)]
pub struct Leaf {
    pub command: Command,
    /// The globals of the command's entry: the lean ones for `dlx` and `exec`, the full set for the rest.
    pub globals: Vec<OptionDef>,
}

/// The line ending of the text: a Windows checkout may hold the file with `\r\n`.
fn line_ending(text: &str) -> &'static str {
    match text.find('\n') {
        Some(at) if text[..at].ends_with('\r') => "\r\n",
        _ => "\n",
    }
}

impl Leaf {
    /// The command whose full path is exactly `path` (`["cache", "list"]`).
    pub fn load(path: &[&str]) -> Option<Self> {
        Self::scan(MANIFEST_JSON, path).or_else(|| Self::read_all(MANIFEST_JSON, path))
    }

    /// The object of the array `key` (a top-level key), parsed from the text between its opening and the `]` at
    /// the same indentation.
    fn globals(text: &str, key: &str) -> Option<Vec<OptionDef>> {
        let eol = line_ending(text);
        let opening = format!("{eol}  \"{key}\": ");
        let closing = format!("{eol}  ]");
        let start = memmem::find(text.as_bytes(), opening.as_bytes())? + opening.len();
        let end = start + memmem::find(&text.as_bytes()[start..], closing.as_bytes())? + closing.len();

        serde_json::from_str(&text[start..end]).ok()
    }

    fn scan(text: &str, path: &[&str]) -> Option<Self> {
        let bytes = text.as_bytes();
        let name = serde_json::to_string(path.last()?).ok()?;
        let eol = line_ending(text);
        // The lines that open and close a command object, and the one that ends the commands array (where the global
        // options start).
        let (object_start, object_end) = (format!("{eol}    {{{eol}"), format!("{eol}    }}"));
        let commands_end = format!("{eol}  ],{eol}  \"globalOptions\": ");
        let needle = format!("{eol}      \"name\": {name}");
        let finder = memmem::Finder::new(&needle);
        let mut from = 0;

        while let Some(found) = finder.find(&bytes[from..]) {
            let at = from + found;

            from = at + needle.len();

            // A command's `name` is the only one at this indentation inside the commands array; the global options
            // below it are laid out alike, so the end of the array has to come after the line.
            let end = at + memmem::find(&bytes[at..], object_end.as_bytes())? + object_end.len();
            let start = memmem::rfind(&bytes[..at], object_start.as_bytes())? + 1;

            if let Ok(command) = serde_json::from_str::<Command>(&text[start..end]) {
                if command.path() == path && memmem::find(&bytes[at..], commands_end.as_bytes()).is_some() {
                    let key = if command.lean { "leanGlobalOptions" } else { "globalOptions" };

                    return Some(Self { globals: Self::globals(text, key)?, command });
                }
            }
        }

        None
    }

    /// The same answer from the whole manifest, for a text that [`Self::scan`] cannot read.
    fn read_all(text: &str, path: &[&str]) -> Option<Self> {
        let manifest: Manifest = serde_json::from_str(text).expect("embedded command manifest is valid JSON");
        let command = manifest.commands.into_iter().find(|command| command.path() == path)?;
        let globals = if command.lean { manifest.lean_global_options } else { manifest.global_options };

        Some(Self { command, globals })
    }
}

impl Manifest {
    pub fn load() -> Self {
        serde_json::from_str(MANIFEST_JSON).expect("embedded command manifest is valid JSON")
    }

    /// `commands.get(key)` as cerebro's lookup map answers it.
    pub fn by_key(&self, key: &str) -> Option<&Command> {
        by_key(&self.commands, key)
    }

    /// The command `vis help <words…>` resolves: an exact key, else a command whose
    /// last path word or whole path equals the words.
    pub fn find_for_help(&self, words: &str) -> Option<&Command> {
        self.by_key(words)
            .or_else(|| self.commands.iter().find(|command| command.name == words || command.path_string() == words))
    }

    /// Visible commands whose path starts with `prefix` and is longer than it.
    pub fn subcommands_of(&self, prefix: &[&str]) -> Vec<&Command> {
        subcommands_of(&self.commands, prefix)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_leaf_reads_as_the_whole_manifest_does() {
        let manifest = Manifest::load();

        assert_eq!(manifest.commands.len(), 144);

        for command in &manifest.commands {
            let path = command.path();
            let scanned =
                Leaf::scan(MANIFEST_JSON, &path).unwrap_or_else(|| panic!("{path:?} is not found in the text"));

            assert_eq!(Some(&scanned), Leaf::read_all(MANIFEST_JSON, &path).as_ref(), "{path:?}");
            assert_eq!(&scanned.command, command, "{path:?}");
        }
    }

    #[test]
    fn a_leaf_is_the_command_of_that_exact_path() {
        let leaf = Leaf::load(&["cache", "list"]).unwrap();

        assert_eq!(leaf.command.path(), ["cache", "list"]);
        assert_eq!(Leaf::load(&["list"]).unwrap().command.path(), ["list"]);
        // `version` is a command and a global option: the global one is no command.
        assert_eq!(
            Leaf::load(&["version"]).unwrap().command.description,
            Manifest::load().by_key("version").unwrap().description
        );
        // A group has no entry of its own, and neither has a word that is no command.
        assert_eq!(Leaf::load(&["cache"]), None);
        assert_eq!(Leaf::load(&["nope"]), None);
        assert_eq!(Leaf::load(&[]), None);
    }

    #[test]
    fn a_lean_command_takes_the_lean_globals() {
        let manifest = Manifest::load();

        assert_eq!(Leaf::load(&["dlx"]).unwrap().globals, manifest.lean_global_options);
        assert_eq!(Leaf::load(&["list"]).unwrap().globals, manifest.global_options);
    }

    #[test]
    fn a_checkout_with_windows_line_endings_is_scanned_too() {
        // The text is already CRLF where the checkout converted it, so normalise before converting.
        let lf = MANIFEST_JSON.replace("\r\n", "\n");
        let crlf = lf.replace('\n', "\r\n");

        for path in [&["list"][..], &["cache", "list"], &["dlx"], &["version"]] {
            assert_eq!(Leaf::scan(&crlf, path), Leaf::scan(&lf, path), "{path:?}");
            assert!(Leaf::scan(&crlf, path).is_some(), "{path:?}");
        }
    }

    fn option<'a>(command: &'a Command, name: &str) -> &'a OptionDef {
        command.options.iter().flatten().find(|option| option.name == name).unwrap_or_else(|| panic!("--{name}"))
    }

    #[test]
    fn the_defaults_of_the_options_are_read() {
        let run = Leaf::load(&["run"]).unwrap().command;
        let ci = Leaf::load(&["ci"]).unwrap().command;

        assert_eq!(option(&run, "parallel").default_value, Some(serde_json::json!(3)));
        assert_eq!(option(&run, "cache").default_value, Some(serde_json::json!(true)));
        assert_eq!(option(&ci, "downstream").default_value, Some(serde_json::json!("deep")));
        assert_eq!(option(&ci, "upstream").default_value, Some(serde_json::json!("none")));
        // An option with no default says nothing, and so does `list`'s `--json`.
        assert_eq!(option(&run, "dry-run").default_value, None);
        assert_eq!(option(&Leaf::load(&["list"]).unwrap().command, "json").default_value, None);
    }

    #[test]
    fn the_conflicts_of_the_options_are_read() {
        let update = Leaf::load(&["update"]).unwrap().command;

        assert_eq!(option(&update, "latest").conflicts, ["target"]);
        assert_eq!(option(&update, "target").conflicts, ["latest"]);
        assert_eq!(option(&update, "dev").conflicts, ["prod"]);
        assert_eq!(option(&update, "prod").conflicts, ["dev"]);
        assert_eq!(option(&Leaf::load(&["why"]).unwrap().command, "prod").conflicts, ["dev"]);
        assert!(option(&update, "actions").conflicts.is_empty());
    }

    #[test]
    fn every_default_and_conflict_of_the_manifest_is_read_and_names_an_option_of_the_command() {
        let manifest = Manifest::load();
        let (mut defaults, mut conflicts) = (0, 0);

        for command in &manifest.commands {
            let own: Vec<&str> = command.options.iter().flatten().map(|option| option.name.as_str()).collect();

            for option in command.options.iter().flatten() {
                defaults += usize::from(option.default_value.is_some());
                conflicts += option.conflicts.len();

                for other in &option.conflicts {
                    assert!(
                        own.contains(&other.as_str()),
                        "{} --{} conflicts with --{other}",
                        command.path_string(),
                        option.name
                    );
                }
            }
        }

        // What the generator wrote, none lost on the way in.
        let text: serde_json::Value = serde_json::from_str(MANIFEST_JSON).unwrap();
        let count = |key: &str| {
            text["commands"]
                .as_array()
                .unwrap()
                .iter()
                .flat_map(|command| command["options"].as_array().into_iter().flatten())
                .map(|option| match &option[key] {
                    serde_json::Value::Array(list) => list.len(),
                    serde_json::Value::Null => 0,
                    _ => 1,
                })
                .sum::<usize>()
        };

        assert_eq!((defaults, conflicts), (count("defaultValue"), count("conflicts")));
        assert!(defaults > 0 && conflicts > 0);
    }

    #[test]
    fn the_passthrough_flag_is_read() {
        let manifest = Manifest::load();

        for tolerant in ["run", "exec", "why", "pm", "create", "secrets"] {
            assert!(manifest.by_key(tolerant).unwrap().passthrough, "{tolerant}");
            assert!(Leaf::load(&[tolerant]).unwrap().command.passthrough, "{tolerant}");
        }

        for strict in ["list", "graph", "status", "clean", "doctor"] {
            assert!(!manifest.by_key(strict).unwrap().passthrough, "{strict}");
            assert!(!Leaf::load(&[strict]).unwrap().command.passthrough, "{strict}");
        }

        assert!(Leaf::load(&["cache", "hash"]).unwrap().command.passthrough);
        assert!(!Leaf::load(&["cache", "list"]).unwrap().command.passthrough);
    }

    #[test]
    fn a_manifest_laid_out_otherwise_is_read_whole() {
        // Compact JSON has none of the lines the scan looks for.
        let value: serde_json::Value = serde_json::from_str(MANIFEST_JSON).unwrap();
        let compact = serde_json::to_string(&value).unwrap();

        assert_eq!(Leaf::scan(&compact, &["list"]), None);
        assert_eq!(Leaf::read_all(&compact, &["list"]), Leaf::scan(MANIFEST_JSON, &["list"]));
    }
}
