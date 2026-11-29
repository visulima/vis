//! The packages `pnpm -r ls --depth -1 --json` lists for a workspace, read from its files
//! (`listPnpmWorkspaceFromFiles` in `src/release/core/package-managers/pnpm-workspace-files.ts`), which is what the
//! read-only plan commands use instead of spawning the manager.
//!
//! The Node function answers only for the shapes whose result is known to match what pnpm prints, and returns
//! `undefined` otherwise so that the caller asks pnpm. This port declines in the same places (and a few more where it
//! does not reproduce a reader Node has, such as the YAML parser): a decline is a hand-over to Node, never a guess.
//!
//! - the workspace root is always listed first, then every directory below it that a `packages` pattern selects and that
//!   holds a `package.json`; `node_modules`, `bower_components` and dot directories are never entered;
//! - the order depends on the pnpm version, which only the `packageManager` pin of the root manifest names: pnpm 9.5 to
//!   11 sort the path strings (`a-b`, `a.b`, `a/x`), pnpm 12.2 to 12.23 one directory name at a time (`a`, `a/x`,
//!   `a-b`). A workspace with no pin, or a pin outside those versions, is declined;
//! - patterns are literal names, `*` and `**` per segment, and `!dir/**` negations; anything else is declined;
//! - the `pnpm-workspace.yaml` is read by a reader for the subset of YAML a workspace file uses (see [`read_patterns`]);
//!   Node uses a full parser and declines when it throws, which this reader cannot tell, so it declines on every
//!   construct the subset leaves out.

use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use crate::json::{self, Json};

use super::graph::is_integer_key;

/// A directory as the path segments below the workspace root; the root itself is empty.
type Segments = Vec<String>;

/// One listed package: its directory, the manifest as read, and the `name` it was listed under.
#[derive(Debug)]
pub(crate) struct Listed {
    pub(crate) directory: PathBuf,
    pub(crate) manifest: Json,
    pub(crate) name: String,
}

/// Why the files cannot give the answer pnpm would (a hand-over reason).
pub(crate) type Decline = &'static str;

#[derive(Clone, Copy)]
enum Order {
    /// pnpm 9.5 to 11: the path strings compared as text.
    PathStrings,
    /// pnpm 12.2 to 12.23: one name at a time.
    Segments,
}

#[derive(Debug)]
struct Pattern(Vec<String>);

/// `SUPPORTED_SEGMENT_RE`: `*`, `**`, or a name of `\w`, `.`, `@`, `-` that starts with `\w` or `@`.
fn is_supported_segment(segment: &str) -> bool {
    if segment == "*" || segment == "**" {
        return true;
    }

    let mut bytes = segment.bytes();
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';

    bytes.next().is_some_and(|first| word(first) || first == b'@')
        && bytes.all(|byte| word(byte) || matches!(byte, b'.' | b'@' | b'-'))
}

fn to_pattern(raw: &str) -> Option<Pattern> {
    let segments: Vec<String> = raw.split('/').map(str::to_owned).collect();

    segments.iter().all(|segment| is_supported_segment(segment)).then_some(Pattern(segments))
}

/// Whether the directory `segments` is matched by `pattern`: `*` is one segment and `**` any number, including none.
fn matches_segments(pattern: &[String], segments: &[String]) -> bool {
    let Some((head, rest)) = pattern.split_first() else {
        return segments.is_empty();
    };

    if head == "**" {
        return (0..segments.len()).any(|index| matches_segments(rest, &segments[index..]))
            || matches_segments(rest, &[]);
    }

    match segments.split_first() {
        Some((first, others)) => (head == "*" || head == first) && matches_segments(rest, others),
        None => false,
    }
}

fn compare(order: Order, left: &[String], right: &[String]) -> Ordering {
    match order {
        Order::PathStrings => left.join("/").cmp(&right.join("/")),
        Order::Segments => {
            for (a, b) in left.iter().zip(right) {
                if a != b {
                    return a.cmp(b);
                }
            }

            left.len().cmp(&right.len())
        }
    }
}

/// `comparatorForPin`: the order of the pnpm a `packageManager` pin selects, or `None` for another manager, no pin, a
/// version that was not checked against the real binary, or a pre-release.
fn order_for_pin(pin: &Json) -> Option<Order> {
    let text = pin.as_str()?;
    let version = text.strip_prefix("pnpm@")?;
    let (core, build) = match version.split_once('+') {
        Some((core, build)) => (core, Some(build)),
        None => (version, None),
    };

    if build.is_some_and(|build| {
        build.is_empty()
            || !build.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    }) {
        return None;
    }

    let mut parts = core.split('.');
    let number = |part: Option<&str>| -> Option<u64> {
        let part = part?;

        (!part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())).then(|| part.parse().ok()).flatten()
    };
    let (major, minor, _patch) = (number(parts.next())?, number(parts.next())?, number(parts.next())?);

    if parts.next().is_some() {
        return None;
    }

    if (major == 9 && minor >= 5) || major == 10 || major == 11 {
        Some(Order::PathStrings)
    } else if major == 12 && (2..=23).contains(&minor) {
        Some(Order::Segments)
    } else {
        None
    }
}

/// `!dir/**` ignores `dir` and everything under it: true when a leading part of `segments` matches an ignore.
fn is_ignored(ignores: &[Pattern], segments: &[String]) -> bool {
    ignores.iter().any(|ignore| (0..segments.len()).any(|index| matches_segments(&ignore.0, &segments[..=index])))
}

/// Whether a plain scalar is a boolean, `null` or a number in YAML 1.2's core schema: the parser then hands Node something that is
/// not a string, and Node gives the listing up. Anything that parses as a number is included, which is more than the schema takes.
fn reads_as_non_string(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();

    matches!(lower.as_str(), "null" | "~" | "true" | "false" | ".inf" | "+.inf" | "-.inf" | ".nan")
        || lower.starts_with("0x")
        || lower.starts_with("0o")
        || value.parse::<f64>().is_ok()
}

/// The text of a `packages` entry: a plain scalar, or one in double or single quotes with no escape, each possibly
/// followed by a comment. `None` for anything else, which YAML could read in another way.
fn scalar(text: &str) -> Option<String> {
    let text = text.trim_start_matches(' ');
    let first = *text.as_bytes().first()?;

    match first {
        b'"' | b'\'' => {
            let end = text[1..].find(char::from(first))? + 1;
            let inner = &text[1..end];
            let rest = text[end + 1..].trim_matches(' ');

            if inner.contains(['\\', '\n']) || (first == b'\'' && text[end + 1..].starts_with('\'')) {
                return None;
            }

            (rest.is_empty() || rest.starts_with('#')).then(|| inner.to_owned())
        }
        // An indicator, a tag, an anchor, an alias, a block scalar, a flow collection or a directive.
        b'&' | b'*' | b'!' | b'|' | b'>' | b'[' | b'{' | b'%' | b'@' | b'`' | b'#' | b',' | b'?' | b':' | b'-' => None,
        _ => {
            let value = match text.find(" #") {
                Some(at) => &text[..at],
                None => text,
            };
            let value = value.trim_end_matches(' ');

            (!value.is_empty() && !value.contains(": ") && !value.ends_with(':') && !reads_as_non_string(value))
                .then(|| value.to_owned())
        }
    }
}

/// Whether `line` holds something a YAML parser could take differently from a block mapping of scalars and block
/// sequences: a tab, a document marker, a directive, a flow collection, an anchor, an alias, a tag or a block scalar
/// outside quotes. The check is deliberately crude (it also refuses a plain `a [b]`), because a refusal costs one Node
/// start and an acceptance of something it cannot read costs a different answer.
fn is_plain_yaml_line(line: &str) -> bool {
    if line.contains('\t') || line == "---" || line == "..." || line.starts_with('%') || line.starts_with("--- ") {
        return false;
    }

    let mut quote: Option<char> = None;
    let mut previous = ' ';

    for character in line.chars() {
        match quote {
            Some(open) => {
                if character == open {
                    quote = None;
                }
            }
            None => {
                if (character == '"' || character == '\'') && matches!(previous, ' ' | ':' | '-') {
                    quote = Some(character);
                } else if character == '#' && previous == ' ' {
                    return true;
                } else if matches!(character, '[' | ']' | '{' | '}' | '&' | '|' | '!')
                    || (character == '*' && matches!(previous, ' ' | ':' | '-'))
                    || (character == '>' && matches!(previous, ' ' | ':'))
                {
                    return false;
                }
            }
        }

        previous = character;
    }

    quote.is_none()
}

/// The `packages` list of a `pnpm-workspace.yaml`, split into includes and `!dir/**` ignores. The file is read line by
/// line as the block mapping every workspace file is: top-level `key:` lines, indented continuation lines and comments.
/// Declined: a missing or empty list, a flow list, a key twice, anything [`is_plain_yaml_line`] refuses, a negation
/// other than `dir/**`, and a pattern outside the supported segments.
fn read_patterns(root: &Path) -> Result<(Vec<Pattern>, Vec<Pattern>), Decline> {
    let text =
        fs::read_to_string(root.join("pnpm-workspace.yaml")).map_err(|_| "pnpm-workspace.yaml cannot be read")?;
    let mut entries: Vec<String> = Vec::new();
    let mut in_packages = false;
    let mut seen_packages = false;
    let mut seen_keys: Vec<&str> = Vec::new();

    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);

        if line.trim_matches(' ').is_empty() || line.trim_start_matches(' ').starts_with('#') {
            continue;
        }

        if !is_plain_yaml_line(line) {
            return Err("pnpm-workspace.yaml holds YAML this reader does not take");
        }

        if !line.starts_with(' ') && !line.starts_with('-') {
            // A top-level key.
            let Some((key, value)) = line.split_once(':') else {
                return Err("pnpm-workspace.yaml holds YAML this reader does not take");
            };
            let key = key.trim_end_matches(' ');

            // A quoted key is a name the reader does not unquote.
            if key.is_empty() || key.starts_with(['"', '\'']) {
                return Err("pnpm-workspace.yaml holds YAML this reader does not take");
            }

            if seen_keys.contains(&key) {
                return Err("pnpm-workspace.yaml repeats a key");
            }

            seen_keys.push(key);
            in_packages = key == "packages";

            if in_packages {
                seen_packages = true;

                let rest = value.trim_matches(' ');

                if !rest.is_empty() && !rest.starts_with('#') {
                    return Err("`packages` is not a block list");
                }
            }

            continue;
        }

        if in_packages {
            let item = line.trim_start_matches(' ');
            let Some(item) = item.strip_prefix("- ") else {
                return Err("`packages` holds something other than a block list of scalars");
            };

            entries.push(scalar(item).ok_or("a `packages` entry is not a plain or quoted scalar")?);
        }
    }

    if !seen_packages || entries.is_empty() {
        return Err("pnpm-workspace.yaml has no `packages` list");
    }

    let mut includes = Vec::new();
    let mut ignores = Vec::new();

    for entry in &entries {
        if let Some(negated) = entry.strip_prefix('!') {
            // Only `dir/**`: any other negation reaches pnpm's glob engine in a way this reader does not model.
            let pattern = negated
                .strip_suffix("/**")
                .and_then(to_pattern)
                .filter(|pattern| !pattern.0.iter().all(|segment| segment == "*" || segment == "**"))
                .ok_or("a negated `packages` entry other than `dir/**`")?;

            ignores.push(pattern);
        } else {
            includes.push(to_pattern(entry).ok_or("a `packages` pattern outside literal names, `*` and `**`")?);
        }
    }

    if includes.is_empty() {
        return Err("`packages` holds no inclusive pattern");
    }

    Ok((includes, ignores))
}

const SKIPPED_DIRECTORIES: [&str; 2] = ["bower_components", "node_modules"];

/// The directories below `root` that hold a `package.json`, or the reason this reader cannot tell what pnpm would list.
fn find_package_directories(root: &Path, ignores: &[Pattern]) -> Result<Vec<Segments>, Decline> {
    let mut found: Vec<Segments> = Vec::new();
    let mut pending: Vec<Segments> = vec![Vec::new()];

    while let Some(segments) = pending.pop() {
        let mut directory = root.to_path_buf();

        directory.extend(&segments);

        let Ok(entries) = fs::read_dir(&directory) else {
            return Err("a directory of the workspace cannot be read");
        };

        for entry in entries {
            let Ok(entry) = entry else {
                return Err("a directory of the workspace cannot be read");
            };
            let Ok(name) = entry.file_name().into_string() else {
                return Err("a file name that is not UTF-8");
            };

            if name == "package.json" {
                found.push(segments.clone());

                continue;
            }

            if name == "package.json5" || name == "package.yaml" {
                // pnpm reads these as manifests too.
                return Err("a package.json5 or package.yaml in the workspace");
            }

            let Ok(kind) = entry.file_type() else {
                return Err("a directory of the workspace cannot be read");
            };

            if kind.is_symlink() {
                // fast-glob follows links; whether pnpm lists what they point at is not modelled here.
                if !name.starts_with('.')
                    && !SKIPPED_DIRECTORIES.contains(&name.as_str())
                    && fs::metadata(entry.path()).map_or(true, |target| target.is_dir())
                {
                    return Err("a symbolic link to a directory in the workspace");
                }
            } else if kind.is_dir() && !name.starts_with('.') && !SKIPPED_DIRECTORIES.contains(&name.as_str()) {
                let mut child = segments.clone();

                child.push(name);

                if !is_ignored(ignores, &child) {
                    pending.push(child);
                }
            }
        }
    }

    Ok(found)
}

/// `JSON.parse` of a manifest, as the strict reader takes it: duplicate keys, `__proto__`, index-like keys and numbers
/// JavaScript prints differently are declined (see [`crate::json`]).
pub(crate) fn read_manifest(path: &Path) -> Result<Json, Decline> {
    let text = fs::read_to_string(path).map_err(|_| "a package.json cannot be read")?;

    json::parse(&text).ok_or("a package.json outside the strict JSON subset")
}

/// `listPnpmWorkspaceFromFiles(root)`: the packages with a string `name`, in the order pnpm lists them. `root_manifest` is
/// the already-read `package.json` of the root (for the `packageManager` pin).
pub(crate) fn list(root: &Path, root_manifest: &Json) -> Result<Vec<Listed>, Decline> {
    let (includes, ignores) = read_patterns(root)?;
    let order = root_manifest
        .get("packageManager")
        .and_then(order_for_pin)
        .ok_or("no packageManager pin of a checked pnpm version")?;
    let real = fs::canonicalize(root).map_err(|_| "the workspace root cannot be resolved")?;
    let directories = find_package_directories(&real, &ignores)?;

    let mut selected: Vec<Segments> = directories
        .into_iter()
        .filter(|segments| segments.is_empty() || includes.iter().any(|pattern| matches_segments(&pattern.0, segments)))
        .collect();

    selected.sort_by(|a, b| compare(order, a, b));

    // No root manifest: pnpm's output for that case is not modelled. A name outside the basic plane is ordered by code point
    // here and by code unit in JavaScript.
    if selected.first().is_none_or(|first| !first.is_empty())
        || selected
            .iter()
            .any(|segments| segments.iter().any(|name| name.chars().any(|character| character.len_utf8() == 4)))
    {
        return Err("no root package.json, or a directory name outside the basic plane");
    }

    let mut listed = Vec::new();

    for segments in selected {
        let mut directory = real.clone();

        directory.extend(&segments);

        let manifest_path = directory.join("package.json");

        // A manifest that is a link to a file elsewhere is a path the containment check of Node resolves.
        if fs::symlink_metadata(&manifest_path).is_ok_and(|metadata| metadata.file_type().is_symlink()) {
            return Err("a package.json that is a symbolic link");
        }

        let manifest = read_manifest(&manifest_path)?;

        if let Some(Json::Str(name)) = manifest.get("name") {
            if is_integer_key(name) {
                return Err("a package name that JavaScript lists as an integer key");
            }

            listed.push(Listed { directory, name: name.clone(), manifest });
        }
    }

    Ok(listed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pattern(raw: &str) -> Vec<String> {
        to_pattern(raw).expect("a supported pattern").0
    }

    fn dir(path: &str) -> Segments {
        path.split('/').map(str::to_owned).collect()
    }

    #[test]
    fn the_segment_forms_are_names_stars_and_double_stars() {
        for good in ["packages", "@scope", "a.b", "a-b", "_x", "*", "**", "x@1"] {
            assert!(is_supported_segment(good), "{good}");
        }

        for bad in ["", "pkg-*", "{a,b}", ".hidden", "-a", "a b", "a*", "!a", "é"] {
            assert!(!is_supported_segment(bad), "{bad}");
        }
    }

    #[test]
    fn star_is_one_segment_and_double_star_any_number() {
        assert!(matches_segments(&pattern("packages/*"), &dir("packages/a")));
        assert!(!matches_segments(&pattern("packages/*"), &dir("packages/a/b")));
        assert!(!matches_segments(&pattern("packages/*"), &dir("packages")));
        assert!(matches_segments(&pattern("packages/**"), &dir("packages/a/b")));
        assert!(matches_segments(&pattern("packages/**"), &dir("packages")));
        assert!(matches_segments(&pattern("**/x"), &dir("a/b/x")));
        assert!(matches_segments(&pattern("**/x"), &dir("x")));
    }

    #[test]
    fn a_negation_ignores_the_directory_and_everything_below_it() {
        let ignores = [Pattern(pattern("packages/legacy"))];

        assert!(is_ignored(&ignores, &dir("packages/legacy")));
        assert!(is_ignored(&ignores, &dir("packages/legacy/x/y")));
        assert!(!is_ignored(&ignores, &dir("packages/other")));
    }

    #[test]
    fn the_two_orders_differ_on_a_dash_after_a_directory() {
        let names = [dir("a"), dir("a/x"), dir("a-b"), dir("a.b")];
        let sorted = |order| {
            let mut copy = names.to_vec();

            copy.sort_by(|a, b| compare(order, a, b));
            copy.iter().map(|segments| segments.join("/")).collect::<Vec<_>>()
        };

        assert_eq!(sorted(Order::PathStrings), ["a", "a-b", "a.b", "a/x"]);
        assert_eq!(sorted(Order::Segments), ["a", "a/x", "a-b", "a.b"]);
    }

    #[test]
    fn a_pin_selects_the_order_of_the_versions_that_were_checked() {
        let order = |pin: &str| order_for_pin(&Json::Str(pin.to_owned()));

        assert!(matches!(order("pnpm@9.5.0"), Some(Order::PathStrings)));
        assert!(matches!(order("pnpm@11.28.2"), Some(Order::PathStrings)));
        assert!(matches!(order("pnpm@10.0.0+sha512.abc-1_2"), Some(Order::PathStrings)));
        assert!(matches!(order("pnpm@12.2.0"), Some(Order::Segments)));
        assert!(matches!(order("pnpm@12.23.9"), Some(Order::Segments)));

        for declined in [
            "pnpm@9.4.9",
            "pnpm@12.1.0",
            "pnpm@12.24.0",
            "pnpm@13.0.0",
            "pnpm@10.0.0-rc.1",
            "pnpm@10.0",
            "pnpm@10.0.0.1",
            "pnpm@10.0.0+",
            "yarn@4.0.0",
            "pnpm",
        ] {
            assert!(order(declined).is_none(), "{declined}");
        }

        assert!(order_for_pin(&Json::Int(1)).is_none());
    }

    #[test]
    fn a_scalar_is_plain_or_quoted_without_an_escape() {
        assert_eq!(scalar("packages/*").as_deref(), Some("packages/*"));
        assert_eq!(scalar("\"packages/*\"").as_deref(), Some("packages/*"));
        assert_eq!(scalar("'packages/*'  # the apps").as_deref(), Some("packages/*"));
        assert_eq!(scalar("apps/* # comment").as_deref(), Some("apps/*"));
        assert_eq!(scalar("\"!legacy/**\"").as_deref(), Some("!legacy/**"));
        // Quoted, these are strings.
        assert_eq!(scalar("\"123\"").as_deref(), Some("123"));
        assert_eq!(scalar("'true'").as_deref(), Some("true"));
        assert_eq!(scalar("1.x").as_deref(), Some("1.x"));

        for declined in
            ["!legacy/**", "*alias", "&anchor x", "[a, b]", "{a: b}", "\"a\\n\"", "\"a\" b", "|", "a: b", "- a", ""]
        {
            assert!(scalar(declined).is_none(), "{declined}");
        }
    }

    fn workspace(name: &str, yaml: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("vis-release-ws-{}-{name}", std::process::id()));

        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("pnpm-workspace.yaml"), yaml).unwrap();

        root
    }

    fn patterns(name: &str, yaml: &str) -> Result<(usize, usize), Decline> {
        let root = workspace(name, yaml);
        let result = read_patterns(&root).map(|(includes, ignores)| (includes.len(), ignores.len()));

        let _ = fs::remove_dir_all(&root);

        result
    }

    #[test]
    fn the_packages_list_is_read_beside_other_keys() {
        assert_eq!(patterns("plain", "packages:\n  - packages/*\n  - \"apps/*\"\n  - '!apps/legacy/**'\n"), Ok((2, 1)));
        assert_eq!(
            patterns("beside", "# the workspace\ncatalog:\n  react: ^19.0.0\n  '@types/node': ^22.0.0\npackages:\n  - packages/*\nonlyBuiltDependencies:\n  - esbuild\n"),
            Ok((1, 0))
        );
        assert_eq!(patterns("dash-indent", "packages:\n- packages/*\n"), Ok((1, 0)));
    }

    #[test]
    fn what_yaml_could_read_differently_is_declined() {
        for (name, yaml) in [
            ("flow", "packages: [\"packages/*\"]\n"),
            ("missing", "catalog:\n  a: 1\n"),
            ("empty", "packages:\n"),
            ("repeated", "packages:\n  - a\npackages:\n  - b\n"),
            ("tab", "packages:\n\t- a\n"),
            ("anchor", "packages: &x\n  - a\n"),
            ("alias", "base: &b\n  - a\npackages:\n  - *b\n"),
            ("marker", "---\npackages:\n  - a\n"),
            ("negation-only", "packages:\n  - '!a/**'\n"),
            ("negation-glob", "packages:\n  - a/*\n  - '!a/*/b'\n"),
            ("partial-wildcard", "packages:\n  - pkg-*\n"),
            ("brace", "packages:\n  - '{a,b}/*'\n"),
            ("trailing-slash", "packages:\n  - a/\n"),
            ("leading-dot", "packages:\n  - ./a\n"),
            ("not-a-list", "packages:\n  a: b\n"),
        ] {
            assert!(patterns(name, yaml).is_err(), "{name}");
        }
    }

    fn tree(name: &str, yaml: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = workspace(name, yaml);

        for (path, content) in files {
            let file = root.join(path);

            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, content).unwrap();
        }

        root
    }

    fn names(root: &Path) -> Result<Vec<String>, Decline> {
        let manifest = read_manifest(&root.join("package.json"))?;

        list(root, &manifest).map(|listed| listed.into_iter().map(|package| package.name).collect())
    }

    const ROOT: &str = "{\"name\":\"root\",\"packageManager\":\"pnpm@10.4.1\"}";

    #[test]
    fn the_root_comes_first_and_the_selected_directories_follow_in_path_order() {
        let root = tree(
            "order",
            "packages:\n  - packages/*\n  - tools/**\n",
            &[
                ("package.json", ROOT),
                ("packages/b/package.json", "{\"name\":\"b\"}"),
                ("packages/a/package.json", "{\"name\":\"a\"}"),
                ("packages/a-b/package.json", "{\"name\":\"a-b\"}"),
                ("tools/x/y/package.json", "{\"name\":\"deep\"}"),
                ("other/package.json", "{\"name\":\"outside\"}"),
                ("packages/c/node_modules/dep/package.json", "{\"name\":\"nm\"}"),
                ("packages/.hidden/package.json", "{\"name\":\"hidden\"}"),
                ("packages/nameless/package.json", "{\"private\":true}"),
            ],
        );

        assert_eq!(names(&root).unwrap(), ["root", "a", "a-b", "b", "deep"]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_negation_keeps_a_directory_and_its_children_out() {
        let root = tree(
            "negation",
            "packages:\n  - packages/**\n  - '!packages/legacy/**'\n",
            &[
                ("package.json", ROOT),
                ("packages/a/package.json", "{\"name\":\"a\"}"),
                ("packages/legacy/package.json", "{\"name\":\"old\"}"),
                ("packages/legacy/inner/package.json", "{\"name\":\"older\"}"),
            ],
        );

        assert_eq!(names(&root).unwrap(), ["root", "a"]);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn what_the_files_cannot_decide_is_declined() {
        let package = ("packages/a/package.json", "{\"name\":\"a\"}");
        let yaml = "packages:\n  - packages/*\n";

        for (name, files) in [
            ("no-pin", vec![("package.json", "{\"name\":\"root\"}"), package]),
            ("old-pin", vec![("package.json", "{\"name\":\"root\",\"packageManager\":\"pnpm@9.4.0\"}"), package]),
            ("no-root-manifest", vec![package]),
            ("json5", vec![("package.json", ROOT), package, ("packages/a/package.json5", "{}")]),
            ("yaml-manifest", vec![("package.json", ROOT), package, ("packages/b/package.yaml", "name: b\n")]),
            ("broken-manifest", vec![("package.json", ROOT), ("packages/a/package.json", "{")]),
            (
                "duplicate-key",
                vec![("package.json", ROOT), ("packages/a/package.json", "{\"name\":\"a\",\"name\":\"b\"}")],
            ),
            ("integer-name", vec![("package.json", ROOT), ("packages/a/package.json", "{\"name\":\"123\"}")]),
            ("astral-directory", vec![("package.json", ROOT), ("packages/\u{1F600}/package.json", "{\"name\":\"e\"}")]),
        ] {
            let root = tree(name, yaml, &files);

            assert!(names(&root).is_err(), "{name}");

            let _ = fs::remove_dir_all(&root);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_directory_or_a_manifest_is_declined_and_a_link_to_a_file_is_not() {
        let yaml = "packages:\n  - packages/*\n";
        let base = [("package.json", ROOT), ("packages/a/package.json", "{\"name\":\"a\"}"), ("real/file.txt", "x")];
        let root = tree("link-dir", yaml, &base);

        std::os::unix::fs::symlink(root.join("real"), root.join("packages").join("linked")).unwrap();
        assert!(names(&root).is_err(), "a link to a directory");
        let _ = fs::remove_dir_all(&root);

        let root = tree("link-file", yaml, &base);

        std::os::unix::fs::symlink(root.join("real").join("file.txt"), root.join("packages").join("note")).unwrap();
        assert_eq!(names(&root).unwrap(), ["root", "a"]);
        let _ = fs::remove_dir_all(&root);

        let root = tree("link-manifest", yaml, &base);

        fs::remove_file(root.join("packages").join("a").join("package.json")).unwrap();
        std::os::unix::fs::symlink(root.join("package.json"), root.join("packages").join("a").join("package.json"))
            .unwrap();
        assert!(names(&root).is_err(), "a manifest that is a link");
        let _ = fs::remove_dir_all(&root);
    }
}
