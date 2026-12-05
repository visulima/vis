//! The lockfile check `vis install` runs around the package manager: `verifyInstallLockfile` of
//! `src/security/install-verification.ts` and `verifyLockfileForInstall` of `src/commands/install/handler.ts`.
//!
//! Node evaluates the `firstSeen` and `publisherChange` policies over the locked closure before the manager starts, when a
//! lockfile exists, and again after it, when the install created or changed the lockfile. Entries that passed are kept in
//! `~/.vis/cache/lockfile-verified/<key>.json` (`{"entries": [...]}`, sorted), keyed by the policy settings, the workspace
//! root and its `.npmrc`, so a repeat run asks the registry only about the entries it has not seen. This module reads and
//! writes the same file under the same key, asks the registry through the packument cache `getPackument` shares (see
//! [`crate::inspect`]), and prints what the handler prints:
//!
//! - one warning per policy that could not run (one package the registry refused with an error status, while one policy
//!   runs), and then nothing is put on record;
//! - the rejection (`✗ ...`, one line per blocked version, the settings that change each policy), exit 1;
//! - otherwise, without `--silent`, the pass line with the number of entries asked about.
//!
//! The binary answers for a pnpm lockfile only (the one lockfile this crate reads as `@visulima/package` does, see
//! [`crate::pnpm_lock`]), with the config Node merges when it has no `security` key (a `security` key keeps the whole run in
//! Node), and only for a frozen install: a run whose flags let the manager write the lockfile is Node's (see
//! `crate::install`), because the check after the manager can no longer hand over. Everything the check before the manager
//! cannot reproduce exactly is a hand-off, decided before anything is printed or written ([`prepare`] and [`before`]): a
//! proxy, CA or Node option in the environment, a registry credential or an `.npmrc` that refers to the environment, pnpm's
//! own release-age exclusions, a ledger this crate does not parse as `JSON.parse` does, a lockfile or packument it does not
//! read exactly (a redirect, a byte-order mark, a body `JSON.parse` takes and this crate does not, a publish time in a form
//! other than the one registries write), a request that fails without a status, and a refusal by status of more than one
//! package, or while both policies run. pnpm does not change the lockfile of a frozen install, so the check after the
//! manager is a safety net: what it cannot read exactly rejects the lockfile (see [`after`]).

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::cache::dirs::vis_cache_dir;
use crate::http::HttpError;
use crate::inspect::{CacheAction, Packuments};
use crate::keys_refresh::FETCH_TIMEOUT;
use crate::output::STREAM_LIMIT;
use crate::pail::{Layout, Level};
use crate::pnpm_lock;
use crate::security_verify_online::{self, Failure, FirstSeen, Package, Policies};

/// How many packuments are asked for at once. Node asks eight at a time (`DEFAULT_MARSHALL_CONCURRENCY`); the answers and
/// their order do not depend on it, so the binary asks sixteen, the network concurrency pnpm uses by default.
const WORKERS: usize = 16;

/// `DEFAULT_TRUST_IGNORE_AFTER` of `install-verification.ts`, the `ignoreAfter` of the default `publisherChange` policy.
const TRUST_IGNORE_AFTER: u64 = 43_200;

/// The `OPT_OUT` lines of `install-verification.ts`: the settings that change each policy.
const FIRST_SEEN_OPT_OUT: &str = "security.policies.firstSeen.minutes (0 turns the cooldown off), security.policies.firstSeen.exclude for one package, or MARSHALL_DISABLE_MIN_RELEASE_AGE=1 for one run";
const PUBLISHER_OPT_OUT: &str = "security.policies.publisherChange.mode: \"off\", security.policies.publisherChange.exclude for one package, or MARSHALL_DISABLE_PROVENANCE=1 for one run";

/// The `MARSHALL_*` variables Node reads for this check. Each turns one policy off for a run (`isMarshallDisabled`).
pub(crate) const VARIABLES: [&str; 2] = ["MARSHALL_DISABLE_MIN_RELEASE_AGE", "MARSHALL_DISABLE_PROVENANCE"];

/// When the check runs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum When {
    Before,
    After,
}

/// The check of one run: where it reads, which policies run, and where the ledger is.
pub(crate) struct Check {
    root: PathBuf,
    first_seen: bool,
    publisher: bool,
    ledger: PathBuf,
}

/// What a check prints and writes.
#[derive(Default)]
pub(crate) struct Report {
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    /// The lockfile was rejected: exit 1.
    pub(crate) rejected: bool,
    cache: Vec<CacheAction>,
    /// The ledger file and its new text.
    ledger: Option<(PathBuf, String)>,
}

impl Report {
    /// Writes the packument cache and the ledger, as Node does while it checks. A write of the ledger that fails is
    /// dropped, as `writeLedger` drops it; one of the cache is the reason for a hand-off (the caller only commits once it
    /// is sure to answer, and a failed cache write in Node fails the policy).
    pub(crate) fn commit(&self) -> Result<(), String> {
        crate::inspect::commit(&self.cache)?;

        if let Some((file, text)) = &self.ledger {
            if let Some(directory) = file.parent() {
                let _ = fs::create_dir_all(directory).and_then(|()| fs::write(file, text));
            }
        }

        Ok(())
    }
}

/// `isTruthyEnv`: set to anything but an empty string, `0`, `false` or `no` (trimmed, any case). `None` for a value that
/// is not text, which Node would read through a lossy decode.
fn truthy(name: &str) -> Option<bool> {
    match env::var_os(name) {
        None => Some(false),
        Some(value) => {
            let value = crate::js::trim(value.to_str()?).to_lowercase();

            Some(!matches!(value.as_str(), "" | "0" | "false" | "no"))
        }
    }
}

/// The check `vis install` runs from `root` (the directory Node passes as the workspace root) for `manager`, `None` when it
/// runs none (`--offline`, or both policies turned off for the run), or the reason for a hand-off. Decided before anything
/// is printed: the check after the manager cannot hand over, so everything it could need is settled here.
pub(crate) fn prepare(root: &Path, manager: &str, offline: bool) -> Result<Option<Check>, String> {
    if offline {
        return Ok(None);
    }

    let disabled = |name: &str| truthy(name).ok_or_else(|| format!("{name} is not text"));
    let first_seen = !disabled(VARIABLES[0])?;
    let publisher = !disabled(VARIABLES[1])?;

    if !first_seen && !publisher {
        return Ok(None);
    }

    if manager != "pnpm" {
        return Err(crate::process::reason::INSTALL_LOCKFILE_UNREAD.to_owned());
    }

    // The registry, its address and the cache directory: the same gates as every lookup, checked for every registry an
    // `.npmrc` names, because the check after the manager may ask about any package.
    Packuments::new(root.to_path_buf(), FETCH_TIMEOUT)?.check_registries()?;

    // Without an `exclude` of its own the cooldown honours pnpm's `minimumReleaseAgeExclude`, which also enters the key
    // of the ledger. A workspace that has one is Node's.
    if crate::security_verify_lockfile::lists_native_exclusions(root) {
        return Err("pnpm-workspace.yaml lists minimumReleaseAgeExclude, which Node reads as the firstSeen exclusions"
            .to_owned());
    }

    let root_text = root.to_str().ok_or("the working directory is not text")?;
    let cache = vis_cache_dir().ok_or("no cache directory (HOME is not a plain absolute path)")?;
    let key = policy_key(first_seen, publisher, root, root_text)?;
    let check = Check { root: root.to_path_buf(), first_seen, publisher, ledger: ledger_file(&cache, &key) };

    // A ledger this crate does not read as Node does would decide which entries are asked about.
    read_ledger(&check.ledger)?;

    Ok(Some(check))
}

/// `<cache>/lockfile-verified/<key>.json`.
fn ledger_file(cache: &str, key: &str) -> PathBuf {
    Path::new(cache).join("lockfile-verified").join(format!("{key}.json"))
}

/// `policyKey`: the first 24 hex digits of the SHA-256 of `JSON.stringify({exclude, ignoreAfter, minutes, npmrc, policies,
/// trustExclude, workspaceRoot})`. With no `security` key and no exclusions of pnpm's the cooldown is the default (1440
/// minutes, no exclusions) and the trust policy the default one (`ignoreAfter` 43200, no exclusions), whichever policy the
/// environment turns off; `npmrc` is the hash of `<root>/.npmrc` and absent without one.
fn policy_key(first_seen: bool, publisher: bool, root: &Path, root_text: &str) -> Result<String, String> {
    let mut text = format!(
        "{{\"exclude\":[],\"ignoreAfter\":{TRUST_IGNORE_AFTER},\"minutes\":{}",
        security_verify_online::DEFAULT_FIRST_SEEN_MINUTES
    );

    // `JSON.stringify` leaves out a member whose value is `undefined`: no `.npmrc`, and the trust policy's `exclude`.
    match fs::read(root.join(".npmrc")) {
        Ok(bytes) => text.push_str(&format!(",\"npmrc\":\"{}\"", hex(&Sha256::digest(&bytes)))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("the .npmrc cannot be read: {error}")),
    }

    let policies: Vec<&str> = [(first_seen, "firstSeen"), (publisher, "publisherChange")]
        .into_iter()
        .filter_map(|(on, name)| on.then_some(name))
        .collect();

    text.push_str(&format!(
        ",\"policies\":{},\"workspaceRoot\":{}}}",
        serde_json::to_string(&policies).map_err(|error| error.to_string())?,
        serde_json::to_string(root_text).map_err(|error| error.to_string())?,
    ));

    Ok(hex(&Sha256::digest(text.as_bytes()))[..24].to_owned())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// `readLedger`: the entries on record, empty for a file that is missing, cannot be read or is not an object with an
/// `entries` list. The reason for a hand-off for text `JSON.parse` may read differently: a file that is not UTF-8, and one
/// this crate's parser refuses (`JSON.parse` takes a few documents it does not, such as lone surrogate escapes).
fn read_ledger(file: &Path) -> Result<HashSet<String>, String> {
    let Ok(bytes) = fs::read(file) else { return Ok(HashSet::new()) };
    // `readJsonSync` decodes with `TextDecoder`, which drops one byte-order mark.
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| "the lockfile ledger is not UTF-8".to_owned())?;
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|_| "the lockfile ledger is not JSON this crate reads".to_owned())?;

    Ok(match value.get("entries") {
        Some(serde_json::Value::Array(entries)) => {
            entries.iter().filter_map(|entry| entry.as_str().map(str::to_owned)).collect()
        }
        _ => HashSet::new(),
    })
}

/// `writeLedger`'s text: `JSON.stringify({entries: [...].toSorted()})`, sorted by UTF-16 code units as `toSorted` sorts.
fn ledger_text(entries: HashSet<String>) -> Result<String, String> {
    let mut entries: Vec<String> = entries.into_iter().collect();

    entries.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));

    Ok(format!("{{\"entries\":{}}}", serde_json::to_string(&entries).map_err(|error| error.to_string())?))
}

/// `lockfileFingerprint`: the hash of the lockfile's text (read as UTF-8, with the replacement character for a byte that is
/// not), or `None` when there is no lockfile to read.
pub(crate) fn fingerprint(root: &Path) -> Option<[u8; 32]> {
    let bytes = fs::read(root.join("pnpm-lock.yaml")).ok()?;

    Some(Sha256::digest(String::from_utf8_lossy(&bytes).as_bytes()).into())
}

/// The check before the manager, or the reason for a hand-off. An empty report when there is no lockfile, or no entry
/// the ledger does not hold.
pub(crate) fn before(check: &Check, layout: Layout, silent: bool) -> Result<Report, String> {
    run(check, When::Before, layout, silent).map_err(|failure| match failure {
        Failure::Registry { name, error, .. } => format!("the registry request for {name} failed: {error}"),
        Failure::Other(reason) => reason,
    })
}

/// The check after the manager, when it changed the lockfile of a frozen install (pnpm refuses to, so this is a safety
/// net). It cannot hand over: an answer this crate does not read exactly as Node does rejects the lockfile (exit 1), which
/// is stricter than Node, which reads more answers and fails open only when a request throws. Nothing goes on record then.
pub(crate) fn after(check: &Check, layout: Layout, silent: bool) -> Report {
    match run(check, When::After, layout, silent) {
        Ok(report) => report,
        Err(failure) => {
            let mut report = Report { rejected: true, ..Report::default() };
            let reason = match failure {
                Failure::Registry { name, error, cache, .. } => {
                    report.cache = cache;

                    format!("the registry request for {name} failed: {error}")
                }
                Failure::Other(reason) => reason,
            };
            let message = format!(
                "\u{2717} Lockfile could not be checked against supply-chain policies after the install: {reason}. The packages are already in node_modules.\n  Run `vis security verify-lockfile` to see the same check on its own."
            );

            report.stderr = layout
                .block_fitting_with_dash(Level::Error, &message)
                .unwrap_or_else(|| layout.block(Level::Error, &message));

            report
        }
    }
}

impl Check {
    /// The policies that run, in the order of Node's registry.
    fn policies(&self) -> Vec<&'static str> {
        [(self.first_seen, "firstSeen"), (self.publisher, "publisherChange")]
            .into_iter()
            .filter_map(|(on, name)| on.then_some(name))
            .collect()
    }
}

/// The warning for a policy that could not run, as the handler prints it.
fn warning(layout: Layout, policy: &str, reason: &str) -> String {
    let message = format!(
        "Could not check the lockfile against {policy}: {reason} The check was skipped; run `vis security verify-lockfile` to retry."
    );

    layout.block_fitting(Level::Warning, &message).unwrap_or_else(|| layout.block(Level::Warning, &message))
}

/// `verifyInstallLockfile` and the report of `verifyLockfileForInstall`.
fn run(check: &Check, when: When, layout: Layout, silent: bool) -> Result<Report, Failure> {
    // No lockfile, or one that cannot be read: Node has no fingerprint and skips the check.
    let Ok(bytes) = fs::read(check.root.join("pnpm-lock.yaml")) else { return Ok(Report::default()) };
    let locked =
        pnpm_lock::parse(&bytes).ok_or_else(|| "pnpm-lock.yaml is not text this crate reads exactly".to_owned())?;
    // After the manager a ledger that no longer parses (another run writing it meanwhile) counts as empty, as Node reads
    // it: every entry is checked, none skipped.
    let verified = match when {
        When::Before => read_ledger(&check.ledger)?,
        When::After => read_ledger(&check.ledger).unwrap_or_default(),
    };
    let pending: Vec<Package<'_>> = locked
        .iter()
        .filter(|entry| !verified.contains(&format!("{}@{}", entry.name, entry.version)))
        .map(|entry| Package { name: &entry.name, version: &entry.version })
        .collect();

    if pending.is_empty() {
        return Ok(Report::default());
    }

    let first_seen = FirstSeen::standard();
    let policies = Policies { first_seen: check.first_seen.then_some(&first_seen), publisher: check.publisher };
    let registry = Packuments::new(check.root.clone(), FETCH_TIMEOUT)?;
    let mut report = Report::default();

    let verdict = match security_verify_online::verify_with(&registry, &pending, policies, WORKERS, true) {
        Ok(verdict) => verdict,
        // A status is an answer Node reads the same way: each policy fails with it, nothing goes on record, and the install
        // goes on. That is reproduced only for one package and one policy: with several packages Node names the one whose
        // request ends first, and with both policies it asks again for the second, which may get another answer (a 429 or
        // a 503 that has cleared). Any other failure is Node's to meet before the manager, and a rejection after it.
        Err(Failure::Registry { name, error: HttpError::Status { code, .. }, several, cache })
            if !several && check.policies().len() == 1 =>
        {
            // The error `getPackument` throws for a status other than 200 and 404.
            let reason = format!("Registry returned {code} for {name}");

            for policy in check.policies() {
                report.stderr.push_str(&warning(layout, policy, &reason));
            }

            report.cache = cache;

            return Ok(report);
        }
        Err(failure) => return Err(failure),
    };

    // Every policy answered, so the entries nothing flagged go on record, each one whose packument names the version
    // with a publish time.
    let flagged: HashSet<String> = verdict.decisions.iter().map(security_verify_online::Decision::id).collect();
    let mut entries = verified;

    for &index in &verdict.judged {
        let id = format!("{}@{}", pending[index].name, pending[index].version);

        if !flagged.contains(&id) {
            entries.insert(id);
        }
    }

    report.ledger = Some((check.ledger.clone(), ledger_text(entries)?));
    report.cache = verdict.cache;

    if !verdict.decisions.is_empty() {
        let message = rejection(&verdict.decisions, pending.len(), when);
        let block = layout
            .block_fitting_with_dash(Level::Error, &message)
            .ok_or_else(|| "a line of the rejection holds a character pail measures differently".to_owned())?;

        if when == When::Before && block.len() > STREAM_LIMIT {
            return Err(Failure::Other("the rejection is longer than Node reliably delivers to a pipe".to_owned()));
        }

        report.stderr.push_str(&block);
        report.rejected = true;
    } else if !silent {
        let count = pending.len();
        let noun = if count == 1 { "entry" } else { "entries" };

        report.stdout.push_str(
            &layout
                .block(Level::Success, &format!("Lockfile passes supply-chain policies ({count} new {noun} checked).")),
        );
    }

    Ok(report)
}

/// `formatInstallVerificationFailure`: the headline, one line per blocked version, the settings that change each policy
/// that blocked, and where to look next.
fn rejection(decisions: &[security_verify_online::Decision], checked: usize, when: When) -> String {
    let next = match when {
        When::Before => "Nothing was installed.",
        When::After => "The packages are already in node_modules.",
    };
    let mut lines = vec![format!(
        "\u{2717} Lockfile failed supply-chain policy check ({} of {checked} entries checked). {next}",
        decisions.len()
    )];

    lines.extend(decisions.iter().map(security_verify_online::Decision::line));

    let mut policies: Vec<&str> = Vec::new();

    for decision in decisions {
        if !policies.contains(&decision.policy()) {
            policies.push(decision.policy());
        }
    }

    for policy in policies {
        let opt_out = if policy == "firstSeen" { FIRST_SEEN_OPT_OUT } else { PUBLISHER_OPT_OUT };

        lines.push(format!("  To change the {policy} check set {opt_out}."));
    }

    lines.push(
        "  Inspect recent changes to the lockfile before trusting it, or run `vis security verify-lockfile` to see the same check on its own."
            .to_owned(),
    );

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_key_is_the_hash_node_computes() {
        let dir = env::temp_dir().join(format!("vis-install-check-key-{}", std::process::id()));

        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // What `createHash("sha256").update(JSON.stringify({exclude, ignoreAfter, minutes, npmrc, policies, trustExclude,
        // workspaceRoot})).digest("hex").slice(0, 24)` gives in Node for the same settings, `npmrc` and `trustExclude`
        // being `undefined` in the first.
        assert_eq!(policy_key(true, true, &dir, "/work/app").unwrap(), "e5f6158cb60e348212116483");

        fs::write(dir.join(".npmrc"), "registry=http://127.0.0.1:1/\n").unwrap();

        assert_eq!(policy_key(false, true, &dir, "/work/app").unwrap(), "7a91d0785d3b7d9520e56d9f");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_ledger_is_read_and_written_as_node_does() {
        let dir = env::temp_dir().join(format!("vis-install-check-ledger-{}", std::process::id()));
        let file = dir.join("ledger.json");

        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        assert!(read_ledger(&file).unwrap().is_empty());

        for (text, expected) in [
            ("{\"entries\":[\"a@1.0.0\",2,\"b@1.0.0\"]}", vec!["a@1.0.0", "b@1.0.0"]),
            ("\u{feff}{\"entries\":[\"a@1.0.0\"]}", vec!["a@1.0.0"]),
            ("null", vec![]),
            ("[\"a@1.0.0\"]", vec![]),
            ("{\"entries\":\"a@1.0.0\"}", vec![]),
        ] {
            fs::write(&file, text).unwrap();

            let mut found: Vec<String> = read_ledger(&file).unwrap().into_iter().collect();

            found.sort();
            assert_eq!(found, expected, "{text}");
        }

        fs::write(&file, "{not json").unwrap();
        assert!(read_ledger(&file).is_err());
        fs::write(&file, b"{\"entries\":[\"\xff\"]}").unwrap();
        assert!(read_ledger(&file).is_err());

        let entries: HashSet<String> = ["b@1.0.0", "a@2.0.0", "\u{ff61}x", "\u{1f600}x"].map(str::to_owned).into();

        // UTF-16 order puts the surrogate pair of U+1F600 before U+FF61, where code point order would not.
        assert_eq!(
            ledger_text(entries).unwrap(),
            "{\"entries\":[\"a@2.0.0\",\"b@1.0.0\",\"\u{1f600}x\",\"\u{ff61}x\"]}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_disabling_variable_follows_is_truthy_env() {
        for (value, on) in [
            ("1", true),
            ("true", true),
            (" YES ", true),
            ("0", false),
            ("false", false),
            ("No", false),
            ("", false),
            ("  ", false),
        ] {
            // SAFETY: the tests of this module run on their own variable, which no other test reads.
            unsafe { env::set_var("VIS_INSTALL_CHECK_TRUTHY_TEST", value) };

            assert_eq!(truthy("VIS_INSTALL_CHECK_TRUTHY_TEST"), Some(on), "{value:?}");
        }

        unsafe { env::remove_var("VIS_INSTALL_CHECK_TRUTHY_TEST") };

        assert_eq!(truthy("VIS_INSTALL_CHECK_TRUTHY_TEST"), Some(false));
    }

    #[test]
    fn the_rejection_names_each_policy_once_and_what_to_do() {
        let decisions = vec![
            security_verify_online::tests_decision("p", "2.0.0"),
            security_verify_online::tests_decision("q", "1.0.0"),
        ];

        assert_eq!(
            rejection(&decisions, 5, When::Before),
            "\u{2717} Lockfile failed supply-chain policy check (2 of 5 entries checked). Nothing was installed.\n  [publisherChange] p@2.0.0 dropped\n  [publisherChange] q@1.0.0 dropped\n  To change the publisherChange check set security.policies.publisherChange.mode: \"off\", security.policies.publisherChange.exclude for one package, or MARSHALL_DISABLE_PROVENANCE=1 for one run.\n  Inspect recent changes to the lockfile before trusting it, or run `vis security verify-lockfile` to see the same check on its own."
        );
        assert!(rejection(&decisions, 5, When::After).contains("The packages are already in node_modules."));
    }
}
