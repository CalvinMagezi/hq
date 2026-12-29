//! The Lockbox: one place on this machine for API keys, tool sign-ins and website logins.
//!
//! What it promises, and where each promise is kept:
//!
//! - **A value is sealed on disk** (`seal`). Each item has a key of its own, wrapped by the
//!   machine's key, which lives somewhere else (the macOS Keychain, the Android Keystore, an
//!   owner-only file on Linux: [`KeySource`]). The item's name, its sites and how it is sent are
//!   readable but bound to the seal, so editing them breaks the item instead of redirecting it.
//! - **A value is used, not handed out.** [`Lockbox::open`] is the one way to a value. It checks
//!   the freeze, the owner's switch for that item and the caller's permission, and writes one line
//!   of record before it returns. Callers are HQ's own code that puts the value on a request; none
//!   returns it to a model, and [`Secret::scrub`] takes it out of whatever came back.
//! - **An item goes only where the owner said.** [`Meta::allows`] compares the whole origin.
//! - **It can be shut at once** ([`Lockbox::freeze`]), without the machine's key.
//!
//!
//! Text the owner is meant to copy on another device is a different thing and is kept apart (`sent`).
//!
//! The crate opens no network connection and knows nothing about HQ.

mod error;
mod grants;
mod import;
mod item;
mod keys;
pub mod oauth;
mod origin;
mod record;
mod seal;
mod sent;
mod store;

pub use error::{LockboxError, Result};
pub use grants::{Access, Grant, Who, standing};
pub use import::{Export, Found, LeftOut, read_export};
pub use item::{Kind, Meta, NewItem, Secret, SendAs, check_name, field};
pub use keys::{FileKey, KeySource, MasterKey, NoKey, OnceKey};
pub use origin::parse_origin;
pub use record::{Use, folded};
pub use sent::{SENT_MAX_BYTES, SENT_PER_SENDER, SENT_SECRET_SECS, SENT_SECS, Sent};
pub use store::{FAILED, Imported, Lockbox, Opened, install, installed};
