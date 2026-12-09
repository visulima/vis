use napi::bindgen_prelude::*;
use napi_derive::napi;
use task_runner_core as core;

/// A package name and the version a lockfile resolves it to.
#[napi(object, object_from_js = false)]
pub struct NativeResolvedVersion {
    pub name: String,
    pub version: String,
}

fn versions(pairs: Vec<(String, String)>) -> Vec<NativeResolvedVersion> {
    pairs.into_iter().map(|(name, version)| NativeResolvedVersion { name, version }).collect()
}

/// `parsePnpmLockfile`: resolved versions from a `pnpm-lock.yaml`, first occurrence of each name first.
#[napi]
pub fn parse_pnpm_lockfile(content: String) -> Vec<NativeResolvedVersion> {
    versions(core::parse_pnpm_lockfile(&content))
}

/// `parseYarnLockfile`: resolved versions from a `yarn.lock` (Classic or Berry), first occurrence of each name first.
#[napi]
pub fn parse_yarn_lockfile(content: String) -> Vec<NativeResolvedVersion> {
    versions(core::parse_yarn_lockfile(&content))
}

#[napi(object, object_from_js = false)]
pub struct NativeImportSpecifier {
    pub specifier: String,
    pub type_only: bool,
}

/// The import specifiers of each source file (comments stripped), or `null` for one that cannot be read, in the
/// order of `paths`.
#[napi]
pub async fn extract_import_specifiers(paths: Vec<String>) -> Result<Vec<Option<Vec<NativeImportSpecifier>>>> {
    let found = tokio::task::spawn_blocking(move || core::extract_specifiers_from_files(&paths))
        .await
        .map_err(|error| Error::new(Status::GenericFailure, error.to_string()))?;

    Ok(found
        .into_iter()
        .map(|file| {
            file.map(|specifiers| {
                specifiers
                    .into_iter()
                    .map(|found| NativeImportSpecifier { specifier: found.specifier, type_only: found.type_only })
                    .collect()
            })
        })
        .collect())
}

/// A changed file's owner: `kind` is `"listed"` (the `fileOwners` entry, `projects` possibly empty), `"project"`
/// (`projects` holds the one owner) or `"nobody"`.
#[napi(object, object_from_js = false)]
pub struct NativeFileOwner {
    pub kind: String,
    pub projects: Vec<String>,
}

/// `findProjectForFile` for every changed file, `fileOwners` first. `roots` are `[name, root]` pairs and
/// `owners` `[file, projects]` pairs, in the order of their objects.
#[napi]
pub fn classify_changed_files(
    files: Vec<String>,
    root_names: Vec<String>,
    roots: Vec<String>,
    owner_files: Vec<String>,
    owners: Vec<Vec<String>>,
) -> Vec<NativeFileOwner> {
    let roots: Vec<(String, String)> = root_names.into_iter().zip(roots).collect();
    let owners: Vec<(String, Vec<String>)> = owner_files.into_iter().zip(owners).collect();

    core::classify_changed_files(&files, &roots, &owners)
        .into_iter()
        .map(|owner| match owner {
            core::FileOwner::Listed(projects) => NativeFileOwner { kind: "listed".to_owned(), projects },
            core::FileOwner::Project(project) => {
                NativeFileOwner { kind: "project".to_owned(), projects: vec![project] }
            }
            core::FileOwner::Nobody => NativeFileOwner { kind: "nobody".to_owned(), projects: Vec::new() },
        })
        .collect()
}

#[napi(object, object_from_js = false)]
pub struct NativeExpansion {
    pub affected: Vec<String>,
    pub downstream: Vec<String>,
    pub upstream: Vec<String>,
}

fn scope(value: &str) -> core::Scope {
    match value {
        "deep" => core::Scope::Deep,
        "direct" => core::Scope::Direct,
        _ => core::Scope::None,
    }
}

/// `expandAffected`: the changed projects plus their dependents and dependencies as far as each scope (`"none"`,
/// `"direct"`, `"deep"`) says. The project graph comes as its keys and their dependency targets, in entry order.
#[napi]
pub fn expand_affected(
    changed: Vec<String>,
    projects: Vec<String>,
    dependencies: Vec<Vec<String>>,
    downstream: String,
    upstream: String,
) -> NativeExpansion {
    let graph: Vec<(String, Vec<String>)> = projects.into_iter().zip(dependencies).collect();
    let expansion = core::expand_affected(&changed, &graph, scope(&downstream), scope(&upstream));

    NativeExpansion { affected: expansion.affected, downstream: expansion.downstream, upstream: expansion.upstream }
}
