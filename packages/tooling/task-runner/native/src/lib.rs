mod cache;
mod cas;
mod concurrent;
mod file_batch;
mod file_hasher;
mod graph;
mod native_run;
mod native_task_graph;
mod task_graph_resolve;
mod task_hasher;
mod text_scan;
mod worktree;

// Pure-Rust seccomp_unotify implementation works on every Linux
// target (gnu, musl, aarch64, riscv64) — no system libraries.
#[cfg(target_os = "linux")]
mod seccomp;

// macOS file-access tracker — spawns the target with the `fspy_macos`
// DYLD-interpose dylib injected and collects reported accesses. The dylib
// itself is a separate cdylib artifact (native/fspy_macos), not linked here.
#[cfg(target_os = "macos")]
mod macos;

// Windows file-access tracker — spawns the target suspended, injects the
// `fspy_windows` DLL (IAT hooks) via CreateRemoteThread(LoadLibraryW), and
// drains accesses off a named pipe. The DLL is a separate cdylib artifact
// (native/fspy_windows), not linked here.
#[cfg(target_os = "windows")]
mod windows;

pub use cache::*;
pub use cas::*;
pub use concurrent::*;
pub use file_batch::*;
pub use file_hasher::*;
pub use graph::*;
pub use native_run::*;
pub use native_task_graph::*;
pub use task_graph_resolve::*;
pub use task_hasher::*;
pub use text_scan::*;
pub use worktree::*;

#[cfg(target_os = "linux")]
pub use seccomp::*;

#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(target_os = "windows")]
pub use windows::*;
