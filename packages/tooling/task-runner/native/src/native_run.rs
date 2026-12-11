//! Inspection probes for the shared task-key and cache-entry code
//! (`task-runner-core`'s `run_key`, `cache_entry` and `cache_write`): the task keys,
//! the cache lookup and the cache write the native `vis run` performs, exposed so
//! the TypeScript suite can assert they equal Node's. Nothing in the engine calls them.

use napi_derive::napi;
use task_runner_core as core;

/// An edge of the project graph: `kind` is `static`, `dev` or `peer`.
#[napi(object)]
pub struct NativeRunDependency {
    pub project: String,
    pub kind: String,
}

/// A workspace project and its script for the run target.
#[napi(object)]
pub struct NativeRunProject {
    pub name: String,
    pub root: String,
    pub script: Option<String>,
    pub cache: Option<bool>,
    pub outputs: Option<Vec<String>>,
    pub dependencies: Option<Vec<NativeRunDependency>>,
}

/// The key of one task.
#[napi(object)]
pub struct NativeRunTaskKey {
    pub id: String,
    pub hash: String,
    pub dependencies: Vec<String>,
    pub keyed: bool,
}

/// The task keys of a run, or why they cannot be reproduced.
#[napi(object)]
pub struct NativeRunTaskKeys {
    pub keys: Vec<NativeRunTaskKey>,
    pub roots: Vec<String>,
    pub not_reproducible: Option<String>,
}

fn project(native: NativeRunProject) -> core::RunProject {
    core::RunProject {
        name: native.name,
        root: native.root,
        script: native.script,
        cache: native.cache,
        outputs: native.outputs.unwrap_or_default(),
        dependencies: native
            .dependencies
            .unwrap_or_default()
            .into_iter()
            .map(|dependency| core::ProjectDependency {
                project: dependency.project,
                kind: match dependency.kind.as_str() {
                    "dev" => core::DependencyKind::Dev,
                    "peer" => core::DependencyKind::Peer,
                    _ => core::DependencyKind::Static,
                },
            })
            .collect(),
    }
}

/// Computes the task keys of `run <target>` for a script-only workspace.
/// `depends_on_dependencies` selects `dependsOn: ["^<target>"]`; the default
/// target has no `dependsOn`.
#[napi(catch_unwind)]
pub fn native_run_task_keys(
    workspace_root: String,
    target: String,
    projects: Vec<NativeRunProject>,
    depends_on_dependencies: bool,
) -> NativeRunTaskKeys {
    let projects: Vec<core::RunProject> = projects.into_iter().map(project).collect();
    let depends_on =
        if depends_on_dependencies { core::DependsOn::DependenciesSameTarget } else { core::DependsOn::Nothing };

    match core::compute_task_keys(&workspace_root, &target, &projects, depends_on) {
        Ok(computed) => NativeRunTaskKeys {
            keys: computed
                .keys
                .iter()
                .zip(&computed.graph.tasks)
                .map(|(key, task)| NativeRunTaskKey {
                    id: key.id.clone(),
                    hash: key.hash.clone(),
                    dependencies: task.dependencies.clone(),
                    keyed: key.keyed,
                })
                .collect(),
            roots: computed.graph.roots,
            not_reproducible: None,
        },
        Err(reason) => {
            NativeRunTaskKeys { keys: Vec::new(), roots: Vec::new(), not_reproducible: Some(reason.to_string()) }
        }
    }
}

/// Writes the cache entry of a task without outputs to `cache_dir` as `Cache.put` would, and
/// returns the failure message (`cache write failed: ...`), or `null` once it is written and
/// the entry it replaced is removed.
#[napi(catch_unwind)]
pub fn native_run_write_entry(cache_dir: String, hash: String, code: i64, terminal_output: String) -> Option<String> {
    match core::write_entry(std::path::Path::new(&cache_dir), &hash, code, &terminal_output) {
        Ok(written) => {
            written.wait_for_cleanup();

            None
        }
        Err(error) => Some(error.to_string()),
    }
}

/// What `native_run_write_outputs` stored: the manifest, the paths it archived (`null` when
/// none, and nothing is written), or the failure message.
#[napi(object)]
pub struct NativeRunStoredOutputs {
    pub manifest: Option<Vec<String>>,
    pub error: Option<String>,
}

/// Archives the workspace-relative `paths` of `workspace_root` into `entry_dir` as
/// `outputs.tar.br` and `outputs-manifest.json`, as `Cache.put` does for resolved outputs.
#[napi(catch_unwind)]
pub fn native_run_write_outputs(
    workspace_root: String,
    entry_dir: String,
    paths: Vec<String>,
) -> NativeRunStoredOutputs {
    match core::write_outputs(std::path::Path::new(&workspace_root), std::path::Path::new(&entry_dir), &paths) {
        Ok(manifest) => NativeRunStoredOutputs { manifest, error: None },
        Err(error) => NativeRunStoredOutputs { manifest: None, error: Some(error.to_string()) },
    }
}

/// The workspace-relative paths `resolveOutputs(workspace_root, outputs)` returns, as the native `vis run` resolves a
/// task's outputs after it ran; `null` when one of the outputs is a form it leaves to Node (nothing is read then).
#[napi(catch_unwind)]
pub fn native_run_resolve_outputs(workspace_root: String, outputs: Vec<String>) -> Option<Vec<String>> {
    core::resolve_outputs(std::path::Path::new(&workspace_root), &outputs)
}

/// Whether the native `vis run` resolves `outputs` itself (`true`) or leaves a run that declares them to Node, and
/// whether one of them is a glob, which also needs a Node whose `fs.glob` it follows.
#[napi(object)]
pub struct NativeRunOutputsForm {
    pub supported: bool,
    pub has_glob: bool,
}

#[napi(catch_unwind)]
pub fn native_run_outputs_form(outputs: Vec<String>) -> NativeRunOutputsForm {
    match core::outputs_form(&outputs) {
        Some(form) => NativeRunOutputsForm { supported: true, has_glob: form.has_glob },
        None => NativeRunOutputsForm { supported: false, has_glob: false },
    }
}

/// Whether `version` (`process.version`) is a Node whose `fs.glob` the native glob resolver follows.
#[napi(catch_unwind)]
pub fn native_run_glob_node_proven(version: String) -> bool {
    core::glob_behaviour_proven(&version)
}

/// The answer of `native_run_restore_outputs`: `restored` is what `Cache.restoreOutputs`
/// returns, and `error` says why it is `false`.
#[napi(object)]
pub struct NativeRunRestoredOutputs {
    pub restored: bool,
    pub error: Option<String>,
}

/// Restores the outputs of the entry in `entry_dir` into `workspace_root`, as
/// `Cache.restoreOutputs` does; `preserve_mtime` and `preserve_perms` default to `true`.
#[napi(catch_unwind)]
pub fn native_run_restore_outputs(
    workspace_root: String,
    entry_dir: String,
    preserve_mtime: Option<bool>,
    preserve_perms: Option<bool>,
) -> NativeRunRestoredOutputs {
    let options = core::RestoreOptions {
        preserve_mtime: preserve_mtime.unwrap_or(true),
        preserve_perms: preserve_perms.unwrap_or(true),
    };

    match core::restore_outputs(std::path::Path::new(&workspace_root), std::path::Path::new(&entry_dir), options) {
        Ok(()) => NativeRunRestoredOutputs { restored: true, error: None },
        Err(error) => NativeRunRestoredOutputs { restored: false, error: Some(error.to_string()) },
    }
}

/// The answer of a cache lookup: `status` is `hit`, `miss` or `not-reproducible`.
#[napi(object)]
pub struct NativeRunCacheLookup {
    pub status: String,
    pub code: Option<i64>,
    pub terminal_output: Option<String>,
    pub not_reproducible: Option<String>,
}

/// Looks up the local cache entry of `hash` in `cache_dir`, read-only.
#[napi(catch_unwind)]
pub fn native_run_lookup_entry(cache_dir: String, hash: String) -> NativeRunCacheLookup {
    let none = |status: &str| NativeRunCacheLookup {
        status: status.to_owned(),
        code: None,
        terminal_output: None,
        not_reproducible: None,
    };

    match core::lookup_entry(std::path::Path::new(&cache_dir), &hash) {
        Ok(core::CacheLookup::Hit(entry)) => {
            NativeRunCacheLookup { code: Some(entry.code), terminal_output: Some(entry.terminal_output), ..none("hit") }
        }
        Ok(core::CacheLookup::Miss) => none("miss"),
        Err(reason) => NativeRunCacheLookup { not_reproducible: Some(reason.to_string()), ..none("not-reproducible") },
    }
}
