//! The `vis migrate` flows the native binary answers: `verify`, which reads files and writes none, and the tool flows
//! of [`tool`] (`gitleaks`, `secretlint`, `sherif`, `kingfisher`), which read and rewrite `package.json`, the hooks and the tool's own files.

pub(crate) mod gitleaks;
pub(crate) mod kingfisher;
pub(crate) mod secretlint;
pub(crate) mod sherif;
mod tool;
pub(crate) mod verify;
