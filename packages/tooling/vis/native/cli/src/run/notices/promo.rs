//! The sponsor line (`src/util/sponsor.ts`) and the MCP promo (`src/util/mcp-promote.ts`): two notices shown at most once
//! in 14 days after a successful run, each remembered by one number in its state file.

use std::path::{Path, PathBuf};

use serde_json::Value;

use super::state::{self, Json, Object, Read};
use super::style::{bold, cyan, dim, magenta};

/// `SPONSOR_INTERVAL_MS` and `MCP_PROMOTE_INTERVAL_MS`.
const INTERVAL_MS: i64 = 14 * 24 * 60 * 60 * 1000;

const SPONSOR_FILE: &str = "sponsor.json";
const SPONSOR_URL: &str = "https://github.com/sponsors/prisis";
const MCP_FILE: &str = "mcp-promote.json";
const VIS_MCP_PACKAGE: &str = "@visulima/vis-mcp";

/// What a notice step decided.
pub(super) enum Decision {
    Quiet,
    /// The text for standard error, and the new text of the state file.
    Show {
        text: String,
        file: String,
    },
    /// A state file or a config this code does not reproduce: Node runs the step.
    NeedsNode,
}

/// The time the notice was last shown: `None` when that cannot be told (Node reads the file, this code does not).
fn last_shown(directory: &Path, file: &str) -> Option<i64> {
    match state::read(directory, file) {
        // No file is `{ lastShown: 0 }`.
        Read::Missing => Some(0),
        Read::Object(object) => object.int("lastShown"),
        Read::Odd => None,
    }
}

fn shown_now(now: i64) -> String {
    Object::from_entries([("lastShown", Json::Int(now))]).to_text()
}

/// `showSponsorNotice`, from the rate limit on (the caller has made the other checks).
pub(super) fn sponsor(directory: &Path, now: i64) -> Decision {
    let Some(shown) = last_shown(directory, SPONSOR_FILE) else { return Decision::NeedsNode };

    if now - shown < INTERVAL_MS {
        return Decision::Quiet;
    }

    Decision::Show {
        text: format!(
            "\n{} {} {}\n{}\n",
            magenta("♥"),
            bold("Enjoying visulima?"),
            dim(&format!("Consider sponsoring at {SPONSOR_URL}")),
            dim("   Hide this with VIS_NO_SPONSOR=1 or sponsor.enabled = false in vis.config.ts"),
        ),
        file: shown_now(now),
    }
}

/// `showMcpPromote`, from the rate limit on (the caller has made the other checks).
pub(super) fn mcp(directory: &Path, home: &Path, now: i64) -> Decision {
    let Some(shown) = last_shown(directory, MCP_FILE) else { return Decision::NeedsNode };

    if now - shown < INTERVAL_MS {
        return Decision::Quiet;
    }

    let target = match first_unconfigured(home) {
        Detected::Target(target) => target,
        // Either no AI CLI is installed, or every one that is has vis-mcp wired in: nothing to nudge about, and no state.
        Detected::None => return Decision::Quiet,
        Detected::Unsure => return Decision::NeedsNode,
    };

    Decision::Show {
        text: format!(
            "\n{} {}\n   {}\n   {}\n",
            cyan("✨"),
            bold(&format!("vis ships an MCP server for {}.", target.display_name)),
            target.install_command,
            dim("Hide this with VIS_NO_MCP_PROMOTE=1 or mcpPromote: { enabled: false } in vis.config.ts"),
        ),
        file: shown_now(now),
    }
}

struct Target {
    display_name: &'static str,
    install_command: String,
}

enum Detected {
    Target(Target),
    None,
    /// A config this code cannot read the way Node does.
    Unsure,
}

/// What one AI CLI's detector found.
enum Probe {
    /// Not installed, or it has vis-mcp: not a target.
    Skip,
    Target(Target),
    /// Its config is not one this code reads the way Node does.
    Unsure,
}

/// `detectAiClis` and the search for the first CLI that is installed and has no vis-mcp entry. The CLIs are looked at in
/// Node's order and the search stops at the first target, so a config after it is never read (Node reads it, and
/// ignores what it finds).
fn first_unconfigured(home: &Path) -> Detected {
    let detectors: [fn(&Path) -> Probe; 6] = [claude_code, cursor, windsurf, continue_dev, zed, cline];

    for detect in detectors {
        match detect(home) {
            Probe::Target(target) => return Detected::Target(target),
            Probe::Skip => {}
            Probe::Unsure => return Detected::Unsure,
        }
    }

    Detected::None
}

/// The `mcpServers`-like key of the JSON file at `path` (`readJsonSafe` then `config?.key`). `Ok(None)` when the file
/// cannot be read (Node reads nothing either) or has no such key; `Err(())` when it is not JSON this code reads.
fn servers(path: &Path, key: &str) -> Result<Option<Value>, ()> {
    let Ok(bytes) = std::fs::read(path) else { return Ok(None) };
    let mut document: serde_json::Map<String, Value> = match serde_json::from_slice::<Value>(&bytes) {
        Ok(Value::Object(map)) => map,
        // A JSON value that is no object has no such key.
        Ok(_) => return Ok(None),
        Err(_) => return Err(()),
    };

    Ok(document.remove(key))
}

/// `String(value)` of a JSON value, as far as it can hold the text this code looks for: a string is itself, `null` is empty,
/// an array is its items joined by commas, and a number, a boolean or an object is text that cannot contain it.
fn javascript_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        Value::Array(list) => list.iter().map(javascript_text).collect::<Vec<_>>().join(","),
        Value::Object(_) => "[object Object]".to_owned(),
        Value::Bool(_) | Value::Number(_) => String::new(),
    }
}

/// `mapHasVisMcp` (`with_name` false) and `arrayHasVisMcp` (`true`) over the entries of an object or an array. `None` for an
/// entry this code does not read the way JavaScript does.
fn entries_have_vis_mcp(value: &Value, with_name: bool) -> Option<bool> {
    let entries: Vec<&Value> = match value {
        Value::Object(map) if !with_name => map.values().collect(),
        Value::Array(list) => list.iter().collect(),
        _ => return Some(false),
    };

    for entry in entries {
        let Value::Object(record) = entry else { continue };
        let command = match record.get("command") {
            Some(Value::String(command)) => command.as_str(),
            _ => "",
        };
        // `args.join(" ")`: an item is turned into text as JavaScript does (`null` is empty, an array is joined by commas).
        let args = match record.get("args") {
            Some(Value::Array(list)) => list.iter().map(javascript_text).collect::<Vec<_>>().join(" "),
            _ => String::new(),
        };
        let name = match record.get("name") {
            Some(Value::String(name)) if with_name => name.as_str(),
            _ => "",
        };
        let haystack = if with_name { format!("{command} {args} {name}") } else { format!("{command} {args}") };

        if haystack.contains(VIS_MCP_PACKAGE) || haystack.contains("vis-mcp") {
            return Some(true);
        }
    }

    Some(false)
}

/// The detector of an AI CLI that keeps its servers under `key` of the JSON file `config`.
fn detect(
    installed: bool,
    config: &Path,
    key: &str,
    both_shapes: bool,
    display_name: &'static str,
    install_command: String,
) -> Probe {
    if !installed {
        return Probe::Skip;
    }

    let configured = match servers(config, key) {
        Ok(None) => Some(false),
        Ok(Some(value)) => entries_have_vis_mcp(&value, false).and_then(|found| {
            if found || !both_shapes {
                Some(found)
            } else {
                entries_have_vis_mcp(&value, true)
            }
        }),
        Err(()) => None,
    };

    match configured {
        Some(true) => Probe::Skip,
        Some(false) => Probe::Target(Target { display_name, install_command }),
        None => Probe::Unsure,
    }
}

fn wired(package_suffix: &str) -> String {
    format!("\"vis\": {{ \"command\": \"npx\", \"args\": [\"-y\", \"{VIS_MCP_PACKAGE}{package_suffix}\"] }}")
}

fn claude_code(home: &Path) -> Probe {
    let config = home.join(".claude.json");

    detect(
        home.join(".claude").exists() || config.exists(),
        &config,
        "mcpServers",
        false,
        "Claude Code",
        format!("claude mcp add vis -- npx -y {VIS_MCP_PACKAGE}@latest"),
    )
}

fn cursor(home: &Path) -> Probe {
    detect(
        home.join(".cursor").exists(),
        &home.join(".cursor").join("mcp.json"),
        "mcpServers",
        false,
        "Cursor",
        format!("Add to ~/.cursor/mcp.json: {}", wired("@latest")),
    )
}

fn windsurf(home: &Path) -> Probe {
    let dir = home.join(".codeium").join("windsurf");

    detect(
        dir.exists(),
        &dir.join("mcp_config.json"),
        "mcpServers",
        false,
        "Windsurf",
        format!("Add to ~/.codeium/windsurf/mcp_config.json: {}", wired("@latest")),
    )
}

fn continue_dev(home: &Path) -> Probe {
    let dir = home.join(".continue");

    detect(
        dir.exists(),
        &dir.join("config.json"),
        "mcpServers",
        true,
        "Continue",
        format!(
            "Add to ~/.continue/config.json mcpServers: {{ \"name\": \"vis\", \"command\": \"npx\", \"args\": [\"-y\", \"{VIS_MCP_PACKAGE}@latest\"] }}"
        ),
    )
}

fn zed(home: &Path) -> Probe {
    let config: PathBuf = if cfg!(target_os = "macos") {
        home.join("Library").join("Application Support").join("Zed").join("settings.json")
    } else {
        home.join(".config").join("zed").join("settings.json")
    };

    detect(
        config.exists(),
        &config,
        "context_servers",
        false,
        "Zed",
        format!("Add to Zed settings.json under context_servers: {}", wired("@latest")),
    )
}

fn cline(home: &Path) -> Probe {
    let storage = ["saoudrizwan.claude-dev", "settings", "cline_mcp_settings.json"];
    let under = |parts: &[&str]| {
        let mut path = home.to_path_buf();

        path.extend(parts);
        path.extend(storage);

        path
    };
    let found = [
        under(&[".config", "Code", "User", "globalStorage"]),
        under(&["Library", "Application Support", "Code", "User", "globalStorage"]),
    ]
    .into_iter()
    .find(|path| path.exists());
    let config = found.clone().unwrap_or_default();

    detect(
        found.is_some(),
        &config,
        "mcpServers",
        false,
        "Cline",
        format!(
            "In VS Code: open Cline > MCP Servers, add \"vis\" with command \"npx\" and args [\"-y\", \"{VIS_MCP_PACKAGE}@latest\"]"
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::notices::scratch;

    const NOW: i64 = 1_800_000_000_000;
    const DAY: i64 = 24 * 60 * 60 * 1000;

    fn text(decision: Decision) -> (String, String) {
        match decision {
            Decision::Show { text, file } => (text, file),
            Decision::Quiet => panic!("quiet"),
            Decision::NeedsNode => panic!("needs node"),
        }
    }

    #[test]
    fn the_sponsor_line_is_due_after_fourteen_days_and_is_written_as_node_writes_it() {
        let dir = scratch("sponsor");
        let shown = |age: i64| {
            std::fs::write(dir.join(SPONSOR_FILE), format!(r#"{{"lastShown":{}}}"#, NOW - age)).unwrap();

            sponsor(&dir, NOW)
        };

        assert!(matches!(shown(14 * DAY - 1), Decision::Quiet));

        let (line, file) = text(shown(14 * DAY));

        assert_eq!(
            line,
            "\n\u{1b}[35m♥\u{1b}[39m \u{1b}[1mEnjoying visulima?\u{1b}[22m \u{1b}[2mConsider sponsoring at https://github.com/sponsors/prisis\u{1b}[22m\n\u{1b}[2m   Hide this with VIS_NO_SPONSOR=1 or sponsor.enabled = false in vis.config.ts\u{1b}[22m\n"
        );
        assert_eq!(file, format!(r#"{{"lastShown":{NOW}}}"#));

        // No file at all is due; one in another shape is Node's; one from the future is not due.
        let fresh = scratch("sponsor-missing");

        assert!(matches!(sponsor(&fresh, NOW), Decision::Show { .. }));
        std::fs::write(fresh.join(SPONSOR_FILE), "null").unwrap();
        assert!(matches!(sponsor(&fresh, NOW), Decision::NeedsNode));
        std::fs::write(fresh.join(SPONSOR_FILE), r#"{"lastShown":"x"}"#).unwrap();
        assert!(matches!(sponsor(&fresh, NOW), Decision::NeedsNode));
        std::fs::write(fresh.join(SPONSOR_FILE), format!(r#"{{"lastShown":{}}}"#, NOW + DAY)).unwrap();
        assert!(matches!(sponsor(&fresh, NOW), Decision::Quiet));
    }

    fn home_with(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let home = scratch(name);

        for (path, content) in files {
            let target = home.join(path);

            std::fs::create_dir_all(target.parent().unwrap()).unwrap();
            std::fs::write(target, content).unwrap();
        }

        home
    }

    fn promo(home: &Path) -> Decision {
        mcp(&scratch(&format!("state-{}", home.display()).replace('/', "_")), home, NOW)
    }

    #[test]
    fn a_person_with_no_ai_cli_is_told_nothing_and_nothing_is_written() {
        assert!(matches!(promo(&home_with("mcp-none", &[])), Decision::Quiet));
    }

    #[test]
    fn the_first_cli_that_is_installed_without_vis_mcp_is_the_one_named() {
        let home = home_with("mcp-claude", &[(".claude/settings.json", "{}"), (".cursor/mcp.json", "{}")]);
        let (line, file) = text(promo(&home));

        assert_eq!(
            line,
            "\n\u{1b}[36m✨\u{1b}[39m \u{1b}[1mvis ships an MCP server for Claude Code.\u{1b}[22m\n   claude mcp add vis -- npx -y @visulima/vis-mcp@latest\n   \u{1b}[2mHide this with VIS_NO_MCP_PROMOTE=1 or mcpPromote: { enabled: false } in vis.config.ts\u{1b}[22m\n"
        );
        assert_eq!(file, format!(r#"{{"lastShown":{NOW}}}"#));

        // Claude has it wired in (by the package name, or a renamed server that runs it), so Cursor is the one.
        for config in [
            r#"{"mcpServers":{"vis":{"command":"npx","args":["-y","@visulima/vis-mcp@latest"]}}}"#,
            r#"{"mcpServers":{"x":{"command":"vis-mcp"}}}"#,
            r#"{"mcpServers":[{"command":"x","args":["--vis-mcp"]}]}"#,
        ] {
            let home = home_with("mcp-cursor", &[(".claude.json", config), (".cursor/mcp.json", "{}")]);

            assert!(text(promo(&home)).0.contains("for Cursor."), "{config}");
        }

        // Every installed CLI has it: nothing.
        let home = home_with(
            "mcp-all-wired",
            &[
                (".claude.json", r#"{"mcpServers":{"a":{"command":"vis-mcp"}}}"#),
                (".cursor/mcp.json", r#"{"mcpServers":{"a":{"args":["vis-mcp"]}}}"#),
            ],
        );

        assert!(matches!(promo(&home), Decision::Quiet));
    }

    /// Where Zed keeps its settings for the OS the test runs on: Node looks under `Library/Application Support` on macOS
    /// and under `.config` everywhere else, and so does the detector.
    const ZED_SETTINGS: &str = if cfg!(target_os = "macos") {
        "Library/Application Support/Zed/settings.json"
    } else {
        ".config/zed/settings.json"
    };

    #[test]
    fn each_cli_is_detected_where_node_looks_for_it_with_its_own_command() {
        for (files, name, command) in [
            (vec![(".cursor/x", "")], "Cursor", "Add to ~/.cursor/mcp.json: \"vis\": { \"command\": \"npx\", \"args\": [\"-y\", \"@visulima/vis-mcp@latest\"] }"),
            (vec![(".codeium/windsurf/x", "")], "Windsurf", "Add to ~/.codeium/windsurf/mcp_config.json: \"vis\": { \"command\": \"npx\", \"args\": [\"-y\", \"@visulima/vis-mcp@latest\"] }"),
            (vec![(".continue/x", "")], "Continue", "Add to ~/.continue/config.json mcpServers: { \"name\": \"vis\", \"command\": \"npx\", \"args\": [\"-y\", \"@visulima/vis-mcp@latest\"] }"),
            (vec![(ZED_SETTINGS, "{}")], "Zed", "Add to Zed settings.json under context_servers: \"vis\": { \"command\": \"npx\", \"args\": [\"-y\", \"@visulima/vis-mcp@latest\"] }"),
            (vec![(".config/Code/User/globalStorage/saoudrizwan.claude-dev/settings/cline_mcp_settings.json", "{}")], "Cline", "In VS Code: open Cline > MCP Servers, add \"vis\" with command \"npx\" and args [\"-y\", \"@visulima/vis-mcp@latest\"]"),
        ] {
            let home = home_with(&format!("mcp-{name}"), &files);
            let (line, _) = text(promo(&home));

            assert!(line.contains(&format!("for {name}.")), "{name}: {line:?}");
            assert!(line.contains(&format!("\n   {command}\n")), "{name}: {line:?}");
        }

        // Continue takes both shapes; Zed keeps its servers under `context_servers`; a VS Code directory alone is not Cline.
        let home =
            home_with("mcp-continue-array", &[(".continue/config.json", r#"{"mcpServers":[{"name":"vis-mcp"}]}"#)]);

        assert!(matches!(promo(&home), Decision::Quiet));

        let home =
            home_with("mcp-zed-wired", &[(ZED_SETTINGS, r#"{"context_servers":{"vis":{"command":"vis-mcp"}}}"#)]);

        assert!(matches!(promo(&home), Decision::Quiet));

        let home = home_with("mcp-vscode-only", &[(".config/Code/User/settings.json", "{}")]);

        assert!(matches!(promo(&home), Decision::Quiet));
    }

    #[test]
    fn a_config_this_code_cannot_read_as_node_does_is_node_s_unless_an_earlier_cli_is_already_the_answer() {
        // Comments in a JSON file: whether Node's reader takes them is not decided here.
        let home = home_with("mcp-commented", &[(".claude.json", "{ // comment\n}")]);

        assert!(matches!(promo(&home), Decision::NeedsNode));

        // A file Node cannot read at all is a CLI with no vis-mcp, and so is a JSON value that is no object.
        let home = home_with("mcp-array-config", &[(".claude.json", "[]")]);

        assert!(text(promo(&home)).0.contains("for Claude Code."));

        // Arguments that are not strings are joined as JavaScript joins them: numbers and objects say nothing, a nested array
        // is joined by commas, so the text in it counts.
        let home = home_with("mcp-odd-args", &[(".claude.json", r#"{"mcpServers":{"a":{"args":[1,{},null,true]}}}"#)]);

        assert!(text(promo(&home)).0.contains("for Claude Code."));

        let home =
            home_with("mcp-nested-args", &[(".claude.json", r#"{"mcpServers":{"a":{"args":[1,["x","vis-mcp"]]}}}"#)]);

        assert!(matches!(promo(&home), Decision::Quiet));

        // Cursor's config is not read when Claude Code is already the target.
        let home = home_with("mcp-later-odd", &[(".claude/x", ""), (".cursor/mcp.json", "{ // c\n}")]);

        assert!(text(promo(&home)).0.contains("for Claude Code."));
    }

    #[test]
    fn the_promo_follows_its_own_rate_limit() {
        let home = home_with("mcp-rate", &[(".claude/x", "")]);
        let state = scratch("mcp-rate-state");

        std::fs::write(state.join(MCP_FILE), format!(r#"{{"lastShown":{}}}"#, NOW - 14 * DAY + 1)).unwrap();
        assert!(matches!(mcp(&state, &home, NOW), Decision::Quiet));
        std::fs::write(state.join(MCP_FILE), format!(r#"{{"lastShown":{}}}"#, NOW - 14 * DAY)).unwrap();
        assert!(matches!(mcp(&state, &home, NOW), Decision::Show { .. }));
        std::fs::write(state.join(MCP_FILE), "[]").unwrap();
        assert!(matches!(mcp(&state, &home, NOW), Decision::NeedsNode));
    }
}
