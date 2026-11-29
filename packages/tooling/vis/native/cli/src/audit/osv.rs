//! The OSV query of `vis audit`: `fetchVulnerabilities` of `src/util/catalog/osv.ts`, for the answers this crate
//! reproduces.
//!
//! Node sends one `POST` with a query per package, waits at most 10 seconds and treats every failure as "no
//! findings": a status outside 2xx, a connection that fails, a body that is not JSON. This module reproduces the
//! status case, the answer that lists nothing and the answer whose records [`super::finding::map_record`] maps exactly.
//! Everything else is the reason to hand the run to Node, which then asks again and prints whatever it finds: a failed
//! request is no evidence, and a record of another shape may map to an error that empties the whole scan.

use std::time::{Duration, Instant};

use serde_json::Value;

use super::finding::{map_record, Vuln};
use super::report::Package;
use crate::http::{node_fetch, HttpClient, HttpConfig, HttpError};
use crate::js::json_string;

pub(crate) const URL: &str = "https://api.osv.dev/v1/querybatch";

/// `timeoutMs` of `fetchVulnerabilities`, which aborts the whole request, body included.
const TIMEOUT: Duration = Duration::from_secs(10);

/// `JSON.stringify({ queries })`.
pub(super) fn query_body(packages: &[Package<'_>]) -> String {
    let queries: Vec<String> = packages
        .iter()
        .map(|package| {
            format!(
                "{{\"package\":{{\"ecosystem\":\"npm\",\"name\":{}}},\"version\":{}}}",
                json_string(package.name),
                json_string(package.version)
            )
        })
        .collect();

    format!("{{\"queries\":[{}]}}", queries.join(","))
}

/// What an OSV answer lists for the packages asked about, mapped as the handler maps it.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Answer {
    /// How many findings the answer lists in all: the number of the progress row, whatever the severity.
    pub(super) count: usize,
    /// The findings of each package that has any, by its position in the request.
    pub(super) found: Vec<(usize, Vec<Vuln>)>,
}

/// What the answer `text` lists for the first `scanned` packages, or `None` when it is not the JSON object Node reads
/// the same way, or a record in it is one [`map_record`] does not map exactly (see [`super::finding`]).
///
/// A record the batch endpoint documents (an `id` and a `modified`) maps to the severity `UNKNOWN`, which no
/// `--severity` level lets through. A record with a CVSS score, a `database_specific` severity, aliases, fixed versions
/// or a summary may reach the report.
pub(super) fn read_answer(text: &str, scanned: usize) -> Option<Answer> {
    let Ok(Value::Object(answer)) = serde_json::from_str::<Value>(text) else {
        return None;
    };
    let Some(Value::Array(results)) = answer.get("results") else {
        return None;
    };
    let mut read = Answer::default();

    for (index, result) in results.iter().enumerate() {
        let Value::Object(result) = result else {
            return None;
        };
        let vulns = match result.get("vulns") {
            None | Some(Value::Null) => continue,
            Some(Value::Array(vulns)) => vulns,
            Some(_) => return None,
        };

        // Node reads the answer for the packages it asked about and ignores a longer list.
        if index >= scanned {
            continue;
        }

        let mapped = vulns.iter().map(map_record).collect::<Option<Vec<_>>>()?;

        if !mapped.is_empty() {
            read.count += mapped.len();
            read.found.push((index, mapped));
        }
    }

    Some(read)
}

/// Asks OSV about `packages` and returns what it lists and how long it took, or the reason to hand the run to Node.
pub(super) fn scan(url: &str, packages: &[Package<'_>]) -> Result<(Answer, Duration), String> {
    let client = HttpClient::new(node_fetch::fetch_config(HttpConfig::from_env(TIMEOUT, TIMEOUT), TIMEOUT));
    let started = Instant::now();
    let answer = client.post_json(url, &[], &query_body(packages));
    let took = started.elapsed();

    match answer {
        // `!response.ok` is an empty result in Node.
        Err(HttpError::Status { .. }) => Ok((Answer::default(), took)),
        Err(error) => Err(format!("the request to OSV did not end in an answer Node reads the same way: {error}")),
        Ok(response) => {
            let text = response.text().map_err(|error| format!("the answer is not UTF-8 text: {error}"))?;

            read_answer(text, packages.len()).map(|read| (read, took)).ok_or_else(|| {
                "the answer lists findings Node maps differently, or is not the JSON object Node reads the same way"
                    .to_owned()
            })
        }
    }
}

/// [`scan`] for a caller that has no use for a finding (`vis check`): how long it took when the answer lists nothing,
/// or the reason to hand the run to Node.
pub(crate) fn scan_is_clean(url: &str, packages: &[Package<'_>]) -> Result<Duration, String> {
    match scan(url, packages)? {
        (read, took) if read.count == 0 => Ok(took),
        _ => Err("the answer lists findings, or is not the JSON object Node reads the same way".to_owned()),
    }
}
