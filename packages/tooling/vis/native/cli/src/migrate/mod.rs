//! The `vis migrate` flows the native binary answers: `verify`, which reads files and writes none, and the tool flows
//! of [`tool`] (`gitleaks`), which read and rewrite `package.json`, the hooks and the tool's own files.

pub(crate) mod gitleaks;
mod tool;
pub(crate) mod verify;
