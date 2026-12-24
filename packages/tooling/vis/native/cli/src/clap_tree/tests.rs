use std::collections::BTreeMap;

use super::*;
use crate::manifest::{Manifest, Routed};

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|word| (*word).to_owned()).collect()
}

/// A command as the manifest writes one, so a test does not depend on what the real commands declare today.
fn command(json: &str) -> manifest::Command {
    serde_json::from_str(json).expect("test command parses")
}

fn option_json(name: &str, kind: &str, extra: &str) -> String {
    format!(r#"{{"name":"{name}","type":"{kind}"{extra}}}"#)
}

/// A strict command (no positional) with the given option definitions.
fn strict(options: &[String]) -> manifest::Command {
    command(&format!(r#"{{"name":"probe","options":[{}]}}"#, options.join(",")))
}

fn globals() -> Vec<OptionDef> {
    Manifest::load().global_options
}

fn outcome(command: &manifest::Command, tokens: &[&str]) -> Outcome {
    parse_command(command, &globals(), &words(tokens))
}

fn rejected(command: &manifest::Command, tokens: &[&str]) -> String {
    match outcome(command, tokens) {
        Outcome::Rejected(rejection) => rejection.text,
        other => panic!("{tokens:?} was not rejected: {other:?}"),
    }
}

fn parsed(command: &manifest::Command, tokens: &[&str]) -> Parsed {
    match outcome(command, tokens) {
        Outcome::Parsed(found) => found,
        other => panic!("{tokens:?} did not parse: {other:?}"),
    }
}

fn declines(command: &manifest::Command, tokens: &[&str]) -> bool {
    matches!(outcome(command, tokens), Outcome::Decline)
}

fn passes_through(command: &manifest::Command, tokens: &[&str]) -> bool {
    matches!(outcome(command, tokens), Outcome::Passthrough)
}

/// The listing's own options, as the manifest declares them.
fn list() -> manifest::Command {
    let manifest = Manifest::load();

    manifest.commands.into_iter().find(|command| command.name == "list" && command.command_path.is_empty()).unwrap()
}

#[test]
fn every_command_builds_a_tree_clap_accepts() {
    let manifest = Manifest::load();

    assert_eq!(manifest.commands.len(), 144, "a new command: check it builds, and update the count");

    for command in &manifest.commands {
        let globals = if command.lean { &manifest.lean_global_options } else { &manifest.global_options };
        let tree = build(command, globals).unwrap_or_else(|| panic!("{} has no tree", command.path_string()));

        // Positional ids are prefixed: `dlx` has an option and a positional that are both `package`.
        tree.debug_assert();
    }
}

/// The whole tree of the CLI, groups and leaves nested by path, which is the shape the full parser would have.
fn nest(prefix: &[&str], leaves: &BTreeMap<Vec<String>, Command>) -> Vec<Command> {
    let mut next: Vec<&str> = leaves
        .keys()
        .filter(|path| path.len() > prefix.len() && path.iter().zip(prefix).all(|(left, right)| left == right))
        .map(|path| path[prefix.len()].as_str())
        .collect();

    next.dedup();

    next.into_iter()
        .map(|word| {
            let path: Vec<&str> = prefix.iter().copied().chain([word]).collect();
            let own = leaves.get(&path.iter().map(|word| (*word).to_owned()).collect::<Vec<_>>());
            let base = own.cloned().unwrap_or_else(|| Command::new(word.to_owned()));
            let children = nest(&path, leaves);

            base.subcommands(children)
        })
        .collect()
}

#[test]
fn the_whole_tree_of_the_cli_is_consistent() {
    let manifest = Manifest::load();
    let leaves: BTreeMap<Vec<String>, Command> = manifest
        .commands
        .iter()
        .map(|command| {
            let globals = if command.lean { &manifest.lean_global_options } else { &manifest.global_options };
            let path = command.path().into_iter().map(str::to_owned).collect();
            let tree = build(command, globals).expect("tree builds").name(command.name.clone());

            (path, tree)
        })
        .collect();

    let root = Command::new("vis").subcommands(nest(&[], &leaves));

    root.debug_assert();
}

#[test]
fn every_option_and_alias_of_the_manifest_is_known_to_the_tree() {
    let manifest = Manifest::load();

    for command in &manifest.commands {
        let globals = if command.lean { &manifest.lean_global_options } else { &manifest.global_options };
        let tree = build(command, globals).unwrap();

        for definition in command.options.iter().flatten() {
            let arg = tree.get_arguments().find(|arg| arg.get_id() == definition.name.as_str());

            assert!(arg.is_some(), "{} --{}", command.path_string(), definition.name);
            assert_eq!(arg.unwrap().get_short().map(String::from), definition.alias, "{}", definition.name);
        }
    }
}

#[test]
fn the_listing_takes_its_declared_flags() {
    let list = list();

    assert!(is_strict(&list));

    let found = parsed(&list, &["--json"]);

    assert!(found.flag("json"));
    assert_eq!(found.passed(), ["json"]);

    let found = parsed(&list, &["--format", "table"]);

    assert_eq!(found.value("format"), Some("table"));
    assert_eq!(parsed(&list, &["--format=json"]).value("format"), Some("json"));
    assert!(parsed(&list, &[]).passed().is_empty());
    assert!(!parsed(&list, &[]).flag("json"));
}

#[test]
fn a_repeated_option_keeps_the_last_value() {
    let list = list();

    assert_eq!(parsed(&list, &["--format", "json", "--format", "table"]).value("format"), Some("table"));
    assert!(parsed(&list, &["--json", "--json"]).flag("json"));
}

#[test]
fn a_flag_and_its_no_twin_override_each_other() {
    let probe = strict(&[option_json("cache", "boolean", ""), option_json("no-cache", "boolean", "")]);

    assert!(parsed(&probe, &["--cache", "--no-cache"]).flag("no-cache"));
    assert!(!parsed(&probe, &["--cache", "--no-cache"]).flag("cache"));
    assert!(parsed(&probe, &["--no-cache", "--cache"]).flag("cache"));
    assert!(!parsed(&probe, &["--no-cache", "--cache"]).flag("no-cache"));
}

#[test]
fn a_one_letter_alias_is_a_short_flag_a_cluster_member_and_a_long_option() {
    let list = list();

    for shape in [&["-v"][..], &["--v"], &["-vq"], &["-q", "-v"]] {
        assert!(matches!(outcome(&list, shape), Outcome::Parsed(_)), "{shape:?}");
    }

    assert_eq!(parsed(&list, &["-vq"]).passed(), ["quiet", "verbose"]);
}

#[test]
fn a_multiple_option_takes_every_word_up_to_the_next_option() {
    let list = list();

    for shape in [&["--tag", "a", "b"][..], &["--tag", "a", "b", "--json"], &["--exclude", "x", "y"]] {
        assert!(matches!(outcome(&list, shape), Outcome::Parsed(_)), "{shape:?}");
    }

    assert_eq!(parsed(&list, &["--tag", "a", "b", "--json"]).passed(), ["json", "tag"]);
}

#[test]
fn a_multiple_option_with_an_inline_value_goes_to_node() {
    let list = list();

    // Node takes `b` as a second tag, which `clap` does not, so the word would look unknown.
    assert!(declines(&list, &["--tag=a", "b"]));
    assert!(declines(&list, &["--tag=a", "b", "--jsn"]));
    assert!(declines(&list, &["--tag=a", "5"]));
    assert!(declines(&list, &["--tag=a", "-5"]));
}

#[test]
fn a_multiple_option_with_an_inline_value_and_no_word_after_it_parses() {
    let list = list();

    // Nothing follows for Node to add to the list, so both parsers read the same.
    assert_eq!(parsed(&list, &["--tag=a"]).values("tag"), ["a"]);
    assert_eq!(parsed(&list, &["--tag=a", "--json"]).values("tag"), ["a"]);
    assert_eq!(parsed(&list, &["--tag=a", "--tag=b"]).values("tag"), ["a", "b"]);
    assert_eq!(parsed(&list, &["--tag", "a", "--tag=b"]).values("tag"), ["a", "b"]);
}

#[test]
fn a_negative_number_is_a_value_and_a_dash_led_word_is_not() {
    let probe = strict(&[option_json("count", "number", ""), option_json("name", "string", "")]);

    assert_eq!(parsed(&probe, &["--count", "-5"]).value("count"), Some("-5"));
    assert_eq!(parsed(&probe, &["--count=-5"]).value("count"), Some("-5"));
    // Node reads `-x` as an option here, so the option gets no value and `-x` is unknown. That is an error to report
    // in Node's words, so the tree leaves it to Node.
    // `--name` takes no value from `-x`, Node reads `-x` as the first unknown token and the option as given with
    // none; `clap` calls that a missing value, so the tree leaves the shape to Node.
    assert!(declines(&probe, &["--name", "-x"]));
    assert!(declines(&probe, &["--name", "--count", "1"]));
    // Any dash-and-digit word is a value to Node, a number only to `clap`.
    assert_eq!(parsed(&probe, &["--name", "-5"]).value("name"), Some("-5"));
    assert!(declines(&probe, &["--name", "-5abc"]));
    assert_eq!(rejected(&probe, &["-5"]), "Found unknown argument \"-5\"");
}

#[test]
fn an_unknown_option_is_rejected_in_nodes_words_with_its_suggestion() {
    let list = list();

    assert_eq!(rejected(&list, &["--jsn"]), "Found unknown option \"--jsn\", did you mean --json?");
    assert_eq!(rejected(&list, &["--JSON"]), "Found unknown option \"--JSON\", did you mean --json?");
    assert_eq!(rejected(&list, &["--frobnicate"]), "Found unknown option \"--frobnicate\"");
    // Neither an abbreviation nor a case-folded name is a known option.
    assert_eq!(rejected(&list, &["--j"]), "Found unknown option \"--j\"");
    assert_eq!(rejected(&list, &["--jsn=1"]), "Found unknown option \"--jsn=1\"");
    // The global options are no suggestion.
    assert_eq!(rejected(&list, &["--verbos"]), "Found unknown option \"--verbos\"");
}

#[test]
fn an_unknown_word_or_short_flag_is_an_unknown_argument() {
    let list = list();

    assert_eq!(rejected(&list, &["extra"]), "Found unknown argument \"extra\"");
    assert_eq!(rejected(&list, &["-x"]), "Found unknown argument \"-x\"");
    assert_eq!(rejected(&list, &["-5"]), "Found unknown argument \"-5\"");
    // A cluster with a flag the command does not know is one argument, whichever flags it holds.
    assert_eq!(rejected(&list, &["-xyz"]), "Found unknown argument \"-xyz\"");
    // One with a global flag in it is Node's: the flag is read though the token is reported.
    assert!(declines(&list, &["-vx"]));
    assert!(declines(&list, &["-xv"]));
}

#[test]
fn everything_from_the_first_unknown_token_on_is_reported() {
    let list = list();

    // Known flags before it are not listed; the known one after it is, as Node's parser stops at the first unknown.
    assert_eq!(
        rejected(&list, &["--json", "--jsn", "--json", "extra", "--format", "table"]),
        "Found unknown option \"--jsn\", did you mean --json?\n\
         Found unknown option \"--json\", did you mean --json?\n\
         Found unknown argument \"extra\"\n\
         Found unknown option \"--format\", did you mean --format?\n\
         Found unknown argument \"table\""
    );
    assert_eq!(
        rejected(&list, &["extra", "--jsn"]),
        "Found unknown argument \"extra\"\nFound unknown option \"--jsn\", did you mean --json?"
    );
    // A word that is the value of an option is not unknown, the next one is.
    assert_eq!(rejected(&list, &["--format", "json", "extra"]), "Found unknown argument \"extra\"");
}

#[test]
fn a_bare_terminator_is_an_unknown_option_on_a_command_without_a_positional() {
    let list = list();

    assert_eq!(rejected(&list, &["--"]), "Found unknown option \"--\"");
    assert_eq!(
        rejected(&list, &["--json", "--", "--frobnicate", "x"]),
        "Found unknown option \"--\"\nFound unknown option \"--frobnicate\"\nFound unknown argument \"x\""
    );
    // A `--` after an unknown option replaces what Node has collected, which is not the tail of the arguments.
    assert!(declines(&list, &["--jsn", "--"]));
    assert!(declines(&list, &["--jsn", "x", "--", "y"]));
    // A word with one dash and another dash in its name ends the unknown option's run in Node.
    assert!(declines(&list, &["--jsn", "-dry-run"]));
    assert!(declines(&list, &["--jsn", "x", "-a-b"]));
    assert_eq!(
        rejected(&list, &["--jsn", "-k=a-b"]),
        "Found unknown option \"--jsn\", did you mean --json?\nFound unknown argument \"-k=a-b\""
    );
    assert_eq!(
        rejected(&list, &["extra", "-dry-run"]),
        "Found unknown argument \"extra\"\nFound unknown argument \"-dry-run\""
    );
    assert_eq!(rejected(&list, &["extra", "--"]), "Found unknown argument \"extra\"\nFound unknown option \"--\"");
}

#[test]
fn a_short_cluster_with_an_equals_sign_goes_to_node() {
    let list = list();

    // Node reads each letter of the cluster as a flag and drops the rest; `clap` reads an unknown word.
    for shape in [&["-q="][..], &["-qx=y"], &["-xq=y"], &["--json", "-qo=s"]] {
        assert!(declines(&list, shape), "{shape:?}");
    }

    // A cluster with no flag the command knows is one unknown word.
    assert_eq!(rejected(&list, &["-k=a"]), "Found unknown argument \"-k=a\"");
}

#[test]
fn a_flag_with_a_value_node_drops_goes_to_node() {
    let probe = strict(&[
        option_json("force", "boolean", ""),
        option_json("dry-run", "boolean", ""),
        option_json("count", "number", ""),
        option_json("name", "string", ""),
    ]);

    // Node takes `true`, `false`, `0` and `1` after a flag, and any inline value, out of the arguments, wherever the
    // flag stands; a name with a dash in it is not read that way.
    for shape in [
        &["--force", "true"][..],
        &["--force", "false", "--dry-run"],
        &["--force", "0"],
        &["--force", "1", "extra"],
        &["extra", "--force", "1"],
        &["--zz", "--force", "1"],
        &["-force", "true"],
        &["--force=x"],
        &["--zz", "--force=1"],
        &["--count", "1", "--5"],
        &["--5"],
    ] {
        assert!(declines(&probe, shape), "{shape:?}");
    }

    assert_eq!(rejected(&probe, &["--dry-run", "true"]), "Found unknown argument \"true\"");
    assert_eq!(rejected(&probe, &["--force", "yes"]), "Found unknown argument \"yes\"");
    assert_eq!(rejected(&probe, &["--name", "1", "--zz"]), "Found unknown option \"--zz\"");
    assert_eq!(rejected(&probe, &["-5"]), "Found unknown argument \"-5\"");

    // Without a number option `--5` is just an unknown option.
    let flags = strict(&[option_json("force", "boolean", "")]);

    assert_eq!(rejected(&flags, &["--5"]), "Found unknown option \"--5\"");
}

#[test]
fn a_shape_clap_rejects_and_node_accepts_goes_to_node() {
    let list = list();

    for shape in
        [&["--format"][..], &["--format", "--json"], &["--json=1"], &["--json=false"], &["--verbose=1"], &["--tag"]]
    {
        assert!(declines(&list, shape), "{shape:?}");
    }
}

#[test]
fn a_short_cluster_with_the_flag_of_a_valued_option_goes_to_node() {
    let probe =
        strict(&[option_json("name", "string", r#","alias":"n""#), option_json("flag", "boolean", r#","alias":"f""#)]);

    assert!(declines(&probe, &["-fn"]));
    assert!(declines(&probe, &["-nf"]));
    assert!(declines(&probe, &["-n=x"]));
    assert_eq!(parsed(&probe, &["-n", "x", "-f"]).value("name"), Some("x"));
    assert_eq!(parsed(&probe, &["-f"]).passed(), ["flag"]);
}

#[test]
fn a_report_that_needs_javascript_string_rules_goes_to_node() {
    let list = list();

    assert!(declines(&list, &["--jsön"]));
    // Only a token that is an option needs them; a word is printed as typed.
    assert_eq!(rejected(&list, &["ärgument"]), "Found unknown argument \"ärgument\"");
}

#[test]
fn a_command_with_a_positional_leaves_the_tokens_it_does_not_know_to_its_handler() {
    let probe = command(&format!(
        r#"{{"name":"probe","argument":{{"name":"target","type":"string"}},"passthrough":true,"options":[{}]}}"#,
        option_json("json", "boolean", "")
    ));

    assert!(!is_strict(&probe));
    assert_eq!(parsed(&probe, &["build", "--json"]).passed(), ["json", "positional:target"]);

    for shape in [&["--frobnicate"][..], &["a", "b"], &["-x"], &["--jsn"]] {
        assert!(passes_through(&probe, shape), "{shape:?}");
    }

    // A shape that is no unknown token but one `clap` refuses (`--format` with no value) is not judged either.
    let valued = command(&format!(
        r#"{{"name":"probe","argument":{{"name":"target","type":"string"}},"passthrough":true,"options":[{}]}}"#,
        option_json("format", "string", "")
    ));

    assert!(declines(&valued, &["--format"]));
}

#[test]
fn a_command_whose_handler_reads_the_unknown_tokens_is_tolerant_without_a_positional() {
    // `passthrough` is the manifest's word; a positional alone makes a command tolerant as well.
    let flagged = command(r#"{"name":"probe","passthrough":true}"#);
    let positional = command(r#"{"name":"probe","argument":{"name":"target","type":"string"}}"#);
    let neither = command(r#"{"name":"probe"}"#);

    assert!(!is_strict(&flagged));
    assert!(!is_strict(&positional));
    assert!(is_strict(&neither));

    for tolerant in [&flagged, &positional] {
        assert!(passes_through(tolerant, &["--frobnicate"]));
        assert!(passes_through(tolerant, &["--debug", "--frobnicate"]));
    }

    // A tolerant command never prints an error, whatever the tokens: no shape of an unknown token is a rejection.
    for shape in [&["--zzz"][..], &["zzz"], &["-zzz"], &["--"], &["--zzz", "--json", "x"], &["--ZZZ=1"], &["--ärger"]]
    {
        assert!(!matches!(outcome(&flagged, shape), Outcome::Rejected(_)), "{shape:?}");
    }
}

#[test]
fn every_command_is_strict_or_tolerant_as_the_manifest_says() {
    let manifest = Manifest::load();
    let mut tolerant = 0;

    assert_eq!(manifest.commands.len(), 144);

    for command in &manifest.commands {
        let path = command.path_string();

        assert_eq!(is_strict(command), !command.passthrough, "{path}");

        // A positional is what makes cerebro tolerant, so the generator must have flagged it.
        if command.argument.is_some() || !command.arguments.is_empty() {
            assert!(command.passthrough, "{path} has a positional");
        }

        tolerant += usize::from(command.passthrough);
    }

    // 46 commands declare a positional, and the ten that read `rawUnknown` are among them.
    assert_eq!(tolerant, 46);

    for name in ["create", "exec", "generate", "pm", "remove", "run", "secrets", "unlink", "why", "x"] {
        let command = manifest.by_key(name).unwrap();

        assert!(command.passthrough, "{name}");
    }
}

#[test]
fn a_token_no_command_knows_is_an_error_for_a_strict_command_and_a_hand_over_for_a_tolerant_one() {
    let manifest = Manifest::load();

    for command in &manifest.commands {
        let path = command.path();
        let result = parse(&path, &words(&["--no-such-option-anywhere"]));

        if command.passthrough {
            assert!(matches!(result, Outcome::Passthrough), "{path:?} must hand over: {result:?}");
        } else {
            match result {
                Outcome::Rejected(rejection) => {
                    assert_eq!(rejection.text, "Found unknown option \"--no-such-option-anywhere\"", "{path:?}");
                }
                other => panic!("{path:?} must reject: {other:?}"),
            }
        }
    }
}

#[test]
fn the_table_of_strict_and_tolerant_commands() {
    // (command path, tokens, what Node does with them)
    let table: [(&[&str], &[&str], Option<&str>); 14] = [
        // Strict: Node's error, in Node's words.
        (&["list"], &["--frobnicate"], Some("Found unknown option \"--frobnicate\"")),
        (&["graph"], &["extra"], Some("Found unknown argument \"extra\"")),
        (&["status"], &["--zzz", "word"], Some("Found unknown option \"--zzz\"\nFound unknown argument \"word\"")),
        (&["clean"], &["-x"], Some("Found unknown argument \"-x\"")),
        (&["cache", "list"], &["--nope"], Some("Found unknown option \"--nope\"")),
        (&["doctor"], &["--nope=1"], Some("Found unknown option \"--nope=1\"")),
        // Tolerant: the handler reads what the tree does not know.
        (&["run"], &["--frobnicate"], None),
        (&["exec"], &["--frobnicate", "x"], None),
        (&["create"], &["--template", "x", "--zzz"], None),
        (&["why"], &["a", "b", "--zzz"], None),
        (&["check"], &["--zzz"], None),
        (&["pm"], &["list", "--depth", "0", "--zzz"], None),
        (&["secrets"], &["--zzz"], None),
        (&["cache", "hash"], &["--zzz"], None),
    ];

    for (path, tokens, expected) in table {
        let result = parse(path, &words(tokens));

        match (expected, result) {
            (Some(text), Outcome::Rejected(rejection)) => assert_eq!(rejection.text, text, "{path:?} {tokens:?}"),
            (None, Outcome::Passthrough) => {}
            (_, other) => panic!("{path:?} {tokens:?}: {other:?}"),
        }
    }
}

#[test]
fn a_tolerant_command_answers_what_it_knows_and_hands_over_only_what_it_does_not() {
    // `why` takes one word as its positional and the options it declares; those are no unknown tokens.
    assert!(matches!(parse(&["why"], &words(&["a"])), Outcome::Parsed(_)));
    assert!(matches!(parse(&["why"], &words(&["a", "--dev"])), Outcome::Parsed(_)));
    // A second word is one more token for the handler (`rawUnknown`), as an option the command lacks is.
    assert!(matches!(parse(&["why"], &words(&["a", "b"])), Outcome::Passthrough));
    assert!(matches!(parse(&["why"], &words(&["a", "--zzz"])), Outcome::Passthrough));
    // A shape `clap` refuses for another reason is a decline, not an unknown token.
    assert!(matches!(parse(&["run"], &words(&["--parallel"])), Outcome::Decline));
}

#[test]
fn a_multiple_positional_takes_every_word() {
    let probe = command(r#"{"name":"probe","argument":{"name":"files","type":"string","multiple":true}}"#);

    assert_eq!(parsed(&probe, &["a", "b", "c"]).passed(), ["positional:files"]);
}

#[test]
fn a_redeclared_global_option_is_the_commands_own() {
    // `secrets` declares `--quiet` itself; the global one must not clash with it.
    let probe = strict(&[option_json("quiet", "boolean", r#","alias":"q""#)]);

    assert!(parsed(&probe, &["-q"]).flag("quiet"));
    assert!(parsed(&probe, &["--verbose"]).flag("verbose"));
}

#[test]
fn the_name_of_an_unknown_command_or_a_group_builds_nothing() {
    assert!(matches!(parse(&["nope"], &[]), Outcome::Decline));
    assert!(matches!(parse(&["cache"], &[]), Outcome::Decline));
    assert!(matches!(parse(&["list"], &words(&["--json"])), Outcome::Parsed(_)));
    assert!(matches!(parse(&["list"], &words(&["--jsn"])), Outcome::Rejected(_)));
}

#[test]
fn a_global_option_after_the_unknown_token_goes_to_node() {
    let list = list();

    // Node reads `--debug` wherever it stands, and traces the run when it is there.
    for shape in [
        &["--jsn", "--debug"][..],
        &["extra", "--cwd", "."],
        &["--jsn", "-q"],
        &["--jsn", "-vq"],
        &["--jsn", "--v"],
        &["--", "--verbose"],
    ] {
        assert!(declines(&list, shape), "{shape:?}");
    }

    // A word that only looks like one is no global.
    assert_eq!(
        rejected(&list, &["--jsn", "--debugger"]),
        "Found unknown option \"--jsn\", did you mean --json?\nFound unknown option \"--debugger\""
    );
}

#[test]
fn a_rejection_names_what_was_given_before_the_unknown_token() {
    let list = list();
    let before = |tokens: &[&str]| match outcome(&list, tokens) {
        Outcome::Rejected(rejection) => rejection.before.passed().into_iter().map(str::to_owned).collect::<Vec<_>>(),
        other => panic!("{tokens:?} was not rejected: {other:?}"),
    };

    assert!(before(&["--jsn"]).is_empty());
    assert_eq!(before(&["--json", "--jsn"]), ["json"]);
    assert_eq!(before(&["--debug", "--format=json", "extra", "--json"]), ["debug", "format"]);
    assert_eq!(before(&["--"]), Vec::<String>::new());
}

#[test]
fn the_suggestion_rule_is_cerebros() {
    let names = ["json", "format", "deps", "dep-type", "targets", "target"];

    // The typed text contains the name.
    assert_eq!(
        suggest::unknown_tokens(&words(&["--jsonx"]), &names).unwrap(),
        "Found unknown option \"--jsonx\", did you mean --json?"
    );
    // Within a third of the name's length in edits, and half in length.
    assert_eq!(
        suggest::unknown_tokens(&words(&["--dep"]), &names).unwrap(),
        "Found unknown option \"--dep\", did you mean --deps?"
    );
    // Several: the first, then the rest after `or`, in the order the command declares them.
    assert_eq!(
        suggest::unknown_tokens(&words(&["--targe"]), &names).unwrap(),
        "Found unknown option \"--targe\", did you mean --targets or --target?"
    );
    assert_eq!(suggest::unknown_tokens(&words(&["--zzz"]), &names).unwrap(), "Found unknown option \"--zzz\"");
}

#[test]
fn a_variadic_positional_takes_every_word_before_the_first_unknown_token() {
    // `create` declares one positional, but cerebro hands the template and the project name over as one list.
    let Outcome::Parsed(parsed) = parse_variadic(&["create"], &words(&["vis:library", "--no-agent", "my-lib"])) else {
        panic!("two words and a flag parse");
    };

    assert_eq!(parsed.positionals("template"), ["vis:library", "my-lib"]);
    assert_eq!(parsed.passed(), ["no-agent", "positional:template"]);
    assert!(parsed.flag("no-agent"));

    // The tree of the manifest takes one word, and the second is one more token for the handler.
    assert!(matches!(parse(&["create"], &words(&["vis:library", "my-lib"])), Outcome::Passthrough));

    // The words after a token the command does not know are Node's `rawUnknown`: a hand-over either way.
    assert!(matches!(
        parse_variadic(&["create"], &words(&["vis:library", "--dry-run", "my-lib"])),
        Outcome::Passthrough
    ));
    assert!(matches!(parse_variadic(&["nope"], &words(&["a"])), Outcome::Decline));

    // No word given at all.
    let Outcome::Parsed(parsed) = parse_variadic(&["create"], &words(&["--list"])) else { panic!("a flag parses") };

    assert!(parsed.positionals("template").is_empty());
    assert!(parsed.flag("list"));
}

#[test]
fn a_second_word_after_an_option_does_not_replace_the_positional() {
    let probe = command(
        r#"{"name":"probe","argument":{"name":"target","type":"string"},"passthrough":true,"options":[{"name":"format","type":"string"},{"name":"json","type":"boolean"},{"name":"tag","type":"string","multiple":true}]}"#,
    );

    assert_eq!(parsed(&probe, &["a", "--json"]).positionals("target"), ["a"]);
    assert!(passes_through(&probe, &["a", "b"]));
    assert!(passes_through(&probe, &["a", "--json", "b"]));
    assert!(passes_through(&probe, &["a", "--format=json", "b"]));
    assert!(passes_through(&probe, &["a", "--format", "json", "b"]));
    // A repeated option keeps its last value; the values of a `multiple` one add up.
    assert_eq!(parsed(&probe, &["a", "--format=json", "--format=table"]).value("format"), Some("table"));

    let all = |tokens: &[&str]| -> Vec<String> {
        parsed(&probe, tokens).0.get_many::<String>("tag").unwrap().cloned().collect()
    };

    assert_eq!(all(&["--tag", "a", "--tag", "b"]), ["a", "b"]);
    assert_eq!(all(&["--tag", "a", "b", "--json", "--tag", "c"]), ["a", "b", "c"]);
}

/// `parse_trailing` as the `exec` handler reads it: the command, then every word as it stands.
fn trailing(tokens: &[&str]) -> Outcome {
    parse_trailing(&["exec"], &words(tokens))
}

fn trailing_words(tokens: &[&str]) -> Vec<String> {
    match trailing(tokens) {
        Outcome::Parsed(found) => found.positionals("command").into_iter().map(str::to_owned).collect(),
        other => panic!("{tokens:?} did not parse: {other:?}"),
    }
}

#[test]
fn a_trailing_positional_takes_the_command_and_everything_after_it_as_it_stands() {
    assert_eq!(trailing_words(&["tool"]), ["tool"]);
    assert_eq!(
        trailing_words(&["tool", "--fix", "-x", "a & b", "--y=1", "-1"]),
        ["tool", "--fix", "-x", "a & b", "--y=1", "-1"]
    );
    // An option of the command after the command is the program's word here; the caller decides what Node does with it.
    assert_eq!(trailing_words(&["tool", "-r", "--filter", "a", "--"]), ["tool", "-r", "--filter", "a", "--"]);
    assert_eq!(trailing_words(&["-r", "-c", "tool", "x"]), ["tool", "x"]);
    assert_eq!(trailing_words(&["-r", "--", "tool", "--fix"]), ["tool", "--fix"]);
    assert!(trailing_words(&[]).is_empty());
    assert!(trailing_words(&["-r"]).is_empty());

    let Outcome::Parsed(found) = trailing(&["-r", "--filter", "a", "--", "tool"]) else { panic!("parses") };

    assert!(found.flag("recursive"));
    assert_eq!(found.values("filter"), ["a"]);
    assert_eq!(found.passed(), ["filter", "positional:command", "recursive"]);
}

#[test]
fn a_trailing_positional_leaves_what_comes_before_the_command_to_the_usual_rules() {
    // An option the command does not know before the command is Node's (it reports the missing command).
    assert!(matches!(trailing(&["--frobnicate", "tool"]), Outcome::Passthrough));
    assert!(matches!(trailing(&["-z", "tool"]), Outcome::Passthrough));
    // A shape the two parsers read differently, before the command or as the value of an option that stands before it.
    for shape in
        [&["--filter=a", "tool"][..], &["--parallel", "true", "tool"], &["--parallel=1", "tool"], &["-Fjson", "tool"]]
    {
        assert!(matches!(trailing(shape), Outcome::Decline | Outcome::Passthrough), "{shape:?}");
    }

    // The words after the command are the program's: no shape among them is a hand-over here.
    for shape in [&["tool", "-5abc"][..], &["tool", "--parallel=1"], &["tool", "-Fjson"], &["tool", "--force=x"]] {
        assert!(matches!(trailing(shape), Outcome::Parsed(_)), "{shape:?}");
    }

    assert!(matches!(parse_trailing(&["nope"], &words(&["a"])), Outcome::Decline));
}

#[test]
fn the_words_node_reads_after_a_command_are_the_options_the_command_and_the_lean_entry_declare() {
    let reads = |list: &[&str]| names_an_option(&["exec"], &words(list));

    for word in [
        "-v",
        "-q",
        "-h",
        "-V",
        "-c",
        "-r",
        "-w",
        "-F",
        "-rc",
        "-xv",
        "-c=1",
        "--verbose",
        "--quiet",
        "--debug",
        "--help",
        "--version",
        "--color",
        "--no-color",
        "--runtime",
        "--runtime=bun",
        "--filter=a",
        "--shell-mode",
        "--recursive",
        "--parallel",
        "--reverse",
        "--workspace-root",
        "--no-verbose",
        "--no-recursive",
        "--no-workspace-root=x",
    ] {
        assert!(reads(&[word]), "{word}");
    }

    for word in [
        "a & b",
        "$HOME",
        "*",
        "",
        "-",
        "--",
        "-x",
        "-p",
        "-fix",
        "-1",
        "--fix",
        "--no-cache",
        "--Verbose",
        "--camelCase",
        "--shellMode",
        "--verb",
        "--list=a",
        "src/**/*.ts",
        "--flag=value with spaces",
        "--env-file=x",
    ] {
        assert!(!reads(&[word]), "{word}");
    }

    assert!(reads(&["a", "b", "-v"]));
    assert!(!reads(&[]));
    // A command the manifest does not know reads everything.
    assert!(names_an_option(&["nope"], &words(&["a"])));
}

#[test]
fn every_value_of_a_repeated_option_is_known() {
    let Outcome::Parsed(found) = parse(&["list"], &words(&["--tag", "a", "b", "--json", "--tag", "c"])) else {
        panic!("parses")
    };

    assert_eq!(found.values("tag"), ["a", "b", "c"]);
    assert!(found.values("exclude").is_empty());
}

#[test]
fn the_trailing_tree_of_every_command_with_a_positional_is_one_clap_accepts() {
    let manifest = Manifest::load();

    for command in manifest.commands.iter().filter(|command| command.argument.is_some()) {
        let globals = if command.lean { &manifest.lean_global_options } else { &manifest.global_options };
        let mut command = command.clone();

        command.argument.as_mut().unwrap().multiple = true;
        build_in(&command, globals, true).unwrap().debug_assert();
    }
}
