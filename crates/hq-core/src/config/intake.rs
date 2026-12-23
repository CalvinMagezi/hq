//! `intake`: the Google accounts HQ reads meetings and calendars from.
//!
//! Off until an account is listed. Each entry is `label`, `label@computer` or
//! `label@computer:folder`:
//!
//! - `label` names the account in HQ (`work`, `personal`).
//! - `computer` is a connected computer whose `gws` is signed in to it. Without one, `gws` runs on
//!   this machine.
//! - `folder` is that account's `gws` config directory on that machine
//!   (`GOOGLE_WORKSPACE_CLI_CONFIG_DIR`). Without one, `gws` uses its default.
//!
//! Naming a computer here is the owner's consent for HQ to run fixed, read-only `gws` calls on it
//! with no further card.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::company::expand_home;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct IntakeConfig {
    /// The names meeting notes call the owner by.
    pub owner_names: Vec<String>,
    /// `label[@computer[:folder]]`, one per account.
    pub accounts: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IntakeAccount {
    pub label: String,
    pub host: Option<String>,
    /// As written: `~/` is the home folder of the machine `gws` runs on.
    pub config_dir: Option<String>,
}

impl IntakeAccount {
    /// The config folder on this machine, for an account `gws` reads here.
    pub fn local_dir(&self) -> Option<PathBuf> {
        match self.host {
            Some(_) => None,
            None => self.config_dir.as_deref().map(expand_home),
        }
    }
}

const LABEL_MAX: usize = 32;
const HOST_MAX: usize = 64;

/// One entry of `intake.accounts`.
pub fn parse_account(entry: &str) -> Result<IntakeAccount, &'static str> {
    let (label, rest) = match entry.split_once('@') {
        Some((label, rest)) => (label, Some(rest)),
        None => (entry, None),
    };
    let word = |s: &str, max: usize, extra: &str| {
        !s.is_empty()
            && s.len() <= max
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
    };
    if !word(label, LABEL_MAX, "-_") {
        return Err("needs a short name of letters, digits, `-` or `_` before any `@`");
    }
    let (host, config_dir) = match rest {
        None => (None, None),
        Some(rest) => {
            let (host, dir) = match rest.split_once(':') {
                Some((host, dir)) => (host, Some(dir)),
                None => (rest, None),
            };
            // `label@:folder` is a folder on this machine.
            let host = if host.is_empty() && dir.is_some() {
                None
            } else if word(host, HOST_MAX, "-_.") {
                Some(host.to_string())
            } else {
                return Err("has a computer name that is not a connected computer's name");
            };
            if let Some(d) = dir
                && (!(d.starts_with('/') || d.starts_with("~/")) || d.chars().any(char::is_control))
            {
                return Err("has a folder that is not an absolute path or one under ~/");
            }
            (host, dir.map(str::to_string))
        }
    };
    Ok(IntakeAccount {
        label: label.to_string(),
        host,
        config_dir,
    })
}

impl IntakeConfig {
    /// The listed accounts that parse, first entry per label. A bad entry is left out, not
    /// guessed at.
    pub fn parsed(&self) -> Vec<IntakeAccount> {
        let mut out: Vec<IntakeAccount> = Vec::new();
        for entry in &self.accounts {
            match parse_account(entry.trim()) {
                Ok(a) if !out.iter().any(|o| o.label == a.label) => out.push(a),
                Ok(_) => {}
                Err(why) => tracing::warn!("intake.accounts: `{entry}` {why}"),
            }
        }
        out
    }

    pub fn enabled(&self) -> bool {
        !self.accounts.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_account_entry_names_a_label_a_computer_and_a_folder() {
        let a = parse_account("work@laptop:~/.config/gws-work").unwrap();
        assert_eq!(
            (a.label.as_str(), a.host.as_deref(), a.config_dir.as_deref()),
            ("work", Some("laptop"), Some("~/.config/gws-work"))
        );
        assert!(a.local_dir().is_none(), "the folder is on the laptop");
        let here = parse_account("personal").unwrap();
        assert_eq!((here.host, here.config_dir), (None, None));
        let dir = parse_account("work@:/srv/gws").unwrap();
        assert_eq!(dir.local_dir(), Some(PathBuf::from("/srv/gws")));
    }

    #[test]
    fn a_bad_entry_is_refused_and_left_out() {
        for bad in [
            "",
            "two words",
            "work@",
            "work@a host",
            "work@laptop:relative/dir",
            "work@laptop:",
            "a;rm@laptop",
        ] {
            assert!(parse_account(bad).is_err(), "{bad}");
        }
        let config = IntakeConfig {
            owner_names: Vec::new(),
            accounts: vec!["work".into(), "work@laptop".into(), "no good".into()],
        };
        assert_eq!(config.parsed().len(), 1);
    }
}
