//! The `vis migrate` flows the native binary answers: `verify`, which reads files and writes none, and the tool flows
//! of [`tool`] (`gitleaks`, `secretlint`, `sherif`, `kingfisher`, and `lint-staged` and `nano-staged` through [`staged`]), which read and
//! rewrite `package.json`, the hooks and the tool's own files.

pub(crate) mod gitleaks;
pub(crate) mod kingfisher;
pub(crate) mod lint_staged;
pub(crate) mod nano_staged;
pub(crate) mod secretlint;
pub(crate) mod sherif;
mod staged;
mod tool;
pub(crate) mod verify;
