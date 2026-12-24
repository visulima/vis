//! `vis create` — the native fast path for the shapes that need no network, no prompt and no install: `--list`, and a
//! scaffold from `vis:library`, `vis:lib`, `vis:monorepo` or `vis:generator` in a project whose `vis.config` turns the
//! install off (`create.install: false`).
//!
//! The Node handler (`src/commands/create/handler.ts`) resolves the template and the target, prints three lines, writes
//! the template's files (`templates/builtin.ts`, `monorepo.ts`, `generator.ts`), adds `.ai/instructions` unless
//! `--no-agent`, runs the install unless the config says not to, and prints the next steps. This module prints and writes
//! the same text and bytes; [`templates`] holds the files.
//!
//! The run is worked out in full before the first byte is printed or written, and goes to Node whenever one of these holds:
//!
//! - the arguments are anything but one of the shapes above: a template other than the four, a name that is not a plain
//!   lowercase word (`validate-npm-package-name` and the sanitiser of the handler would change or refuse anything else,
//!   and the handler refuses those with a plain `Error` that prints a stack), a third word, `--editor`, `--git-init`,
//!   `--interactive`, `--cwd`, any global option, `--` or a flag that is repeated, or `--agent` with `--no-agent`;
//! - a bare `vis create` (Node prompts on a terminal and fails otherwise) or `--list` with anything else;
//! - the context is not the one the other native commands that write answer: a unix CI run with neither stream on a
//!   terminal, no setting that changes what pail prints or its colour, the root of a pnpm workspace as the working
//!   directory, no Deno file, and a `vis.config` that is absent or a literal in the root with keys the loader does not act
//!   on (see [`settings`]);
//! - a scaffold whose config does not say `create.install: false` (the install would run), or sets an alias
//!   (`create.templates`), an editor or any other `create` key;
//! - the target exists (the handler refuses a directory that is not empty with a plain `Error`, and an empty one is left
//!   to Node), or a directory above it that exists is not a real directory;
//! - a message would not be plain ASCII for pail's wrap, which is the case for a working directory with other characters.
//!
//! The only writes are the new directories and files below the target. One that fails removes what the run created, and
//! the run goes to Node, which then reports the failure itself.

mod templates;

use std::env;
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};
use vis_core::detect::detect_package_manager;

use crate::clap_tree::{self, Outcome};
use crate::node_context::{any_ancestor_has, ci_root_context, DENO_FILES};
use crate::output::Output;
use crate::pail::{Layout, Level};
use crate::process::{delegate_because, reason, Kind};
use crate::vis_config::{self, config_file_in, has_vis_config, ConfigState};
use templates::{Template, AGENT_INSTRUCTIONS, GENERATOR, LIBRARY, MONOREPO};

/// The built-in templates this module scaffolds, by the word that names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Builtin {
    Library,
    Monorepo,
    Generator,
}

impl Builtin {
    /// The template a word names, spelled exactly (`discoverTemplate` lower-cases, and the handler prints the word as typed).
    fn named(word: &str) -> Option<(Self, &'static str)> {
        match word {
            "vis:library" => Some((Self::Library, "library")),
            "vis:lib" => Some((Self::Library, "lib")),
            "vis:monorepo" => Some((Self::Monorepo, "monorepo")),
            "vis:generator" => Some((Self::Generator, "generator")),
            _ => None,
        }
    }

    const fn template(self) -> &'static Template {
        match self {
            Self::Library => &LIBRARY,
            Self::Monorepo => &MONOREPO,
            Self::Generator => &GENERATOR,
        }
    }
}

/// What the arguments ask for.
#[derive(Debug, PartialEq, Eq)]
enum Request {
    List,
    Scaffold { builtin: Builtin, template: String, name: String, agent: bool },
}

/// Names of Node's core modules that look like a plain word, and the other names `validate-npm-package-name` refuses or
/// warns about for a new package. The handler throws for each, so the run is Node's.
const RESERVED_NAMES: &[&str] = &[
    "assert",
    "buffer",
    "cluster",
    "console",
    "constants",
    "crypto",
    "dgram",
    "dns",
    "domain",
    "events",
    "fs",
    "http",
    "http2",
    "https",
    "inspector",
    "module",
    "net",
    "os",
    "path",
    "process",
    "punycode",
    "querystring",
    "readline",
    "repl",
    "sea",
    "sqlite",
    "stream",
    "sys",
    "test",
    "timers",
    "tls",
    "tty",
    "url",
    "util",
    "v8",
    "vm",
    "wasi",
    "zlib",
];

/// A word the parser of the Node CLI may read as the value of the flag before it (`--no-agent off`).
const BOOLEAN_WORDS: [&str; 12] = ["true", "false", "1", "0", "yes", "no", "on", "off", "t", "f", "y", "n"];

/// `^[a-z][a-z0-9]*(-[a-z0-9]+)*$` and short: a name `toValidPackageName` leaves as it is, that `validate-npm-package-name`
/// accepts for a new package, and that is the directory name as well as the package name.
fn plain_name(name: &str) -> bool {
    let words_ok = !name.is_empty()
        && name.len() <= 60
        && name.split('-').all(|word| {
            !word.is_empty() && word.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
        && name.as_bytes()[0].is_ascii_lowercase();

    words_ok && !RESERVED_NAMES.contains(&name) && !BOOLEAN_WORDS.contains(&name)
}

/// The flags this module reads, spelled exactly, each at most once.
const FLAGS: [&str; 4] = ["--list", "--agent", "--no-agent", "--no-interactive"];

/// The shape of the arguments, read with the tree `manifest.json` describes (see [`clap_tree`]), or the reason the run is
/// Node's.
fn parse(args: &[String]) -> Result<Request, &'static str> {
    const SHAPE: &str = "a `create` shape the binary does not answer";

    let tokens = args.get(1..).ok_or(SHAPE)?;

    // A flag the tree knows is not yet one this module answers: each dash-led token is one of four flags, spelled
    // exactly and given once (a repeated boolean may be read as a count, and `--flag=value` as a value), and nothing
    // follows a `--`.
    let mut seen: Vec<&str> = Vec::new();

    for token in tokens.iter().filter(|token| token.starts_with('-')) {
        if !FLAGS.contains(&token.as_str()) || seen.contains(&token.as_str()) {
            return Err(SHAPE);
        }

        seen.push(token);
    }

    // `create` declares one positional, and the handler reads every word before the first token it does not know.
    let Outcome::Parsed(parsed) = clap_tree::parse_variadic(&["create"], tokens) else {
        return Err(SHAPE);
    };
    let words = parsed.positionals("template");

    if seen.contains(&"--list") {
        // `vis create @org --list` asks the registry, and the other flags are no business of a listing.
        return if seen == ["--list"] && words.is_empty() { Ok(Request::List) } else { Err(SHAPE) };
    }

    if seen.contains(&"--agent") && seen.contains(&"--no-agent") {
        return Err("`--agent` and `--no-agent` together are an error in Node");
    }

    let agent = !seen.contains(&"--no-agent");

    let (word, name) = match words.as_slice() {
        [] => return Err("a bare `create` prompts on a terminal and fails otherwise, which only Node does"),
        [word] => (*word, None),
        [word, name] => (*word, Some(*name)),
        _ => return Err(SHAPE),
    };
    let (builtin, default_name) = Builtin::named(word).ok_or("a template that is not one of the local built-ins")?;
    let name = name.unwrap_or(default_name);

    if !plain_name(name) {
        return Err("a project name the handler would change or refuse");
    }

    Ok(Request::Scaffold { builtin, template: word.to_owned(), name: name.to_owned(), agent })
}

/// What the `create` block of the config says, once the config is known to be one the loader treats as plain data.
#[derive(Debug, Default, PartialEq, Eq)]
struct Settings {
    /// `create.install` is `false`: nothing runs after the files are written.
    install_off: bool,
}

/// A `vis.config` that is above the root, has a name whose loading depends on the package, or holds a key the loader may act on.
const CONFIG_NOT_PLAIN: &str = "a vis.config that is not a plain literal in the root with keys the loader leaves alone";

/// The settings of the config in `root`, or the reason the run is Node's.
///
/// Node loads the `vis.config` of the workspace root, with one of the names `ts`, `mts` or `mjs` that it loads whatever the
/// package says (a `.js`, `.cts` or `.cjs` file depends on the package type, and `.json` is not loaded), and prints nothing
/// about a config that holds only keys no code on the way to a command reads (`is_inert_for_cached_run`; the loader and
/// the startup are the same for every command). A config above the root, or one that is not a literal, is Node's. In the
/// `create` block only `install` (a boolean) and an empty `templates` are read: an alias, an editor, a default template and
/// the rest change what the handler prints or does.
fn settings(root: &Path) -> Result<Settings, &'static str> {
    let above = root.parent().is_some_and(has_vis_config);

    // A name that is there but is no file `config_file_in` finds (a dangling link) is a config Node fails to load.
    let present = vis_config::NAMES.iter().filter(|name| fs::symlink_metadata(root.join(name)).is_ok()).count();

    let Some(path) = config_file_in(root) else {
        return if above || present > 0 { Err(CONFIG_NOT_PLAIN) } else { Ok(Settings::default()) };
    };

    // Two config files in the root: which one Node loads is a detail of its table this module does not rely on.
    if above
        || present > 1
        || !path.extension().is_some_and(|extension| ["ts", "mts", "mjs"].iter().any(|name| extension == *name))
    {
        return Err(CONFIG_NOT_PLAIN);
    }

    // Node reads the root `package.json` while it loads the config, and drops the config (with a notice on stderr) when
    // the manifest is not a valid package config: the install would then run, whatever the config says.
    if !package_is_loadable(root) {
        return Err("a root package.json that Node refuses while it loads the config");
    }

    let keys = match vis_config::read(root) {
        ConfigState::Static(Value::Object(keys)) => keys,
        ConfigState::Dynamic => return Err(reason::CONFIG_NODE_EVALUATES),
        _ => return Err(CONFIG_NOT_PLAIN),
    };

    if !vis_config::is_inert_for_cached_run(&keys) {
        return Err(CONFIG_NOT_PLAIN);
    }

    let Some(create) = keys.get("create").and_then(Value::as_object) else {
        return Ok(Settings::default());
    };

    create_settings(create).ok_or("a `create` setting that changes what the handler prints or does")
}

/// Whether the root `package.json` is absent, or a JSON object whose `name` and `type` are strings when they are there: what
/// the config loader accepts without dropping the config. A manifest that is not strict UTF-8 JSON is Node's.
fn package_is_loadable(root: &Path) -> bool {
    let text = match fs::read(root.join("package.json")) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(_) => return false,
        },
        Err(error) => return error.kind() == io::ErrorKind::NotFound,
    };

    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(manifest)) => {
            ["name", "type"].iter().all(|key| manifest.get(*key).is_none_or(Value::is_string))
        }
        _ => false,
    }
}

fn create_settings(create: &Map<String, Value>) -> Option<Settings> {
    let mut settings = Settings::default();

    for (key, value) in create {
        match (key.as_str(), value) {
            ("install", Value::Bool(install)) => settings.install_off = !install,
            ("templates", Value::Object(aliases)) if aliases.is_empty() => {}
            _ => return None,
        }
    }

    Some(settings)
}

/// The messages `listTemplates` prints for a config with no alias, each the `pail.info` it is.
const LISTING: &[&str] = &[
    "",
    "  Built-in templates:",
    "    vis:monorepo     Full pnpm workspace setup",
    "    vis:app          Application scaffold via create-vite",
    "    vis:library      Reusable TypeScript library package",
    "    vis:generator    Code generator scaffold with bin entry",
    "",
    "  Remote templates:",
    "    Any npm create-* package:  vis create vite",
    "    GitHub repository:         vis create user/repo",
    "    GitLab / Bitbucket:        vis create gitlab:group/subgroup/repo",
    "    Self-hosted GitLab:        vis create gitlab://git.example.com/group/repo",
    "    Full URL:                  vis create https://github.com/user/repo",
    "    SSH (private repos):       vis create git@git.example.com:group/repo",
    "",
    "  Template args after --:      vis create vite -- --template react-ts",
    "",
];

/// Everything a scaffold does, decided and not yet done.
struct Plan {
    messages: Vec<(Level, String)>,
    /// How many newlines the handler writes on stderr before each message (`process.stderr.write("\n")`), by message index.
    stderr_breaks: Vec<usize>,
    /// The shallowest directory the run creates, then each one down to the target.
    first_missing: PathBuf,
    target: PathBuf,
    name: String,
    template: &'static Template,
    agent: bool,
}

/// Whether `path` is absent, or `None` for anything the answer cannot tell (an error other than "not found").
fn absent(path: &Path) -> Option<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Some(false),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(true),
        Err(_) => None,
    }
}

/// The shallowest directory that does not exist on the way to `target`, when every one above it that does is a real
/// directory (`ensureDirSync` does not take a link for one) and `target` itself is not there.
fn first_missing(target: &Path, root: &Path) -> Option<PathBuf> {
    if !absent(target)? {
        return None;
    }

    let mut missing = target.to_path_buf();
    let mut current = target.parent()?;

    while current != root {
        if absent(current)? {
            missing = current.to_path_buf();
        } else if !fs::symlink_metadata(current).ok()?.is_dir() {
            return None;
        }

        current = current.parent()?;

        if !current.starts_with(root) {
            return None;
        }
    }

    Some(missing)
}

fn scaffold(request: Request, root: &Path) -> Result<Plan, &'static str> {
    let Request::Scaffold { builtin, template, name, agent } = request else {
        return Err("not a scaffold");
    };
    let parent = if builtin == Builtin::Monorepo { root.to_path_buf() } else { root.join("packages") };
    let target = parent.join(&name);
    let shown = target.to_str().ok_or("the target is not text")?.to_owned();
    let first_missing =
        first_missing(&target, root).ok_or("the target exists, or a directory above it is not a plain one")?;
    let shape = builtin.template();
    let mut messages = vec![
        (Level::Info, format!("Template: {template}")),
        (Level::Info, format!("Project:  {name}")),
        (Level::Info, format!("Target:   {shown}")),
        (Level::Info, shape.banner.to_owned()),
    ];

    messages.extend(shape.files.iter().map(|file| (Level::Success, format!("Created {}", file.shown))));

    if agent {
        messages.push((Level::Success, "Created .ai/instructions".to_owned()));
    }

    messages.push((Level::Success, "Project created successfully!".to_owned()));
    messages.push((Level::Notice, "Next steps:".to_owned()));
    messages.push((Level::Info, format!("  cd {shown}")));
    messages.push((Level::Info, "  pnpm install".to_owned()));
    messages.push((Level::Info, "  pnpm run dev".to_owned()));

    // `process.stderr.write("\n")` after the target, before and after the success line, and after the steps.
    let banner = 3;
    let success = messages.len() - 5;
    let mut stderr_breaks = vec![0; messages.len() + 1];

    stderr_breaks[banner] = 1;
    stderr_breaks[success] = 1;
    stderr_breaks[success + 1] = 1;
    stderr_breaks[messages.len()] = 1;

    Ok(Plan { messages, stderr_breaks, first_missing, target, name, template: shape, agent })
}

/// Renders the messages as pail prints them, or `None` for one it would lay out differently.
fn render(layout: Layout, messages: &[(Level, String)], stderr_breaks: &[usize]) -> Option<Output> {
    let mut output = Output::default();

    for (index, (level, message)) in messages.iter().enumerate() {
        output.stderr.push_str(&"\n".repeat(stderr_breaks.get(index).copied().unwrap_or(0)));

        let block = layout.block_fitting(*level, message)?;

        if level.to_stderr() {
            output.stderr.push_str(&block);
        } else {
            output.stdout.push_str(&block);
        }
    }

    output.stderr.push_str(&"\n".repeat(stderr_breaks.get(messages.len()).copied().unwrap_or(0)));

    Some(output)
}

/// What a run has created so far, in order, so a failure removes exactly that and nothing a concurrent process made.
#[derive(Default)]
struct Created(Vec<(PathBuf, bool)>);

impl Created {
    /// A directory, which must not exist yet: `create_dir` refuses one that does, so the run never takes over another's.
    fn directory(&mut self, path: &Path) -> io::Result<()> {
        fs::create_dir(path)?;
        self.0.push((path.to_path_buf(), true));

        Ok(())
    }

    /// A new file with the default mode (`0666` less the umask), as `writeFileSync` leaves one; `executable` as
    /// `chmodSync(…, 0o755)`.
    fn file(&mut self, path: &Path, contents: &str, executable: bool) -> io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;

        self.0.push((path.to_path_buf(), false));
        file.write_all(contents.as_bytes())?;

        if executable {
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        }

        Ok(())
    }

    /// Removes what was created, the newest first, leaving anything else alone.
    fn undo(self) {
        for (path, is_directory) in self.0.into_iter().rev() {
            let _ = if is_directory { fs::remove_dir(&path) } else { fs::remove_file(&path) };
        }
    }
}

/// Creates the directories and writes the files of the plan.
fn write(plan: &Plan, created: &mut Created) -> io::Result<()> {
    let target = &plan.target;

    // The directories from the shallowest missing one down to the target, each created on its own.
    let above = plan.first_missing.parent();
    let mut chain: Vec<&Path> = target.ancestors().take_while(|path| Some(*path) != above).collect();

    chain.reverse();

    for directory in chain {
        created.directory(directory)?;
    }

    for directory in plan.template.directories {
        created.directory(&target.join(directory))?;
    }

    for file in plan.template.files {
        created.file(&target.join(file.path), &file.contents.replace("@NAME@", &plan.name), file.executable)?;
    }

    for path in plan.template.quiet_files {
        created.file(&target.join(path), "", false)?;
    }

    if plan.agent {
        created.directory(&target.join(".ai"))?;
        created.file(&target.join(".ai").join("instructions"), AGENT_INSTRUCTIONS, false)?;
    }

    Ok(())
}

fn answer(args: &[String], raw_args: &[OsString]) -> Result<Output, &'static str> {
    if raw_args.iter().any(|argument| argument.to_str().is_none()) {
        return Err("an argument that is not text");
    }

    let request = parse(args)?;
    let layout = Layout::detect(args).ok_or("pail's layout is not decided by the environment")?;

    // Colour would paint the three lines the handler prints with `bold(cyan(...))` and `dim(...)`.
    if layout.colour {
        return Err("colour is on, and the template name and the path are painted");
    }

    let cwd = env::current_dir().map_err(|_| "no working directory")?;

    // `@visulima/path` turns a backslash into a separator, so Node reads such a directory as another one.
    if cwd.to_str().is_none_or(|text| text.contains('\\')) {
        return Err("the working directory is not plain text");
    }

    if !ci_root_context(&cwd) || any_ancestor_has(&cwd, &DENO_FILES) {
        return Err("not a CI run at the root of a pnpm workspace");
    }

    // `detectPm` names the manager of the root, which the lockfile of a pnpm root decides.
    if detect_package_manager(cwd.to_str().ok_or("the working directory is not text")?, None).name != "pnpm" {
        return Err("the package manager is not pnpm");
    }

    let settings = settings(&cwd)?;

    match request {
        Request::List => {
            let messages: Vec<(Level, String)> = LISTING.iter().map(|line| (Level::Info, (*line).to_owned())).collect();

            render(layout, &messages, &[]).ok_or("a message is not plain text")
        }
        request => {
            if !settings.install_off {
                return Err("the handler installs the dependencies after the scaffold");
            }

            let plan = scaffold(request, &cwd)?;
            let output = render(layout, &plan.messages, &plan.stderr_breaks).ok_or("a message is not plain text")?;

            let mut created = Created::default();

            if write(&plan, &mut created).is_err() {
                // Only what this run made is removed, so the tree is as it was for Node to try again.
                created.undo();

                return Err("a file could not be written, or the target appeared meanwhile; Node answers");
            }

            Ok(output)
        }
    }
}

/// Answers `vis create` natively or hands the whole invocation to Node. Never returns.
pub fn run(args: &[String], raw_args: &[OsString]) -> ! {
    match answer(args, raw_args) {
        Ok(output) => output.emit("create"),
        Err(reason) => delegate_because(reason, Kind::of(reason), raw_args),
    }
}

#[cfg(test)]
mod tests;
