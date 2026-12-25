//! `.vis/last-summary.json`, as `generateRunSummary` builds it for a run whose tasks hit the cache or ran.

use std::time::{SystemTime, UNIX_EPOCH};

use vis_core::date::iso_from_millis;

use crate::js::random_uuid;
use crate::json::{stringify, Json};

use super::{Answer, Finished, Status};

/// An ISO 8601 UTC time with milliseconds, `Date.prototype.toISOString`.
pub(super) fn iso(time: SystemTime) -> String {
    iso_from_millis(time.duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as i64))
}

fn text(value: &str) -> Json {
    Json::Str(value.to_owned())
}

fn number(value: u64) -> Json {
    Json::Int(value as i64)
}

fn object(fields: Vec<(&str, Json)>) -> Json {
    Json::Object(fields.into_iter().map(|(name, value)| (name.to_owned(), value)).collect())
}

/// The `[key, value]` pairs of a hash record, as the object they are in the summary.
fn record(pairs: &[Vec<String>]) -> Json {
    Json::Object(pairs.iter().map(|pair| (pair[0].clone(), text(&pair[1]))).collect())
}

impl Answer {
    /// The summary of the run, as the text Node writes. `None` when no run id can be made.
    pub(super) fn summary(&self) -> Option<String> {
        // A skipped task has no result; the summary of a run that skipped one is not written anyway (a signal stopped it).
        let results: Vec<&Finished> = self.tasks.iter().filter(|task| task.status != Status::Skipped).collect();
        let count = |status: Status| results.iter().filter(|task| task.status == status).count() as u64;
        let id = format!("{}_{}", iso(self.started).replace([':', '.'], "-"), random_uuid()?);
        // `tasks` is listed by the text of the start time (a stable sort, so tasks that started in the same
        // millisecond keep the order their results came in, which is the order of `self.tasks`); `taskGraph` by
        // project order.
        let mut by_start = results.clone();

        by_start.sort_by_cached_key(|task| iso(task.started));

        let graph_order = {
            let mut sorted = results.clone();

            sorted.sort_by_key(|task| task.graph_index);

            sorted.into_iter().map(|task| task.key.id.clone()).collect::<Vec<_>>()
        };

        let summary = object(vec![
            ("duration", number(self.milliseconds)),
            ("endTime", Json::Str(iso(self.ended))),
            (
                "environment",
                object(vec![
                    ("arch", text(self.arch)),
                    ("nodeVersion", Json::Str(self.node_version.clone())),
                    ("platform", text(self.platform)),
                ]),
            ),
            ("id", Json::Str(id)),
            ("startTime", Json::Str(iso(self.started))),
            (
                "stats",
                object(vec![
                    ("cached", number(count(Status::Hit))),
                    ("failed", number(count(Status::Failure))),
                    ("skipped", number(0)),
                    ("succeeded", number(count(Status::Success))),
                    ("total", number(results.len() as u64)),
                ]),
            ),
            (
                "taskGraph",
                object(vec![
                    (
                        "dependencies",
                        Json::Object(graph_order.iter().map(|id| (id.clone(), Json::Array(Vec::new()))).collect()),
                    ),
                    ("roots", Json::Array(graph_order.iter().map(|id| Json::Str(id.clone())).collect())),
                ]),
            ),
            ("tasks", Json::Array(by_start.into_iter().map(|task| self.task(task)).collect())),
        ]);

        Some(stringify(&summary, "  "))
    }

    /// One entry of `tasks`.
    fn task(&self, hit: &Finished) -> Json {
        let details = &hit.key.details;
        let mut hash_details = vec![("command", text(&details.command))];

        if let Some(implicit) = &details.implicit_deps {
            hash_details.push(("implicitDeps", record(implicit)));
        }

        hash_details.push(("layout", number(2)));
        hash_details.push(("nodes", record(&details.nodes)));

        let (project, _) = hit.key.id.rsplit_once(':').unwrap_or((&hit.key.id, ""));

        let mut fields = vec![("cacheable", Json::Bool(hit.cacheable))];

        // `getCacheSkipReason`: the entry of a task that changed its own inputs was not written.
        if !hit.self_modified.is_empty() {
            fields.push(("cacheSkipReason", text("self-modified")));
        }

        fields.extend([
            ("cacheStatus", text(if hit.status == Status::Hit { "HIT" } else { "MISS" })),
            ("dependencies", Json::Array(Vec::new())),
            ("duration", number(hit.milliseconds)),
            ("endTime", Json::Str(iso(hit.ended))),
            ("exitCode", Json::Int(hit.code)),
            ("hash", text(&hit.key.hash)),
            ("hashDetails", object(hash_details)),
            ("outputs", Json::Array(hit.key.outputs.iter().map(|output| text(output)).collect())),
            ("startTime", Json::Str(iso(hit.started))),
            ("target", object(vec![("project", text(project)), ("target", text(&self.target))])),
            ("taskId", Json::Str(hit.key.id.clone())),
        ]);

        object(fields)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn iso_matches_to_iso_string() {
        assert_eq!(iso(UNIX_EPOCH), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(UNIX_EPOCH + Duration::from_millis(1_795_473_196_232)), "2026-11-23T22:33:16.232Z");
        assert_eq!(iso(UNIX_EPOCH + Duration::from_millis(951_782_400_000)), "2000-02-29T00:00:00.000Z");
    }
}
