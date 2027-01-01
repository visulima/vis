//! What `vis run` prints: the static renderer's lines for a run whose tasks all hit, or for a run whose tasks ran or
//! hit as they came, in the colour and the log grouping of the environment, and the checks that every line fits the
//! 80 columns Node renders them in.

use std::env;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::js::is_js_whitespace;

use super::duration::format_ms;
use super::wrap::notice;
use super::{Answer, Finished, Status, MAX_TASKS};

/// Tasks in flight at once under the default `--parallel`; only the order of the printed lines uses it.
const DEFAULT_PARALLEL: usize = 3;

/// The longest title the static header renders on one line (the rest wraps in Node).
const MAX_TITLE_WIDTH: usize = 60;

/// Rendered width the task lines must stay under: `✓  <id> [cache] (<n> ms)`, or `✖  <id> (<duration>)`.
const MAX_ID_WIDTH: usize = 50;

/// The separator under and over the output of a task: 80 columns, the width Node uses off a terminal.
const SEPARATOR_WIDTH: usize = 80;

/// How Node's static renderer groups the output of a task in the log: the first of these that applies
/// (`resolveCiGroupingMode`, which compares the value exactly, `TF_BUILD` ignoring case).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Grouping {
    /// Separator lines above and below the output.
    Separators,
    Github,
    Gitlab,
    Buildkite,
    Azure,
}

impl Grouping {
    pub(super) fn detect() -> Self {
        let is = |name: &str, expected: &str| env::var_os(name).is_some_and(|value| value == expected);

        if is("GITHUB_ACTIONS", "true") {
            Self::Github
        } else if is("GITLAB_CI", "true") {
            Self::Gitlab
        } else if is("BUILDKITE", "true") {
            Self::Buildkite
        } else if env::var_os("TF_BUILD").is_some_and(|value| value.eq_ignore_ascii_case("true")) {
            Self::Azure
        } else {
            Self::Separators
        }
    }
}

/// What the static renderer prints around the plain text: the colour codes, the glyphs and the grouping directives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Look {
    pub(super) colour: bool,
    /// The glyph set: `✓` and `—`, or where the terminal is not known to draw them (`TERM=linux`, most Windows terminals) `√` and `-`.
    pub(super) unicode: bool,
    pub(super) grouping: Grouping,
}

/// `(durationMs / 1000).toFixed(1)`: JavaScript rounds an exact tie up, Rust rounds it to even. A tie is a value of
/// whole and three quarter or one quarter seconds, which is a millisecond count of 250 modulo 500.
fn seconds_text(milliseconds: u64) -> String {
    if milliseconds % 500 == 250 {
        return format!("{:.1}", (milliseconds + 50) as f64 / 1000.0);
    }

    format!("{:.1}", milliseconds as f64 / 1000.0)
}

impl Look {
    /// `plain` as it is, or `coloured` when the renderer prints colour codes.
    fn paint(&self, plain: &str, coloured: &str) -> String {
        if self.colour { coloured } else { plain }.to_owned()
    }

    /// ` VIS  \u{2022}` with the bullet in `bullet` (37 white, 32 green).
    fn banner(&self, bullet: &str) -> String {
        self.paint(
            " VIS  \u{2022}",
            &format!(
                "\u{1b}[1m\u{1b}[7m VIS \u{1b}[22m\u{1b}[27m \u{1b}[1m\u{1b}[{bullet}m\u{2022}\u{1b}[22m\u{1b}[39m"
            ),
        )
    }

    /// `\u{2713}` or its fallback `\u{221a}`.
    fn tick_glyph(&self) -> char {
        if self.unicode {
            '\u{2713}'
        } else {
            '\u{221a}'
        }
    }

    /// `\u{2716}` or its fallback `\u{d7}`.
    fn cross_glyph(&self) -> char {
        if self.unicode {
            '\u{2716}'
        } else {
            '\u{d7}'
        }
    }

    /// The success tick, green off a plain log.
    fn tick(&self) -> String {
        let glyph = self.tick_glyph();

        self.paint(&glyph.to_string(), &format!("\u{1b}[32m{glyph}\u{1b}[39m"))
    }

    /// The failure cross, red off a plain log.
    fn cross(&self) -> String {
        let glyph = self.cross_glyph();

        self.paint(&glyph.to_string(), &format!("\u{1b}[31m{glyph}\u{1b}[39m"))
    }

    /// The dash of a task that did not run, gray off a plain log.
    fn dash(&self) -> String {
        let glyph = if self.unicode { '\u{2014}' } else { '-' };

        self.paint(&glyph.to_string(), &format!("\u{1b}[90m{glyph}\u{1b}[39m"))
    }

    /// `getStatusIcon`: the cross for a failure, the dash for a task that was skipped, the tick otherwise.
    fn icon(&self, status: Status) -> String {
        match status {
            Status::Failure => self.cross(),
            Status::Blocked | Status::Skipped => self.dash(),
            _ => self.tick(),
        }
    }

    /// The output of a task, set off from the rest of the log the way the environment's grouping does it
    /// (`logCommandOutputCI`): collapsed where the grouping can, except for a failure.
    fn output_block(&self, id: &str, status: Status, trimmed: &str, out: &mut String) {
        let icon = self.icon(status);
        let failed = status == Status::Failure;

        match self.grouping {
            Grouping::Separators => {
                let dashes = if self.unicode { "\u{2014}" } else { "-" }.repeat(SEPARATOR_WIDTH);
                let separator = self.paint(&dashes, &format!("\u{1b}[2m{dashes}\u{1b}[22m"));
                let glyph = if failed { self.cross_glyph() } else { self.tick_glyph() };
                let label = if status == Status::Hit {
                    self.paint(
                        &format!("{glyph} [cache] {id}"),
                        &format!("{icon} \u{1b}[36m[cache]\u{1b}[39m \u{1b}[1m{id}\u{1b}[22m"),
                    )
                } else {
                    self.paint(&format!("{glyph} {id}"), &format!("{icon} \u{1b}[1m{id}\u{1b}[22m"))
                };

                out.push_str(&format!("{separator}\n{label}\n{trimmed}\n{separator}\n"));
            }
            Grouping::Github => out.push_str(&format!("::group::{icon} {id}\n{trimmed}\n::endgroup::\n")),
            Grouping::Gitlab => {
                let key = gitlab_section_key(id);
                let erase = "\u{1b}[0K";
                let collapsed = if failed { "" } else { "[collapsed=true]" };

                out.push_str(&format!(
                    "{erase}section_start:{}:{key}{collapsed}\r{erase}{icon} {id}\n{trimmed}\n",
                    unix_seconds()
                ));
                out.push_str(&format!("{erase}section_end:{}:{key}\r{erase}\n", unix_seconds()));
            }
            Grouping::Buildkite => {
                out.push_str(&format!("{} {icon} {id}\n{trimmed}\n", if failed { "+++" } else { "---" }));
            }
            Grouping::Azure => out.push_str(&format!("##[group]{icon} {id}\n{trimmed}\n##[endgroup]\n")),
        }
    }

    /// `> <id>`: a task starts.
    pub(super) fn start_line(&self, id: &str) -> String {
        format!("{} {id}\n", self.paint(">", "\u{1b}[2m>\u{1b}[22m"))
    }
}

/// `Math.floor(Date.now() / 1000)`.
fn unix_seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs())
}

/// `toGitLabSectionKey`: the task id with every run of non-word characters turned into one `_`, then `_`
/// and the first six hex digits of the SHA-256 of the id. (Task ids are printable ASCII here.)
fn gitlab_section_key(id: &str) -> String {
    use sha2::{Digest, Sha256};

    let mut slug = String::new();
    let mut in_run = false;

    for c in id.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            slug.push(c);
            in_run = false;
        } else if !in_run {
            slug.push('_');
            in_run = true;
        }
    }

    let digest = Sha256::digest(id.as_bytes());

    format!("{slug}_{:02x}{:02x}{:02x}", digest[0], digest[1], digest[2])
}

/// `target <target> for project <name>` for one task, `... for <count> projects` for more.
pub(super) fn describe(target: &str, count: usize, first_id: &str) -> String {
    if count == 1 {
        return format!("target {target} for project {}", first_id.trim_end_matches(&format!(":{target}")));
    }

    format!("target {target} for {count} projects")
}

/// Whether the lines of a run of `ids` fit what the renderer prints on one line, and the count stays below the one
/// where Node's layout changes. Every line this module prints has to fit the 80 columns Node renders them in. The title
/// names the projects that have the run target: `projects` of them, the first being `first_project`.
pub(super) fn layout_fits(target: &str, ids: &[&str], projects: usize, first_project: &str) -> bool {
    !ids.is_empty()
        && ids.len() < MAX_TASKS
        && ids.iter().all(|id| id.len() <= MAX_ID_WIDTH)
        && format!("Successfully ran {}", describe(target, projects, &format!("{first_project}:{target}"))).len()
            <= MAX_TITLE_WIDTH
}

impl Answer {
    /// The title: the projects that have the run target, which is not every task of a run whose tasks wait for tasks of
    /// other targets.
    fn description(&self) -> String {
        let mut run_tasks: Vec<&Finished> = self.tasks.iter().filter(|task| task.key.target == self.target).collect();

        run_tasks.sort_by_key(|task| task.graph_index);

        match run_tasks.first() {
            Some(first) => describe(&self.target, run_tasks.len(), &first.key.id),
            None => describe(&self.target, self.tasks.len(), &self.tasks[0].key.id),
        }
    }

    /// Whether the times of a run of hits fit what the renderer prints for it (`formatMs` below one second, which is
    /// all a lookup ever takes; the run is Node's otherwise).
    pub(super) fn fits(&self) -> bool {
        self.milliseconds < 1000 && self.tasks.iter().all(|task| task.milliseconds < 1000)
    }

    /// The header the static renderer prints before the first task starts.
    pub(super) fn header(&self) -> String {
        format!(
            "{}  Running {}\n  With additional flags:\n    --visOptions={{}}\n\n",
            self.look.banner("37"),
            self.description()
        )
    }

    /// What the renderer prints when `task` ends: the notice of a restore that was skipped for a lock or refused for a
    /// link that leaves the workspace, the notice of an input the task changed itself, the line of the task, and its
    /// output (`endTasks`, then `printTaskTerminalOutput`). A failure's output is printed as it is: the source-mapped
    /// error frame Node prints for an output that holds a JavaScript error and its stack is not reproduced.
    pub(super) fn finished(&self, task: &Finished) -> String {
        let look = self.look;
        let mut out = String::new();

        if let Some(reason) = &task.restore_skipped {
            let message = format!("{}: cache restore skipped \u{2014} {reason}; running the task", task.key.id);

            out.push_str(&notice(&message, look.colour));
        }

        if let Some(reason) = &task.restore_refused {
            let message =
                format!("{}: cache restore refused \u{2014} {reason}; the outputs were not restored", task.key.id);

            out.push_str(&notice(&message, look.colour));
        }

        if !task.self_modified.is_empty() {
            let plural = if task.self_modified.len() == 1 { "" } else { "s" };
            let message = format!(
                "{}: caching skipped \u{2014} task modified its own input{plural} ({})",
                task.key.id,
                task.self_modified.join(", ")
            );

            out.push_str(&notice(&message, look.colour));
        }

        let duration = format_ms(task.milliseconds);
        let tail = if task.status == Status::Hit {
            look.paint(
                &format!(" [cache] ({duration})"),
                &format!("\u{1b}[36m [cache]\u{1b}[2m\u{1b}[39m ({duration})\u{1b}[22m"),
            )
        } else {
            look.paint(&format!(" ({duration})"), &format!("\u{1b}[2m ({duration})\u{1b}[22m"))
        };

        out.push_str(&format!("{}  {}{tail}\n", look.icon(task.status), task.key.id));

        let trimmed = task.terminal_output.trim_matches(is_js_whitespace);

        if !trimmed.is_empty() {
            look.output_block(&task.key.id, task.status, trimmed, &mut out);
        }

        out
    }

    /// What the renderer prints after the last task (`endCommand`), and the timing line the command prints after it.
    pub(super) fn footer(&self) -> String {
        format!("{}{}", self.footer_block(), self.timing_line())
    }

    /// What the renderer prints after the last task (`endCommand`). The failed tasks are listed in the order of
    /// [`Answer::tasks`], which is the order they ended in; the skipped ones (a signal stopped the run before they
    /// started) in project order.
    pub(super) fn footer_block(&self) -> String {
        let look = self.look;
        let description = self.description();
        let took = format_ms(self.milliseconds);
        let count = |status: Status| self.tasks.iter().filter(|task| task.status == status).count();
        let (cached, succeeded, failed) = (count(Status::Hit), count(Status::Success), count(Status::Failure));
        let mut skipped: Vec<&Finished> = self.tasks.iter().filter(|task| task.status == Status::Skipped).collect();
        let mut out = String::from("\n");

        skipped.sort_by_key(|task| task.graph_index);

        if failed == 0 && skipped.is_empty() {
            let note = if cached > 0 { format!(" ({cached} read from cache)") } else { String::new() };

            out.push_str(&format!(
                "{}  Successfully ran {description}\n\n   {}  {} tasks completed{}\n",
                look.banner("32"),
                look.tick(),
                succeeded + cached,
                look.paint(
                    &format!("{note}  \u{b7}  Took {took}"),
                    &format!("\u{1b}[2m{note}  \u{b7}  Took {took}\u{1b}[22m")
                )
            ));
        } else {
            let plural = |count: usize| if count == 1 { "" } else { "s" };

            out.push_str(&format!("{}  Ran {description}\n\n", look.banner("31")));

            if !skipped.is_empty() {
                let line =
                    format!("{} task{} skipped (dependency failed or --bail)", skipped.len(), plural(skipped.len()));

                out.push_str(&format!("   {}\n", look.paint(&line, &format!("\u{1b}[2m{line}\u{1b}[22m"))));

                for task in skipped {
                    let line = format!("   -  {}", task.key.id);

                    out.push_str(&format!("   {}\n", look.paint(&line, &format!("\u{1b}[2m{line}\u{1b}[22m"))));
                }
            }

            if failed > 0 {
                out.push_str(&format!(
                    "   {} task{} failed:\n",
                    look.paint(&failed.to_string(), &format!("\u{1b}[31m{failed}\u{1b}[39m")),
                    plural(failed)
                ));
            }

            for task in self.tasks.iter().filter(|task| task.status == Status::Failure) {
                out.push_str(&format!("      {}  {}\n", look.cross(), task.key.id));
            }

            out.push_str(&format!(
                "   {}\n",
                look.paint(&format!("    Took {took}"), &format!("\u{1b}[2m    Took {took}\u{1b}[22m"))
            ));
        }

        out
    }

    /// The timing line the command prints after the footer (`formatTimingSummary`): the counts that are not zero, then
    /// the seconds, after a blank line.
    pub(super) fn timing_line(&self) -> String {
        let count = |status: Status| self.tasks.iter().filter(|task| task.status == status).count();
        let (cached, succeeded, failed) = (count(Status::Hit), count(Status::Success), count(Status::Failure));
        let mut parts: Vec<String> = [(succeeded, "succeeded"), (cached, "cached"), (failed, "failed")]
            .iter()
            .filter(|(number, _)| *number > 0)
            .map(|(number, name)| format!("{number} {name}"))
            .collect();

        parts.push(format!("{}s", seconds_text(self.milliseconds)));

        format!("\n  {}\n", parts.join(" \u{b7} "))
    }

    /// What the static renderer prints for a run whose tasks all hit, off a terminal, in the colour and
    /// grouping of the environment.
    pub(super) fn stdout(&self) -> String {
        let mut out = self.header();

        // Some tasks start, then each one that ends is followed by the start of the tasks that became ready (one, for tasks
        // that depend on nothing).
        let mut batches = self.batches.iter().copied();
        let mut next = 0;
        let mut start = |count: usize, out: &mut String| {
            for task in self.tasks.iter().skip(next).take(count) {
                out.push_str(&self.look.start_line(&task.key.id));
            }

            next += count;
        };

        start(batches.next().unwrap_or(DEFAULT_PARALLEL), &mut out);

        for task in &self.tasks {
            out.push_str(&self.finished(task));
            start(batches.next().unwrap_or(1), &mut out);
        }

        out.push_str(&self.footer());

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seconds_round_like_to_fixed() {
        assert_eq!(seconds_text(0), "0.0");
        assert_eq!(seconds_text(32), "0.0");
        assert_eq!(seconds_text(150), "0.1");
        assert_eq!(seconds_text(250), "0.3");
        assert_eq!(seconds_text(750), "0.8");
        assert_eq!(seconds_text(999), "1.0");
        assert_eq!(seconds_text(1050), "1.1");
        assert_eq!(seconds_text(1150), "1.1");
        assert_eq!(seconds_text(1250), "1.3");
        assert_eq!(seconds_text(12_345), "12.3");
    }

    #[test]
    fn a_task_that_ran_is_grouped_like_node_groups_it() {
        let block = |grouping: Grouping, colour: bool, status: Status| {
            let mut out = String::new();

            Look { colour, unicode: true, grouping }.output_block("p1:build", status, "out", &mut out);

            out
        };
        let separator = "\u{2014}".repeat(80);

        // Printed by the Node CLI for a task that ran (`echo`, and `exit 3`).
        assert_eq!(
            block(Grouping::Separators, false, Status::Success),
            format!("{separator}\n\u{2713} p1:build\nout\n{separator}\n")
        );
        assert_eq!(
            block(Grouping::Separators, true, Status::Failure),
            format!("\u{1b}[2m{separator}\u{1b}[22m\n\u{1b}[31m\u{2716}\u{1b}[39m \u{1b}[1mp1:build\u{1b}[22m\nout\n\u{1b}[2m{separator}\u{1b}[22m\n")
        );
        assert_eq!(
            block(Grouping::Github, true, Status::Failure),
            "::group::\u{1b}[31m\u{2716}\u{1b}[39m p1:build\nout\n::endgroup::\n"
        );
        assert_eq!(
            block(Grouping::Buildkite, true, Status::Success),
            "--- \u{1b}[32m\u{2713}\u{1b}[39m p1:build\nout\n"
        );
        assert_eq!(
            block(Grouping::Buildkite, true, Status::Failure),
            "+++ \u{1b}[31m\u{2716}\u{1b}[39m p1:build\nout\n"
        );
        assert_eq!(block(Grouping::Azure, false, Status::Failure), "##[group]\u{2716} p1:build\nout\n##[endgroup]\n");
        assert!(block(Grouping::Gitlab, false, Status::Success).contains(":p1_build_6324d7[collapsed=true]\r"));
        assert!(block(Grouping::Gitlab, false, Status::Failure).contains(":p1_build_6324d7\r"));
        assert_eq!(Look { colour: false, unicode: false, grouping: Grouping::Github }.cross(), "\u{d7}");
    }

    #[test]
    fn gitlab_section_keys_match_the_node_slug_and_hash() {
        assert_eq!(gitlab_section_key("p2:build"), "p2_build_a9450b");
        assert_eq!(gitlab_section_key("@acme/p2:build"), "_acme_p2_build_e36233");
        assert_eq!(gitlab_section_key("a--b:x.y"), "a_b_x_y_200432");
    }

    #[test]
    fn the_look_wraps_the_codes_only_with_colour() {
        let plain = Look { colour: false, unicode: true, grouping: Grouping::Github };
        let colour = Look { colour: true, unicode: true, grouping: Grouping::Azure };
        let mut out = String::new();

        plain.output_block("p:build", Status::Hit, "out", &mut out);
        colour.output_block("p:build", Status::Hit, "out", &mut out);

        assert_eq!(out, "::group::\u{2713} p:build\nout\n::endgroup::\n##[group]\u{1b}[32m\u{2713}\u{1b}[39m p:build\nout\n##[endgroup]\n");
        assert_eq!(plain.banner("37"), " VIS  \u{2022}");
        assert!(colour.banner("32").starts_with("\u{1b}[1m\u{1b}[7m VIS "));
    }

    #[test]
    fn the_tick_and_the_separator_follow_the_glyph_set() {
        let ascii = Look { colour: false, unicode: false, grouping: Grouping::Separators };
        let unicode = Look { colour: false, unicode: true, grouping: Grouping::Separators };
        let (mut plain, mut fancy) = (String::new(), String::new());

        ascii.output_block("p:build", Status::Hit, "out", &mut plain);
        unicode.output_block("p:build", Status::Hit, "out", &mut fancy);

        assert_eq!(plain, format!("{0}\n\u{221a} [cache] p:build\nout\n{0}\n", "-".repeat(80)));
        assert_eq!(fancy, format!("{0}\n\u{2713} [cache] p:build\nout\n{0}\n", "\u{2014}".repeat(80)));
        assert_eq!(ascii.tick(), "\u{221a}");
        assert_eq!(Look { colour: true, ..ascii }.tick(), "\u{1b}[32m\u{221a}\u{1b}[39m");
    }

    #[test]
    fn the_layout_is_checked_before_any_file_is_read() {
        let ids = |count: usize| (0..count).map(|index| format!("p{index}:build")).collect::<Vec<_>>();
        let fits = |target: &str, ids: &[String]| {
            let first = ids.first().and_then(|id| id.rsplit_once(':')).map_or("", |(project, _)| project);

            layout_fits(target, &ids.iter().map(String::as_str).collect::<Vec<_>>(), ids.len(), first)
        };

        assert!(fits("build", &ids(1)));
        assert!(fits("build", &ids(999)));
        assert!(!fits("build", &ids(1000)));
        assert!(!fits("build", &[]));
        assert!(fits("build", &["p:build".to_owned(), format!("{}:build", "a".repeat(44))]));
        assert!(!fits("build", &["p:build".to_owned(), format!("{}:build", "a".repeat(45))]));
        // The title `Successfully ran target <target> for <n> projects` has to stay on one line.
        assert!(fits(&"t".repeat(20), &ids(10)));
        assert!(!fits(&"t".repeat(40), &ids(10)));
        assert_eq!(describe("build", 1, "p3:build"), "target build for project p3");
        assert_eq!(describe("build", 12, "p3:build"), "target build for 12 projects");
    }
}
