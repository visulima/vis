//! The arguments of `vis check` this port answers, read with the tree `manifest.json` describes (see
//! [`crate::clap_tree`]). Everything else (`--ai`, `--ai-type`, `--security-config`, `--sync`, `--include-internal`, a
//! flag with a value Node drops, a repeated flag, a token the command does not declare) is Node's: `check` takes packages
//! as its positional, so the binary never prints an error of its own. `--include-internal` is declared, but the output of
//! Node is the same with and without it (the handler reads it under the key `include-internal`), so whatever Node does
//! with it, now or once that changes, stays Node's.
//!
//! Each flag is accepted at most once, in either spelling (`-D --dev` is twice): cerebro turns a repeated boolean into a
//! list and a repeated string into its last value, neither of which this port reproduces. `--include` and `--exclude`
//! are the two options that may repeat, with one word for each. A word right after the value of one of them is left to
//! Node, because cerebro reads it as another value of that option (`--exclude a b` excludes both) where it reads it as a
//! package pattern after any other flag.

use super::version::Target;
use crate::cache::flags::{parse_shape, Arguments, Shape};

/// `--format`. A value outside these is Node's: it prints the table for any it does not know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Format {
    Table,
    Json,
    Minimal,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Flags {
    pub(super) dev: bool,
    pub(super) exit_code: bool,
    pub(super) no_security: bool,
    pub(super) peer: bool,
    pub(super) prerelease: bool,
    pub(super) prod: bool,
    pub(super) exclude: Vec<String>,
    pub(super) include: Vec<String>,
    pub(super) format: Option<Format>,
    pub(super) target: Option<Target>,
    /// The package patterns after the command, which Node adds to `--include`.
    pub(super) packages: Vec<String>,
}

/// A pattern or value: printable ASCII with no space, not a flag. Node reads every other text through a regular
/// expression over UTF-16 code units, which this port reproduces for ASCII only.
fn plain(value: &str) -> bool {
    !value.is_empty() && !value.starts_with('-') && value.bytes().all(|byte| byte.is_ascii_graphic())
}

/// What `check` declares and the native answer reproduces: the flags and options, the one-letter aliases of `--dev`,
/// `--prod` and `--target`, and the packages, which are every word before the first token the command does not know.
const SHAPE: Shape = Shape {
    flags: &["dev", "exit-code", "no-security", "peer", "prerelease", "prod"],
    values: &["format", "target"],
    multiple: &["include", "exclude"],
    shorts: &[("dev", 'D'), ("prod", 'P'), ("target", 't')],
    positional: Some("packages"),
    variadic: true,
};

/// The flags of `args` (`check`, `c` or `outdated`, then the rest), or `None` for a shape Node answers.
///
/// The arguments are read with the tree `manifest.json` describes (see [`crate::clap_tree`]). `check` takes packages as
/// its positional, so a token it does not declare is its handler's, and Node answers the run.
pub(super) fn parse(args: &[String]) -> Option<Flags> {
    if !matches!(args.first().map(String::as_str), Some("check" | "c" | "outdated")) {
        return None;
    }

    let Arguments { parsed, rejection: None } = parse_shape(&["check"], &args[1..], &SHAPE)? else {
        return None;
    };

    let packages: Vec<String> = parsed.positionals("packages").into_iter().map(str::to_owned).collect();
    let include: Vec<String> = parsed.values("include").into_iter().map(str::to_owned).collect();
    let exclude: Vec<String> = parsed.values("exclude").into_iter().map(str::to_owned).collect();

    if !packages.iter().chain(&include).chain(&exclude).all(|value| plain(value)) {
        return None;
    }

    let flags = Flags {
        dev: parsed.flag("dev"),
        exit_code: parsed.flag("exit-code"),
        no_security: parsed.flag("no-security"),
        peer: parsed.flag("peer"),
        prerelease: parsed.flag("prerelease"),
        prod: parsed.flag("prod"),
        exclude,
        include,
        format: match parsed.value("format") {
            None => None,
            Some("table") => Some(Format::Table),
            Some("json") => Some(Format::Json),
            Some("minimal") => Some(Format::Minimal),
            Some(_) => return None,
        },
        target: match parsed.value("target") {
            None => None,
            Some("latest") => Some(Target::Latest),
            Some("minor") => Some(Target::Minor),
            Some("patch") => Some(Target::Patch),
            Some(_) => return None,
        },
        packages,
    };

    // cerebro rejects the pair with an error of its own.
    (!(flags.dev && flags.prod)).then_some(flags)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens(list: &[&str]) -> Vec<String> {
        list.iter().map(|item| (*item).to_owned()).collect()
    }

    #[test]
    fn the_flags_and_packages_this_port_answers_parse() {
        let flags = parse(&tokens(&[
            "check",
            "react",
            "--format",
            "json",
            "-t",
            "patch",
            "--include",
            "@a/*",
            "--exclude",
            "x",
            "--exclude",
            "y",
            "-D",
            "--exit-code",
            "--no-security",
            "--peer",
            "--prerelease",
        ]))
        .expect("parses");

        assert_eq!(
            flags,
            Flags {
                dev: true,
                exit_code: true,
                no_security: true,
                peer: true,
                prerelease: true,
                exclude: vec!["x".into(), "y".into()],
                include: vec!["@a/*".into()],
                format: Some(Format::Json),
                target: Some(Target::Patch),
                packages: vec!["react".into()],
                ..Flags::default()
            }
        );
        assert!(parse(&tokens(&["c"])).is_some());
        assert!(parse(&tokens(&["outdated", "--format", "json", "calm"])).is_some());
        assert!(parse(&tokens(&["check", "--prod", "calm"])).is_some());
        assert!(parse(&tokens(&["check", "--format", "table", "calm"])).is_some());
        // The tree reads both spellings of a value the same way Node does.
        assert_eq!(parse(&tokens(&["check", "--format=json"])).and_then(|flags| flags.format), Some(Format::Json));
        assert_eq!(parse(&tokens(&["check", "--target=patch"])).and_then(|flags| flags.target), Some(Target::Patch));
        assert_eq!(
            parse(&tokens(&["check", "react", "lodash", "--prod"])).map(|flags| flags.packages),
            Some(vec!["react".to_owned(), "lodash".to_owned()])
        );
        assert!(parse(&tokens(&["check", "-DP"])).is_none());
        // A value written with `=` for a repeated option is one word, and the next option ends the list.
        assert_eq!(
            parse(&tokens(&["check", "--include=a", "--exclude=b", "--include=c"]))
                .map(|flags| (flags.include, flags.exclude)),
            Some((vec!["a".to_owned(), "c".to_owned()], vec!["b".to_owned()]))
        );
    }

    #[test]
    fn everything_else_is_left_to_node() {
        for rest in [
            &["--ai"][..],
            &["--ai-type", "impact"],
            &["--security-config"],
            &["--sync"],
            // The flag changes nothing in Node today; whatever Node does with it later stays Node's.
            &["--include-internal"],
            &["--exclude=a", "b"],
            &["--format", "json", "--frobnicate"],
            &["--frobnicate", "react"],
            &["-Dt=patch"],
            &["-y="],
            &["--cwd", "."],
            &["--format", "json", "--formt", "table"],
            &["react", "--", "lodash"],
            &["--exclude", "a", "react"],
            &["-D", "--dev"],
            &["-t", "minor", "--target=patch"],
            &["-tt", "minor"],
            &["--security"],
            &["--no-security", "--security"],
            &["--security", "--no-security"],
            &["--no-security", "--format", "json", "--security"],
            &["-D", "--D"],
            &["--dev", "--D"],
            &["--t", "patch", "--target=latest"],
            &["--exit-code=false"],
            &["--format", "xml"],
            &["--format"],
            &["--target", "bad"],
            &["--dev", "--prod"],
            &["-D", "-P"],
            &["--exit-code", "--exit-code"],
            &["--format", "json", "--format", "table"],
            &["--target", "minor", "--target", "patch"],
            &["--include", ""],
            &["--include", "-x"],
            &["--exclude", "a", "b"],
            &["--include", "a", "b"],
            &["--include", "a b"],
            &["--include"],
            &["--no-color"],
            &["--"],
            &["-Dg"],
            &["ré"],
            &["a b"],
        ] {
            let mut list = vec!["check"];

            list.extend_from_slice(rest);

            assert!(parse(&tokens(&list)).is_none(), "{rest:?}");
        }

        assert!(parse(&tokens(&["update"])).is_none());
        assert!(parse(&tokens(&["outdated", "--ai"])).is_none());
        assert!(parse(&tokens(&[])).is_none());
    }
}
