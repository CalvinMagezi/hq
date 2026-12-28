//! Folder-name checking, shared by the workspace (Unix) and by callers on any platform.

use std::io::{Error, ErrorKind};

const MAX_NAME_CHARS: usize = 100;
const MAX_NAME_BYTES: usize = 200;

fn invalid(message: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidInput, message.into())
}

/// A single folder name: no separators, not `.` or `..`, no control characters.
pub fn check_folder_name(name: &str) -> std::io::Result<&str> {
    let name = name.trim();
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.chars().count() > MAX_NAME_CHARS
        || name.len() > MAX_NAME_BYTES
        || name
            .chars()
            .any(|c| c.is_control() || matches!(c, '/' | '\\' | ':' | '~' | '$' | '`'));
    if bad {
        return Err(invalid(
            "a folder name is 1 to 100 characters with no slashes, colons, '~', '$' or backticks",
        ));
    }
    Ok(name)
}

/// Names of HQ's own terminals (`terminal.rs`). Reserved: an agent cannot be started under one.
pub const TERMINAL_PREFIX: &str = "hqterm-";

/// Names of the terminals an agent opened in the desktop app's own Terminals
/// (`desktop.term_open`). The app's own panes are `t<number>`, so neither can take the other's.
pub const DESK_OPENED_PREFIX: &str = "ag-";

/// Whether a pane of this name is one of HQ's own terminals: the owner's shell, not a helper.
pub fn is_terminal_name(name: &str) -> bool {
    name.starts_with(TERMINAL_PREFIX)
}
