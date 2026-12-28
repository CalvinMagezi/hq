//! Vault filesystem operations — read/write markdown notes with frontmatter.

pub mod check;
pub mod client;
pub mod filing;
pub mod fixes;
pub mod frontmatter;
pub mod health;
pub mod known;
pub mod links;
pub mod note_lock;
pub mod notes;
pub mod rel_path;
pub mod relink;
pub mod remediation;
pub mod reorg;
pub mod repair;
pub mod sections;
pub mod system;
pub mod walk;

pub use client::VaultClient;
pub use sections::{NoteHeading, NoteSection};
