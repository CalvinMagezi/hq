//! Terminals: the layout of spaces, tabs and split panes, kept on disk, and the live sessions
//! behind them. The terminals live in a host of their own (`own_host`), so they outlive the app
//! window and a restart of it, and HQ's own helper host and its sandbox policy are left alone.

pub mod app;
pub mod batch;
pub mod branches;
pub mod chooser;
pub mod desk;
pub mod draft;
pub mod git;
pub mod handover;
pub mod lanes;
pub mod layout;
pub mod links;
pub mod menu;
pub mod notice_prefs;
pub mod notices;
pub mod opened;
pub mod own_host;
pub mod presence_out;
pub mod procs;
pub mod reveal;
pub mod session;
pub mod store;
pub mod unhooked;
pub mod usage;
pub mod watch;
pub mod wire;
