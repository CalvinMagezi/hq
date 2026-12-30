//! The logic behind the desktop app, with no GUI dependency: the local host's lifecycle, device
//! pairing on top of `hq-bridge`, and the loopback proxy. The Tauri
//! shell in `apps/desktop` only turns its calls into window commands.
//!
//! No listener starts on its own. Each one (the proxy, the long-term pairing endpoint, one
//! throwaway endpoint per QR code) exists only after a caller asks for it; see
//! `docs/security/DESKTOP.md`. The one thing on from the start is the hold on sleep
//! (`reachable`), which opens nothing.

pub mod agents;
pub mod approval_notices;
pub mod awareness;
pub mod bridge_holder;
pub mod chooser;
pub mod claude;
pub mod deskbar;
pub mod desktop;
pub mod downloads;
pub mod gone_page;
pub mod helpers;
pub mod host;
pub mod hub_read;
pub mod hub_session;
mod links_gen;
pub mod logfile;
pub mod menu;
pub mod mods;
pub mod outside_links;
pub mod pairing;
pub mod plain;
pub mod port_holder;
pub mod program;
pub mod proxy;
pub mod qr;
pub mod reachable;
pub mod rename;
pub mod settings;
pub mod share;
pub mod talk;
pub mod terminals;
#[cfg(unix)]
pub mod update;
pub mod view_menu;
pub mod waiting;
pub mod window;
pub mod window_place;
pub mod words;
pub mod workspace;

pub use desktop::{Desktop, DesktopInit, Revoked};
