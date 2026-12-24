//! `convertPrekConfig` of `src/commands/hook/prek.ts`: a parsed prek config into the `config.json` of the hooks directory
//! and the notes the command prints about what it could not carry over.
//!
//! A value of a type the JavaScript there would treat differently from the shape it is written for (a string where a list
//! is looped over, a number where text is read, ...) is `Err`: the run goes to Node, which loops over the characters, throws,
//! or writes what it writes.

use super::value::Value;
use crate::js::{is_js_whitespace, trim, PROTOTYPE_NAMES};
use crate::json::Json;
use crate::migrate::Declined;

/// `REMOTE_HOOK_BUILTIN_MAP`: remote `pre-commit-hooks` ids that have a bundled equivalent.
const REMOTE_HOOK_BUILTINS: [(&str, &str); 5] = [
    ("pre-commit/pre-commit-hooks#check-json", "check-json"),
    ("pre-commit/pre-commit-hooks#check-merge-conflict", "check-merge-conflict"),
    ("pre-commit/pre-commit-hooks#end-of-file-fixer", "end-of-file-fixer"),
    ("pre-commit/pre-commit-hooks#mixed-line-ending", "mixed-line-ending"),
    ("pre-commit/pre-commit-hooks#trailing-whitespace", "trailing-whitespace"),
];

/// `PREK_TRANSLATABLE_LANGUAGES`.
const TRANSLATABLE_LANGUAGES: [&str; 3] = ["fail", "script", "system"];

/// `PREK_SUPPORTED_STAGES`.
const SUPPORTED_STAGES: [&str; 10] = [
    "commit-msg",
    "post-checkout",
    "post-commit",
    "post-merge",
    "post-rewrite",
    "pre-commit",
    "pre-merge-commit",
    "pre-push",
    "pre-rebase",
    "prepare-commit-msg",
];

/// `PREK_STAGES_WITH_GIT_ARGS`.
const STAGES_WITH_GIT_ARGS: [&str; 6] =
    ["commit-msg", "post-checkout", "post-merge", "post-rewrite", "pre-rebase", "prepare-commit-msg"];

/// `PREK_STAGE_ALIASES`.
fn map_stage(stage: &str) -> Result<&str, Declined> {
    // The lookup is on a plain object, which answers for the members it inherits.
    if PROTOTYPE_NAMES.contains(&stage) {
        return Err("a stage named like a member of Object.prototype");
    }

    Ok(match stage {
        "commit" => "pre-commit",
        "merge-commit" => "pre-merge-commit",
        "push" => "pre-push",
        other => other,
    })
}

pub(super) struct Skipped {
    pub(super) hook_id: String,
    pub(super) reason: String,
    pub(super) repo: String,
}

/// An `additional_dependencies` entry that can be put in `package.json`.
pub(super) struct Dependency {
    pub(super) name: String,
    pub(super) version: String,
}

pub(super) struct Conversion {
    pub(super) dependencies: Vec<Dependency>,
    /// The `config.json` document, without a trailing newline.
    pub(super) config: Json,
    /// The stages that got a script, in order.
    pub(super) stages: Vec<String>,
    pub(super) dropped: Vec<String>,
    pub(super) manual: Vec<String>,
    pub(super) skipped: Vec<Skipped>,
}

/// `normalizeRepoKey`: the `owner/repo` of a GitHub URL (`/github\.com[/:]([^/\s]+\/[^/\s.]+)/i`), or the URL itself.
fn repo_key(url: &str) -> &str {
    let bytes = url.as_bytes();

    for start in 0..bytes.len() {
        if !bytes[start..].get(..10).is_some_and(|head| head.eq_ignore_ascii_case(b"github.com")) {
            continue;
        }

        let after = &url[start + 10..];

        if !after.starts_with(['/', ':']) {
            continue;
        }

        let rest = &after[1..];
        let owner = rest.find(|character: char| character == '/' || is_js_whitespace(character)).unwrap_or(rest.len());

        if owner == 0 || !rest[owner..].starts_with('/') {
            continue;
        }

        let name = &rest[owner + 1..];
        let name_end = name
            .find(|character: char| matches!(character, '/' | '.') || is_js_whitespace(character))
            .unwrap_or(name.len());

        if name_end == 0 {
            continue;
        }

        return &rest[..owner + 1 + name_end];
    }

    url
}

/// `parseAdditionalDep`: `None` for a pip-style pin.
fn parse_dependency(spec: &str) -> Option<Dependency> {
    // `/[<>=!~]=/`
    let characters: Vec<char> = spec.chars().collect();

    if characters.windows(2).any(|pair| matches!(pair[0], '<' | '>' | '=' | '!' | '~') && pair[1] == '=') {
        return None;
    }

    let latest = || "latest".to_owned();
    let version_of = |at: usize| {
        let version = trim(&spec[at + 1..]);

        if version.is_empty() {
            latest()
        } else {
            version.to_owned()
        }
    };

    // A scoped package starts with `@`: its version follows the second `@`.
    let at = match spec.strip_prefix('@') {
        Some(scoped) => scoped.find('@').map(|index| index + 1),
        None => spec.find('@'),
    };

    Some(match at {
        None => Dependency { name: spec.to_owned(), version: latest() },
        Some(at) => Dependency { name: spec[..at].to_owned(), version: version_of(at) },
    })
}

fn string(text: &str) -> Json {
    Json::Str(text.to_owned())
}

fn strings(items: &[&str]) -> Json {
    Json::Array(items.iter().map(|item| string(item)).collect())
}

/// `resolveStages`.
fn hook_stages(hook: &Value, default_stages: Option<&Value>) -> Result<Vec<String>, Declined> {
    // `entry.stages && entry.stages.length > 0 ? entry.stages : (defaultStages ?? ["pre-commit"])`
    let own = match hook.get("stages") {
        None | Some(Value::Null | Value::Bool(false)) => None,
        Some(Value::Str(text)) if text.is_empty() => None,
        Some(Value::Seq(items)) if items.is_empty() => None,
        Some(Value::Seq(_)) => Some(Value::texts(hook.get("stages"))?),
        Some(_) => return Err("a `stages` value that is not a list"),
    };

    let raw = match own {
        Some(list) => list,
        None => match default_stages {
            None | Some(Value::Null) => vec!["pre-commit"],
            Some(_) => Value::texts(default_stages)?,
        },
    };

    raw.into_iter().map(|stage| map_stage(stage).map(str::to_owned)).collect()
}

/// `buildHookEntry`.
fn build_entry(hook: &Value, hook_id: &str, stage: &str, builtin: Option<&str>) -> Result<Json, Declined> {
    let uses_git_args = STAGES_WITH_GIT_ARGS.contains(&stage);
    let mut entry: Vec<(String, Json)> = vec![("id".to_owned(), string(hook_id))];
    let name = Value::text_if_truthy(hook.get("name"))?;

    if let Some(name) = name {
        entry.push(("name".to_owned(), string(name)));
    }

    if matches!(hook.get("language"), Some(Value::Str(language)) if language == "fail") {
        // `raw.entry ?? raw.name ?? hookId`
        let text = match Value::text(hook.get("entry"))? {
            Some(text) => text.to_owned(),
            None => match Value::text(hook.get("name"))? {
                Some(text) => text.to_owned(),
                None => hook_id.to_owned(),
            },
        };

        entry.push(("fail".to_owned(), Json::Str(text)));

        return Ok(Json::Object(entry));
    }

    if let Some(builtin) = builtin {
        entry.push(("builtin".to_owned(), string(builtin)));
    } else if let Some(command) = Value::text_if_truthy(hook.get("entry"))? {
        entry.push(("entry".to_owned(), string(command)));
    }

    if let Some(Value::Seq(items)) = hook.get("args") {
        if !items.is_empty() {
            entry.push(("args".to_owned(), strings(&Value::texts(hook.get("args"))?)));
        }
    }

    // Filters only apply to the discovered file set, which the stages git passes arguments to do not have.
    if !uses_git_args {
        if let Some(files) = Value::text_if_truthy(hook.get("files"))? {
            entry.push(("files".to_owned(), string(files)));
        }

        if let Some(exclude) = Value::text_if_truthy(hook.get("exclude"))? {
            entry.push(("exclude".to_owned(), string(exclude)));
        }

        for (key, field) in [("types", "types"), ("typesOr", "types_or"), ("excludeTypes", "exclude_types")] {
            let list = Value::texts(hook.get(field))?;

            if !list.is_empty() {
                entry.push((key.to_owned(), strings(&list)));
            }
        }
    }

    if matches!(hook.get("pass_filenames"), Some(Value::Bool(false))) || uses_git_args {
        entry.push(("passFilenames".to_owned(), Json::Bool(false)));
    }

    if uses_git_args || Value::truthy(hook.get("always_run"))? {
        entry.push(("alwaysRun".to_owned(), Json::Bool(true)));
    }

    if Value::truthy(hook.get("verbose"))? {
        entry.push(("verbose".to_owned(), Json::Bool(true)));
    }

    Ok(Json::Object(entry))
}

/// `convertPrekConfig`.
pub(super) fn convert(config: &Value) -> Result<Conversion, Declined> {
    let mut stages: Vec<(String, Vec<Json>)> = Vec::new();
    let mut skipped = Vec::new();
    let mut dropped = Vec::new();
    let mut manual = Vec::new();
    let mut dependencies = Vec::new();

    if Value::truthy(config.get("files"))? || Value::truthy(config.get("exclude"))? {
        dropped.push("top-level files/exclude filter dropped — apply it per hook if needed".to_owned());
    }

    for repo in Value::items(config.get("repos"))? {
        if !matches!(repo, Value::Map(_)) {
            return Err("a repository entry that is not a mapping");
        }

        let repo_name = Value::text(repo.get("repo"))?.unwrap_or("<unknown>");
        let is_local = repo_name == "local";
        let key = (!is_local).then(|| repo_key(repo_name));

        for hook in Value::items(repo.get("hooks"))? {
            if !matches!(hook, Value::Map(_)) {
                return Err("a hook that is not a mapping");
            }

            let hook_id = Value::text(hook.get("id"))?.unwrap_or("<unknown>");
            let mut builtin: Option<&str> = None;

            if is_local {
                let language = Value::text(hook.get("language"))?.unwrap_or("system");

                if !TRANSLATABLE_LANGUAGES.contains(&language) {
                    skipped.push(Skipped {
                        hook_id: hook_id.to_owned(),
                        reason: format!(
                            "language \"{language}\" needs an isolated toolchain — run via prek or reimplement as a system command"
                        ),
                        repo: repo_name.to_owned(),
                    });

                    continue;
                }

                if language != "fail" && Value::text_if_truthy(hook.get("entry"))?.is_none() {
                    skipped.push(Skipped {
                        hook_id: hook_id.to_owned(),
                        reason: "missing `entry`".to_owned(),
                        repo: repo_name.to_owned(),
                    });

                    continue;
                }
            } else {
                if let Some(key) = key.filter(|key| !key.is_empty()) {
                    let lookup = format!("{key}#{hook_id}");

                    builtin =
                        REMOTE_HOOK_BUILTINS.iter().find(|(name, _)| *name == lookup).map(|(_, builtin)| *builtin);
                }

                if builtin.is_none() {
                    let rev = match repo.get("rev") {
                        None | Some(Value::Null) => "?".to_owned(),
                        Some(Value::Str(text)) => text.clone(),
                        Some(Value::Bool(value)) => value.to_string(),
                        Some(_) => return Err("a `rev` that is not text"),
                    };

                    skipped.push(Skipped {
                        hook_id: hook_id.to_owned(),
                        reason: format!(
                            "remote repo \"{repo_name}\"@{rev} has no bundled equivalent — run via prek or replace with a system command"
                        ),
                        repo: repo_name.to_owned(),
                    });

                    continue;
                }
            }

            // `collectAdditionalDeps`
            if let Some(Value::Seq(specs)) = hook.get("additional_dependencies") {
                for spec in specs {
                    let Value::Str(spec) = spec else {
                        return Err("an additional dependency that is not text");
                    };

                    match parse_dependency(spec) {
                        Some(dependency) => dependencies.push(dependency),
                        None => manual.push(format!(
                            "\"{hook_id}\": additional_dependency \"{spec}\" uses a pip-style pin and cannot be added to package.json — install manually."
                        )),
                    }
                }
            }

            // `unknownTypes`: the vis overlay of the tag universe lives in the Node bundle, so a tag the prek universe does not
            // hold is Node's.
            for field in ["types", "types_or", "exclude_types"] {
                for tag in Value::texts(hook.get(field))? {
                    if !prek_identify::tags::ALL_TAGS.contains(&tag) {
                        return Err("a type outside the universe the native binary knows");
                    }
                }
            }

            for stage in hook_stages(hook, config.get("default_stages"))? {
                if stage == "manual" {
                    continue;
                }

                if !SUPPORTED_STAGES.contains(&stage.as_str()) {
                    skipped.push(Skipped {
                        hook_id: hook_id.to_owned(),
                        reason: format!("unsupported stage \"{stage}\""),
                        repo: repo_name.to_owned(),
                    });

                    continue;
                }

                let entry = build_entry(hook, hook_id, &stage, builtin)?;

                match stages.iter_mut().find(|(name, _)| *name == stage) {
                    Some((_, entries)) => entries.push(entry),
                    None => stages.push((stage, vec![entry])),
                }
            }
        }
    }

    let names: Vec<String> = stages.iter().map(|(name, _)| name.clone()).collect();
    let mut document = vec![(
        "stages".to_owned(),
        Json::Object(stages.into_iter().map(|(name, entries)| (name, Json::Array(entries))).collect()),
    )];

    document.push(("version".to_owned(), Json::Int(1)));

    if Value::truthy(config.get("fail_fast"))? {
        document.push(("failFast".to_owned(), Json::Bool(true)));
    }

    Ok(Conversion { config: Json::Object(document), dependencies, dropped, manual, skipped, stages: names })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_github_url_is_reduced_to_its_slug() {
        for (url, key) in [
            ("https://github.com/pre-commit/pre-commit-hooks", "pre-commit/pre-commit-hooks"),
            ("https://github.com/pre-commit/pre-commit-hooks.git", "pre-commit/pre-commit-hooks"),
            ("git@github.com:pre-commit/pre-commit-hooks.git", "pre-commit/pre-commit-hooks"),
            ("https://GitHub.COM/Owner/Repo/extra", "Owner/Repo"),
            ("https://github.com/owner", "https://github.com/owner"),
            ("https://github.com//repo", "https://github.com//repo"),
            ("https://github.com/owner/.git", "https://github.com/owner/.git"),
            ("https://example.com/github.com/a/b", "a/b"),
            ("https://github.com/a b/c d", "https://github.com/a b/c d"),
            ("local", "local"),
            ("", ""),
        ] {
            assert_eq!(repo_key(url), key, "{url}");
        }
    }

    #[test]
    fn a_dependency_is_a_package_and_a_version() {
        let split = |spec: &str| parse_dependency(spec).map(|dependency| (dependency.name, dependency.version));
        let pair = |name: &str, version: &str| Some((name.to_owned(), version.to_owned()));

        assert_eq!(split("eslint"), pair("eslint", "latest"));
        assert_eq!(split("eslint@9.0.0"), pair("eslint", "9.0.0"));
        assert_eq!(split("eslint@"), pair("eslint", "latest"));
        assert_eq!(split("eslint@ ^9 "), pair("eslint", "^9"));
        assert_eq!(split("@scope/pkg"), pair("@scope/pkg", "latest"));
        assert_eq!(split("@scope/pkg@^1.2"), pair("@scope/pkg", "^1.2"));
        assert_eq!(split("black==24.1.0"), None);
        assert_eq!(split("flake8>=6"), None);
        assert_eq!(split("pkg~=1.0"), None);
        assert_eq!(split("pkg!=1.0"), None);
    }

    #[test]
    fn a_stage_named_like_a_member_of_object_prototype_is_nodes() {
        assert_eq!(map_stage("push"), Ok("pre-push"));
        assert_eq!(map_stage("commit"), Ok("pre-commit"));
        assert_eq!(map_stage("manual"), Ok("manual"));
        assert!(map_stage("constructor").is_err());
        assert!(map_stage("toString").is_err());
    }
}
