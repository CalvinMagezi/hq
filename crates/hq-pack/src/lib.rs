//! Deployment pack manifest types and validator.
//!
//! A pack is a directory holding one file, `pack.yaml`, and nothing else. It is untrusted input:
//! every function here returns problems instead of panicking, whatever bytes it is given. This
//! crate only reads and checks; nothing in HQ loads a pack yet (see `docs/PACKS.md`).

mod catalogue;
mod contrast;
mod dir;
mod manifest;
mod policy;
mod text;
mod validate;
mod yamlscan;

pub use catalogue::{BaseEntry, catalogue, placeholders};
pub use contrast::{ResolvedTokens, contrast, parse_hex, stock};
pub use manifest::{
    Brand, FirstRunStep, Manifest, Mode, SkillSelection, StringOverride, TOKEN_NAMES, Tokens,
    ToolSelection,
};
pub use policy::{
    DEFAULT_KEYS, DENIED_FRAGMENTS, DENIED_ROOT_PREFIXES, DENIED_ROOTS, is_denied_default,
};
pub use text::is_hidden;
pub use validate::{
    Pack, PackView, Problem, ViewString, ViewText, load_dir, validate_bytes, validate_text,
};

/// The one file a pack directory may hold.
pub const MANIFEST: &str = "pack.yaml";
/// Largest manifest read, in bytes. Checked before any parsing.
pub const MAX_MANIFEST_BYTES: u64 = 256 * 1024;
/// The manifest schema this build understands.
pub const SCHEMA: u32 = 1;
