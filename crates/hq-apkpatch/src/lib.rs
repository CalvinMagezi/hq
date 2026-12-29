//! Phone updates that send only what changed.
//!
//! An APK is a zip, and most of ours is one deflated program that differs a little in every release. Deflated bytes
//! cannot be compared, so a patch compares what is inside them: the phone inflates the entry from the APK it already
//! has, applies a binary diff, and deflates the result again. That only gives the signed bytes back when both sides
//! compress the same way, so the release build first recompresses those entries here ([`repack`]) before signing.
//!
//! A patch is never trusted: the rebuilt file is kept only when its size and SHA-256 match the signed update
//! manifest, and anything else falls back to the full download. No I/O beyond the files it is handed, no network.

mod deflate;
mod patch;
mod zip;

pub use patch::{apply, make};
pub use zip::repack;

/// Entries under this size travel as they are: patching them would save next to nothing.
pub const PATCH_MIN_BYTES: u64 = 1 << 20;

/// The largest entry or APK a patch may describe, so a wrong or hostile patch cannot fill the phone.
pub const MAX_BYTES: u64 = 512 << 20;
