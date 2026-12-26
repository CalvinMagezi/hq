//! Which files in the owner's folders hold a password or key: one look for the owner's own chat
//! (`lockbox_from_file` with `sweep`) and for a `passwords` watch (`watcher`).
//!
//! The computer goes through the folders itself (`hq_host`'s `credential_intake/sweep.rs`) and answers
//! with paths, lines and counts. Nothing is moved or changed by it.

use anyhow::{Result, anyhow};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Ask, MAX_PATH_CHARS, failed};
use crate::agent_host::{AgentHostError, Host};
use crate::lockbox::request;

const SWEEP: &str = "host.credential_sweep";
/// Files one reply names.
const MAX_SHOWN: usize = 60;

#[derive(Deserialize)]
pub(crate) struct Sweep {
    pub files: Vec<File>,
    #[serde(default)]
    total: usize,
    #[serde(default)]
    read: usize,
    #[serde(default)]
    maybe: usize,
    #[serde(default)]
    unread: usize,
    #[serde(default)]
    too_large: usize,
    #[serde(default)]
    env_files: Vec<String>,
    #[serde(default)]
    env_total: usize,
    /// Whether every folder was gone through in the time there is.
    #[serde(default)]
    pub finished: bool,
    #[serde(default)]
    exposure_checked: bool,
}

#[derive(Deserialize)]
pub(crate) struct File {
    pub path: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    lines: Vec<u64>,
    #[serde(default)]
    exposed: Vec<String>,
    #[serde(default)]
    note: bool,
}

/// Goes through `folders` on one computer. Blocks for up to a minute.
pub(crate) fn on(host: &Host, folders: &[String]) -> Result<Sweep> {
    let ask = |method: &str, params: Value| host.credential(method, &params);
    sweep(host.name(), &ask, folders)
}

pub(super) fn sweep(name: &str, ask: &Ask<'_>, folders: &[String]) -> Result<Sweep> {
    let seen =
        ask(SWEEP, json!({ "folders": folders })).map_err(|e: AgentHostError| failed(name, &e))?;
    serde_json::from_value(seen).map_err(|_| anyhow!("{name} answered in a way HQ cannot read"))
}

/// A path as the chat may read it: whoever made a file chose its name.
fn shown(path: &str) -> String {
    request::plain(path, "a path", MAX_PATH_CHARS)
        .unwrap_or_else(|_| "(a file whose name HQ does not repeat)".into())
}

impl Sweep {
    pub(super) fn reply(&self, computer: &str) -> Value {
        let files: Vec<Value> = self
            .files
            .iter()
            .take(MAX_SHOWN)
            .map(|f| {
                let mut file = json!({ "path": shown(&f.path), "lines": f.lines });
                if !f.exposed.is_empty() {
                    file["change_it"] = json!(f.exposed);
                }
                if !f.note {
                    file["by_hand"] = json!(true);
                }
                file
            })
            .collect();
        let mut notes = vec![
            "`change_it`: others may have a copy already (kept in git, a log, a synced folder, or an agent's transcript that a model's provider saw), so the password itself has to be changed where it is used. `by_hand`: a program may use this file, so HQ moves the value but does not take it out.".to_string(),
        ];
        let mut say = |n: usize, words: &str| {
            if n > 0 {
                notes.push(format!("{n} {words}"));
            }
        };
        say(
            self.maybe,
            "more files only have an ordinary word behind a label such as password. They are probably not logins and are not listed.",
        );
        say(self.too_large, "files are over 1 MB and were not read.");
        say(
            self.unread,
            "files or folders could not be opened (permissions, or a macOS privacy setting for hq).",
        );
        say(
            self.env_total,
            "`.env` files are what programs sign in with. They were not opened.",
        );
        if !self.finished {
            notes.push(
                "Time ran out before every folder was read: ask again for smaller folders.".into(),
            );
        }
        if !self.exposure_checked {
            notes.push("Not every transcript or git folder was checked, so `change_it` may be missing on a file.".into());
        }
        json!({
            "status": "looked",
            "computer": computer,
            "files_with_logins": self.total,
            "files_read": self.read,
            "files": files,
            "env_files": self.env_files.iter().map(|p| shown(p)).collect::<Vec<_>>(),
            "notes": notes,
            "next": "Nothing was moved. Tell the owner what was found, by file. For each one they want moved: look, take, then clean. To hear about new ones, `watcher` with kind passwords.",
        })
    }
}
