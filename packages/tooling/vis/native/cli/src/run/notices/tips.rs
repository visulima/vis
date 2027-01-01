//! The tip Node shows after a successful command (`showTip` of `src/util/tips.ts`).
//!
//! The tips themselves are not written here: `tips.json` is the table of `src/util/tips-table.ts`, the table the Node
//! CLI evaluates too (`__tests__/native/tips-table.test.ts` fails when the two differ), so a tip added or changed
//! there reaches both. What is written here is the evaluation of a rule, which has the same few shapes as the
//! TypeScript one: the command, the arguments, the outcome and four facts about the workspace.
//!
//! A tip is chosen the way Node chooses it: the tips that match and are off their cooldown, in the table's order, each
//! given one draw against its probability, the first to pass is shown. The draws come from the standard library's
//! per-process random keys; `VIS_PARITY_RANDOM` (a comma-separated list of numbers, the last one repeated) replaces them
//! in the parity tests, which give `Math.random` of the Node side the same list.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use serde::Deserialize;

use super::state::{self, Json, Object, Read};

/// `GLOBAL_COOLDOWN_MS` of `src/util/tips.ts`: at most one tip in five minutes, and the cooldown of a tip that has none of
/// its own.
const GLOBAL_COOLDOWN_MS: i64 = 5 * 60 * 1000;

const FILE: &str = "tips.json";

static TABLE: OnceLock<Vec<Definition>> = OnceLock::new();

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Definition {
    cooldown_ms: Option<f64>,
    id: String,
    message: Message,
    probability: Option<f64>,
    when: Rule,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Message {
    Text(String),
    ByCommand {
        #[serde(rename = "byCommand")]
        by_command: HashMap<String, String>,
    },
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Rule {
    args_include: Option<Vec<String>>,
    args_exclude: Option<Vec<String>>,
    commands: Option<Vec<String>>,
    has_dockerfile: Option<bool>,
    has_dockerignore: Option<bool>,
    has_vercel_config: Option<bool>,
    has_vis_config: Option<bool>,
    not_commands: Option<Vec<String>>,
    success: Option<bool>,
}

/// What a rule can ask about (`TipFacts` of `tips-table.ts`).
pub(super) struct Facts<'a> {
    pub args: &'a [String],
    pub command: &'a str,
    pub has_dockerfile: bool,
    pub has_dockerignore: bool,
    pub has_vercel_config: bool,
    pub has_vis_config: bool,
    pub success: bool,
}

fn table() -> &'static [Definition] {
    TABLE.get_or_init(|| {
        serde_json::from_str(include_str!("../../tips.json")).expect("tips.json is the table of tips-table.ts")
    })
}

impl Rule {
    /// `tipRuleMatches` of `tips-table.ts`.
    fn matches(&self, facts: &Facts<'_>) -> bool {
        let has = |list: &Vec<String>, word: &str| list.iter().any(|item| item == word);

        self.commands.as_ref().is_none_or(|commands| has(commands, facts.command))
            && !self.not_commands.as_ref().is_some_and(|commands| has(commands, facts.command))
            && self.success.is_none_or(|success| success == facts.success)
            && self.args_include.as_ref().is_none_or(|wanted| wanted.iter().all(|word| facts.args.contains(word)))
            && !self.args_exclude.as_ref().is_some_and(|unwanted| unwanted.iter().any(|word| facts.args.contains(word)))
            && self.has_dockerfile.is_none_or(|wanted| wanted == facts.has_dockerfile)
            && self.has_dockerignore.is_none_or(|wanted| wanted == facts.has_dockerignore)
            && self.has_vercel_config.is_none_or(|wanted| wanted == facts.has_vercel_config)
            && self.has_vis_config.is_none_or(|wanted| wanted == facts.has_vis_config)
    }
}

impl Message {
    /// `tipMessageFor`: empty when the tip has no text for the command.
    fn for_command(&self, command: &str) -> &str {
        match self {
            Message::Text(text) => text,
            Message::ByCommand { by_command } => by_command.get(command).map_or("", String::as_str),
        }
    }
}

/// The numbers `Math.random` would give, one per call.
pub(super) struct Draws {
    fixed: Option<Vec<f64>>,
    taken: usize,
}

impl Draws {
    pub(super) fn from_environment(list: Option<&str>) -> Self {
        let fixed = list
            .map(|list| list.split(',').map(|item| item.trim().parse::<f64>().ok()).collect::<Option<Vec<_>>>())
            .and_then(|numbers| numbers.filter(|numbers| !numbers.is_empty()));

        Self { fixed, taken: 0 }
    }

    /// A number in `[0, 1)`.
    fn next(&mut self) -> f64 {
        if let Some(fixed) = &self.fixed {
            let value = fixed[self.taken.min(fixed.len() - 1)];

            self.taken += 1;

            return value;
        }

        (state::random_bits() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// What the tip step decided.
pub(super) enum Decision {
    /// Nothing to say and nothing to write.
    Quiet,
    /// The text for standard error, and the text of the state file to write.
    Show { text: String, file: String },
    /// A state file this code does not reproduce: Node runs the step.
    NeedsNode,
}

/// `showTip`, from the environment checks on (the caller has made them): reads the state file, decides, and returns what
/// to print and what to write. Nothing is printed or written here.
pub(super) fn decide(directory: &Path, facts: &Facts<'_>, now: i64, draws: &mut Draws) -> Decision {
    // A tip that no rule matches is shown by no state, so the file is not even read.
    let matching: Vec<&Definition> = table().iter().filter(|tip| tip.when.matches(facts)).collect();

    if matching.is_empty() {
        return Decision::Quiet;
    }

    // No file is Node's `{ lastGlobal: 0, perTip: {} }`.
    let mut object = match state::read(directory, FILE) {
        Read::Missing => {
            Object::from_entries([("lastGlobal", Json::Int(0)), ("perTip", Json::Object(Object::default()))])
        }
        Read::Object(object) => object,
        Read::Odd => return Decision::NeedsNode,
    };
    let (Some(last_global), Some(per_tip)) = (object.int("lastGlobal"), object.object("perTip")) else {
        return Decision::NeedsNode;
    };

    if per_tip.entries().any(|(_, value)| !matches!(value, Json::Int(_))) {
        return Decision::NeedsNode;
    }

    // Global rate limit.
    if now - last_global < GLOBAL_COOLDOWN_MS {
        return Decision::Quiet;
    }

    let mut candidates = matching.into_iter().filter(|tip| {
        let cooldown = tip.cooldown_ms.unwrap_or(GLOBAL_COOLDOWN_MS as f64);

        (now - per_tip.int(&tip.id).unwrap_or(0)) as f64 >= cooldown
    });

    // Every candidate gets its draw in turn, until one passes.
    let Some(selected) = candidates.find(|tip| draws.next() < tip.probability.unwrap_or(1.0)) else {
        return Decision::Quiet;
    };
    let message = selected.message.for_command(facts.command);

    if message.is_empty() {
        return Decision::Quiet;
    }

    let mut per_tip = per_tip.clone();

    per_tip.set(&selected.id, Json::Int(now));
    object.set("lastGlobal", Json::Int(now));
    object.set("perTip", Json::Object(per_tip));

    Decision::Show { text: format!("\n\u{1b}[2mtip: {message}\u{1b}[0m\n"), file: object.to_text() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::run::notices::scratch;

    const NOW: i64 = 1_800_000_000_000;
    const MINUTE: i64 = 60_000;
    const RUN: &[&str] = &["run", "build"];

    fn facts<'a>(args: &'a [String], success: bool, docker: bool) -> Facts<'a> {
        Facts {
            args,
            command: "run",
            has_dockerfile: docker,
            has_dockerignore: false,
            has_vercel_config: false,
            has_vis_config: true,
            success,
        }
    }

    fn args() -> Vec<String> {
        RUN.iter().map(|word| (*word).to_owned()).collect()
    }

    fn shown(decision: Decision) -> (String, String) {
        match decision {
            Decision::Show { text, file } => (text, file),
            Decision::Quiet => panic!("quiet"),
            Decision::NeedsNode => panic!("needs node"),
        }
    }

    #[test]
    fn the_table_is_the_one_the_node_cli_evaluates() {
        // What the table holds is the business of `tips-table.ts`, and the drift test of `tips-table.test.ts` holds the file to
        // it; here it only has to parse, with unique ids and a text for every tip.
        let ids: Vec<&str> = table().iter().map(|tip| tip.id.as_str()).collect();
        let unique: std::collections::HashSet<&&str> = ids.iter().collect();

        assert!(!ids.is_empty());
        assert_eq!(unique.len(), ids.len());
        assert!(table().iter().all(|tip| tip.probability.is_none_or(|chance| (0.0..=1.0).contains(&chance))));
    }

    #[test]
    fn a_run_matches_the_tips_that_name_run_or_no_command() {
        let args = args();
        let ids = |facts: &Facts<'_>| -> Vec<&'static str> {
            table().iter().filter(|tip| tip.when.matches(facts)).map(|tip| tip.id.as_str()).collect()
        };

        assert_eq!(ids(&facts(&args, true, false)), ["graph-command", "affected-command", "upgrade-check"]);
        assert_eq!(
            ids(&facts(&args, true, true)),
            ["graph-command", "affected-command", "docker-lint", "docker-ignore", "upgrade-check"]
        );
        // No tip matches a run that failed.
        assert!(ids(&facts(&args, false, true)).is_empty());
    }

    #[test]
    fn the_first_candidate_whose_draw_passes_is_shown_and_remembered() {
        let dir = scratch("tips-show");
        let args = args();
        // graph-command (0.1), affected-command (0.2), docker-lint (0.3), docker-ignore (0.4): only the last draw passes.
        let mut draws = Draws::from_environment(Some("0.5,0.5,0.5,0.1"));
        let (text, file) = shown(decide(&dir, &facts(&args, true, true), NOW, &mut draws));

        assert_eq!(
            text,
            "\n\u{1b}[2mtip: No .dockerignore next to your Dockerfile — run 'vis ignore --write' to shrink the build context.\u{1b}[0m\n"
        );
        assert_eq!(file, format!(r#"{{"lastGlobal":{NOW},"perTip":{{"docker-ignore":{NOW}}}}}"#));
    }

    #[test]
    fn a_draw_is_taken_for_every_candidate_until_one_passes() {
        let dir = scratch("tips-draws");
        let args = args();
        let mut draws = Draws::from_environment(Some("0.99,0.99,0.99,0.99,0.99"));

        assert!(matches!(decide(&dir, &facts(&args, true, true), NOW, &mut draws), Decision::Quiet));
        assert_eq!(draws.taken, 5);

        // The first draw is the first candidate's: 0 passes at once.
        let mut draws = Draws::from_environment(Some("0"));
        let (text, _) = shown(decide(&dir, &facts(&args, true, true), NOW, &mut draws));

        assert!(text.contains("vis graph"), "{text}");
        assert_eq!(draws.taken, 1);
    }

    #[test]
    fn the_global_pause_and_the_cooldown_of_a_tip_hold_it_back() {
        let dir = scratch("tips-cooldown");
        let args = args();
        let first = || Draws::from_environment(Some("0"));
        let write = |text: String| std::fs::write(dir.join("tips.json"), text).unwrap();

        // A tip five minutes ago or less: nothing, and the draws are not even taken.
        write(format!(r#"{{"lastGlobal":{},"perTip":{{}}}}"#, NOW - 5 * MINUTE + 1));
        let mut draws = first();
        assert!(matches!(decide(&dir, &facts(&args, true, false), NOW, &mut draws), Decision::Quiet));
        assert_eq!(draws.taken, 0);

        // Exactly five minutes: allowed. A tip shown a moment ago (its cooldown is the five minutes too) is skipped.
        write(format!(r#"{{"lastGlobal":{},"perTip":{{"graph-command":{}}}}}"#, NOW - 5 * MINUTE, NOW - MINUTE));
        let (text, file) = shown(decide(&dir, &facts(&args, true, false), NOW, &mut first()));

        assert!(text.contains("vis affected"), "{text}");
        assert_eq!(
            file,
            format!(r#"{{"lastGlobal":{NOW},"perTip":{{"graph-command":{},"affected-command":{NOW}}}}}"#, NOW - MINUTE)
        );
    }

    #[test]
    fn a_file_keeps_its_other_keys_and_the_order_of_all_of_them() {
        let dir = scratch("tips-keep");
        let args = args();

        std::fs::write(dir.join("tips.json"), r#"{"x":"y","perTip":{"old-tip":1,"graph-command":2},"lastGlobal":0}"#)
            .unwrap();

        let (_, file) = shown(decide(&dir, &facts(&args, true, false), NOW, &mut Draws::from_environment(Some("0"))));

        assert_eq!(file, format!(r#"{{"x":"y","perTip":{{"old-tip":1,"graph-command":{NOW}}},"lastGlobal":{NOW}}}"#));
    }

    #[test]
    fn a_file_in_another_shape_is_node_s_and_no_file_is_a_fresh_start() {
        let args = args();

        for (name, text) in [
            ("not-json", "not json"),
            ("null", "null"),
            ("array", "[]"),
            ("no-per-tip", r#"{"lastGlobal":1}"#),
            ("no-last-global", r#"{"perTip":{}}"#),
            ("string-time", r#"{"lastGlobal":"1","perTip":{}}"#),
            ("per-tip-array", r#"{"lastGlobal":1,"perTip":[]}"#),
            ("per-tip-string", r#"{"lastGlobal":1,"perTip":{"a":"b"}}"#),
            ("float", r#"{"lastGlobal":1.5,"perTip":{}}"#),
        ] {
            let dir = scratch(&format!("tips-odd-{name}"));

            std::fs::write(dir.join("tips.json"), text).unwrap();

            assert!(
                matches!(
                    decide(&dir, &facts(&args, true, false), NOW, &mut Draws::from_environment(Some("0"))),
                    Decision::NeedsNode
                ),
                "{name}"
            );
        }

        let dir = scratch("tips-missing");
        let (_, file) = shown(decide(&dir, &facts(&args, true, false), NOW, &mut Draws::from_environment(Some("0"))));

        assert_eq!(file, format!(r#"{{"lastGlobal":{NOW},"perTip":{{"graph-command":{NOW}}}}}"#));

        // A run that no tip matches does not look at the file, so an odd one cannot send it to Node.
        let dir = scratch("tips-failed-odd");

        std::fs::write(dir.join("tips.json"), "not json").unwrap();

        assert!(matches!(
            decide(&dir, &facts(&args, false, false), NOW, &mut Draws::from_environment(Some("0"))),
            Decision::Quiet
        ));
    }

    #[test]
    fn the_list_of_draws_repeats_its_last_number_and_a_bad_list_is_ignored() {
        let mut draws = Draws::from_environment(Some("0.25, 0.75"));

        assert_eq!((draws.next(), draws.next(), draws.next()), (0.25, 0.75, 0.75));

        for bad in ["", "x", "0.5,x"] {
            assert!(Draws::from_environment(Some(bad)).fixed.is_none(), "{bad}");
        }

        let mut real = Draws::from_environment(None);

        assert!((0..100).all(|_| (0.0..1.0).contains(&real.next())));
    }
}
