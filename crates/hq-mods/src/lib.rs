//! Desktop mods: the format, the checker and the plain-words summary.
//!
//! A desktop mod is one small JSON file that changes HQ's desktop window: its colors and font size,
//! buttons and keys that type a command into one of the owner's own terminals, and panels whose
//! content HQ fills in. A mod is data only. It holds no script, markup, style sheet or address, so
//! everything it can do is listed by [`summary`], and that list is what the owner says yes to.
//!
//! A mod is untrusted input: HQ may have written it from a chat, or any process on the computer may
//! have dropped it in the folder. Every function here returns problems instead of panicking,
//! whatever bytes it is given. [`folder`] keeps the mods folder and the owner's answers; see
//! `docs/DESKTOP_MODS.md`.

mod check;
pub mod folder;
mod key;
mod looks;
mod model;
mod summary;

pub use check::{Problem, check, parse};
pub use key::{Key, RESERVED};
pub use model::{Action, Mod, Panel, PanelPlace, Theme, Where};
pub use summary::{needs_new_consent, summary};

/// The one schema this build reads.
pub const SCHEMA: u32 = 1;
/// The largest mod file accepted, in bytes.
pub const MAX_BYTES: usize = 32 * 1024;
/// File name extension of a mod in the mods folder.
pub const EXTENSION: &str = "json";

/// Hex SHA-256 of a mod file's bytes. An approval names the digest it was given for, so a file that
/// changes afterwards is a different mod.
pub fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(bytes))
}
