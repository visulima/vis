//! Every hand-over to Node names its reason and its kind (`R`, `J` or `P`, see `process::Kind`), so no module may call
//! the bare `delegate`: it is private to `process.rs`, and this scan keeps it that way even where a re-export or a
//! `use` would make it compile.

use std::fs;
use std::path::{Path, PathBuf};

fn sources(directory: &Path, found: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(directory).expect("the source directory is readable") {
        let path = entry.expect("a directory entry").path();

        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
}

/// The bare `delegate` calls and imports of `text`: `delegate(` and `process::delegate` not followed by `_because`.
fn bare_delegations(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();

    for (index, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        let mut rest = code;

        while let Some(at) = rest.find("delegate") {
            let before = rest[..at].chars().next_back();
            let after = &rest[at + "delegate".len()..];
            let is_word = before.is_some_and(|c| c.is_alphanumeric() || c == '_');
            let is_call =
                after.starts_with('(') || after.starts_with(';') || after.starts_with(',') || after.starts_with('}');

            if !is_word && is_call {
                found.push((index + 1, line.trim().to_owned()));
            }

            rest = after;
        }
    }

    found
}

#[test]
fn no_module_but_process_calls_the_bare_delegate() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();

    sources(&source, &mut files);

    let offenders: Vec<String> = files
        .iter()
        .filter(|path| path.strip_prefix(&source).is_ok_and(|relative| relative != Path::new("process.rs")))
        .flat_map(|path| {
            let text = fs::read_to_string(path).expect("a source file is UTF-8");

            bare_delegations(&text)
                .into_iter()
                .map(|(line, code)| format!("{}:{line}: {code}", path.strip_prefix(&source).unwrap().display()))
                .collect::<Vec<_>>()
        })
        .collect();

    assert!(
        offenders.is_empty(),
        "hand over through `process::delegate_because(reason, Kind, args)`, never the bare `delegate`:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn the_scan_tells_a_bare_call_from_a_named_one() {
    assert_eq!(bare_delegations("crate::process::delegate(raw);").len(), 1);
    assert_eq!(bare_delegations("use process::delegate;").len(), 1);
    assert_eq!(bare_delegations("None => delegate(raw_args),").len(), 1);
    assert!(bare_delegations("crate::process::delegate_because(\"x\", Kind::Parity, raw);").is_empty());
    assert!(bare_delegations("// crate::process::delegate(raw);").is_empty());
    assert!(bare_delegations("fn delegates_every_other_shape() {}").is_empty());
}

/// The stderr of a run that is handed to Node with `VIS_DEBUG_DECLINE` set and no Node entry to run.
fn decline(args: &[&str]) -> String {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_vis"))
        .args(args)
        .env("VIS_DEBUG_DECLINE", "1")
        .env("VIS_FALLBACK_ENTRY", "/nonexistent/vis-entry.js")
        .env("VIS_NODE", "/nonexistent/node")
        .env("COLUMNS", "80")
        .env("LINES", "24")
        .output()
        .expect("run the binary");

    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn the_debug_decline_line_names_the_kind_next_to_the_reason() {
    // A command Node owns for good is `R`, one the binary has no row for yet is `P`.
    assert!(decline(&["fmt"]).starts_with("vis: handing the run to Node: [R] "), "{}", decline(&["fmt"]));
    assert!(decline(&["release", "publish"]).starts_with("vis: handing the run to Node: [R] "));
    assert!(decline(&["doctor"]).starts_with("vis: handing the run to Node: [P] "), "{}", decline(&["doctor"]));
}

#[test]
fn x_runs_the_users_file_in_node_so_its_hand_overs_are_js() {
    let directory = std::env::temp_dir().join(format!("vis-handover-kinds-x-{}", std::process::id()));

    fs::create_dir_all(&directory).expect("a scratch directory");

    let run = |args: &[&str], entry: Option<&str>| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_vis"));

        command.args(args).current_dir(&directory).env_remove("VIS_FALLBACK_ENTRY");

        if let Some(entry) = entry {
            command.env("VIS_FALLBACK_ENTRY", entry);
        }

        let output = command
            .env("VIS_DEBUG_DECLINE", "1")
            .env("VIS_NODE", "/nonexistent/node")
            .env_remove("VIS_RUNTIME")
            .env_remove("VIS_UNFLAG")
            .env_remove("VIS_AUGMENT_SUBPROCESS")
            .output()
            .expect("run the binary");

        String::from_utf8_lossy(&output.stderr).into_owned()
    };

    // A startup flag (`--node`) is the Node lean path.
    let flags = run(&["x", "--node", "script.js"], Some("/nonexistent/vis-entry.js"));
    // A binary run without the launcher has no preload to hand the file to.
    let preload = run(&["x", "--runtime", "node", "script.js"], None);

    let _ = fs::remove_dir_all(&directory);

    assert!(
        flags.starts_with("vis: handing the run to Node: [J] `x` needs Node's file or runtime resolution"),
        "{flags}"
    );
    assert!(
        preload.starts_with("vis: handing the run to Node: [J] no launcher preload: the binary was run directly"),
        "{preload}"
    );
}

/// The lines `VIS_DECLINE_LOG` collected from one run handed to Node, or `None` when no file was made.
fn decline_log(args: &[&str], set: bool) -> Option<String> {
    let log = std::env::temp_dir().join(format!("vis-decline-log-{}-{set}-{}.tsv", std::process::id(), args.join("-")));

    let _ = fs::remove_file(&log);

    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_vis"));

    command
        .args(args)
        .env("VIS_FALLBACK_ENTRY", "/nonexistent/vis-entry.js")
        .env("VIS_NODE", "/nonexistent/node")
        .env("VIS_PARITY_DECLINE", "1");

    if set {
        command.env("VIS_DECLINE_LOG", &log);
    } else {
        command.env_remove("VIS_DECLINE_LOG");
    }

    command.output().expect("run the binary");

    let text = fs::read_to_string(&log).ok();

    let _ = fs::remove_file(&log);

    text
}

#[test]
fn a_hand_over_appends_its_command_kind_and_reason_to_the_decline_log() {
    let ruled = decline_log(&["fmt"], true).expect("a log for `fmt`");
    let parity = decline_log(&["doctor"], true).expect("a log for `doctor`");
    let grouped = decline_log(&["release", "publish"], true).expect("a log for `release publish`");

    assert!(ruled.starts_with("fmt\tR\t") && ruled.ends_with('\n') && ruled.lines().count() == 1, "{ruled}");
    assert!(parity.starts_with("doctor\tP\t") && parity.lines().count() == 1, "{parity}");
    assert!(grouped.starts_with("release publish\tR\t"), "{grouped}");
}

#[test]
fn nothing_is_logged_when_the_variable_is_unset() {
    assert_eq!(decline_log(&["fmt"], false), None);
}
