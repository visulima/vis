//! The offline OSV advisory database: its schema, the `meta` rows, the read-only status of a file and the ingest of one
//! ecosystem's zip, in one implementation that both the napi addon (`vis advisories sync` and `status` on the Node path)
//! and the native CLI (`vis advisories status` and `sync`, answered by the binary) call, so the two read and write the very same
//! database. Querying (`query`, `range`) stays in the addon: the CLI never matches a version against a range.
//!
//! This is the one SQLite user of the CLI build. It sits behind the `advisories` feature so that every other consumer of
//! `vis-core` links neither SQLite nor the zip reader.

pub mod ingest;
pub mod meta;
pub mod osv;
pub mod schema;
pub mod status;
#[cfg(test)]
mod test_support;

pub use ingest::ingest;
pub use status::{status, status_waiting, DbStatus, EcosystemStatus};
