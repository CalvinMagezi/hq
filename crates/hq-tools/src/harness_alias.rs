//! Alternate names for a coding-agent harness.
//!
//! Re-exported here so the quota gate can map a name to its lane without reaching up into
//! `harness_session`, which re-exports [`canonical_name`] from its spec table.

pub use hq_core::harness_alias::canonical_name;
