//! Task-runner engines in plain Rust (no napi): task-graph algorithms, xxh3 file and
//! task hashing, git-worktree detection and the concurrent process runner. The
//! `task-runner-native` addon (the workspace root) wraps these for Node, and the `vis`
//! CLI can link them directly.

mod affected;
mod cache_entry;
mod cache_store;
mod cache_write;
mod cas;
pub mod concurrent;
mod error;
mod file_batch;
mod file_hasher;
mod graph;
pub mod js;
mod key_parts;
pub mod node_error;
mod output_resolver;
mod outputs;
mod run_graph;
mod run_key;
mod task_config;
mod task_graph_resolve;
mod task_hasher;
mod text_scan;
mod worktree;

pub use affected::{classify_changed_files, expand_affected, Expansion, FileOwner, Scope};
pub use cache_entry::{lookup_entry, lookup_entry_with_outputs, CacheEntry, CacheLookup};
pub use cache_store::{prune_entries, read_entry, read_task_index, write_task_index, StoredEntry, TaskIndexError};
pub use cache_write::{put_entry, write_entry, CacheWriteError, EntryContents, WrittenEntry};
pub use cas::{contains_blob, digest_file, fetch_blob, put_blob, touch, write_atomic, BlobSource, CasError};
pub use concurrent::runner::ConcurrentRunner;
pub use error::Error;
pub use file_batch::{hash_files, list_files, stat_files, FileStat, Listing};
pub use file_hasher::{
    collect_files, hash_bytes, hash_file, hash_files_batch, hash_files_in_directory, hash_string, hash_strings,
    FileHash,
};
pub use graph::{
    find_all_cycles, find_back_edges, find_cycle, get_dependent_tasks, get_transitive_deps, topological_sort,
    CycleResult, TaskGraph,
};
pub use key_parts::{canonical_outputs_json, hash_global_inputs, hash_task_command, GlobalInputs};
pub use output_resolver::{glob_behaviour_proven, is_glob, outputs_form, resolve_outputs, static_prefix, OutputsForm};
pub use outputs::{
    lock_restores, restore_outputs, restore_outputs_locked, restore_refusal, write_outputs, OutputsError, RestoreError,
    RestoreLocks, RestoreOptions, RestoreStage, ARCHIVE_FILE as OUTPUTS_ARCHIVE_FILE,
    MANIFEST_FILE as OUTPUTS_MANIFEST_FILE,
};
pub use run_graph::{
    build_task_graph, run_graph_from_configured, unkeyed_tasks, DependencyKind, DependsOn, NotReproducible,
    ProjectDependency, RunProject, RunTask, RunTaskGraph,
};
pub use run_key::{compute_task_keys, TaskKey, TaskKeyer, TaskKeys};
pub use task_config::{
    build_configured_graph, project_targets, Assumptions, ConfigProject, ConfiguredTask, ConfiguredTaskGraph,
    DependsOnEntry, GraphRefusal, GraphWarning, InferenceState, OutputEntry, Seeds, TargetDefaults, TaskConfig,
};
pub use task_graph_resolve::{
    resolve_task_graph, walk_order, DependsOnKind, DependsOnRule, EdgeKind, Origin, ProjectEdges, ProjectFacts,
    ResolveInput, ResolvedGraph, ResolvedTask, Seed, TargetFacts,
};
pub use task_hasher::{compute_task_hash, hash_command, hash_env_var, TaskHashDetails};
pub use text_scan::{
    extract_specifiers, extract_specifiers_from_files, parse_pnpm_lockfile, parse_yarn_lockfile, ImportSpecifier,
};
pub use worktree::{get_main_worktree_root, is_linked_worktree, reset_worktree_cache};
