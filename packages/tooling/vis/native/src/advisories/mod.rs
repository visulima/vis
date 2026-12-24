//! Offline OSV advisory database.
//!
//! The schema, the ingest and the status of the single `<cache>/vis/advisories/db.sqlite` live in `vis-core`
//! (`vis_core::advisories`), shared with the native CLI. This module re-exports them and adds the part only the addon
//! needs: querying an ecosystem's rows and per-ecosystem range matching.

pub mod query;
pub mod range;

pub use query::{query, AdvisoryHit, QueryInput};
#[cfg(test)]
pub use vis_core::advisories::osv;
pub use vis_core::advisories::{ingest, schema, status};
pub use vis_core::advisories::{DbStatus, EcosystemStatus};
