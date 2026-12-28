//! Files a turn nobody watched made, sent on to the chat the turn belongs to.
//!
//! A watch firing or a long turn that detached can finish an export while the owner is away. The
//! file lands in `Exports/` and the reply says so, but the chat never gets the file itself. With
//! `relay.deliver_files` on, the finished turn's files go to the same chat as its reply.
//!
//! Sending a file hands it to a chat service, so the rules are narrow and every one is a test:
//!
//! - Only files a trusted export tool just returned for this turn qualify
//!   (`hq_tools::deliver::files_from_tool_result`), never a path the model or any text names.
//! - The file sits under `Exports/` and was written after the turn began.
//! - A turn that read outside text at any point sends nothing: an injected instruction must not be
//!   able to move a vault file out through the chat. The files stay in `Exports/`, and the reply
//!   says they were held.
//! - The note an export was made from must be known and must not be private (named people, a
//!   `Notebooks/People` folder, or `visibility: private`). A file with no known source note is held.
//! - Only the owner's own chat qualifies, and the files go to the chat that sent the reply.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use hq_agent::governance::TaintSink;
use hq_core::privacy::Label;
use hq_core::types::SessionEvent;
use serde_json::Value;

use crate::relay_common::ChatSender;

/// Most files one turn sends. More are held, so one runaway turn cannot flood a chat.
pub(crate) const MAX_FILES_PER_TURN: usize = 5;
/// Slack on the file's write time against the turn's start, for coarse file clocks.
const CLOCK_SLACK: Duration = Duration::from_secs(2);
/// Tools whose own result names a source note or takes one as `path`. The other tools in
/// `hq_tools::deliver::FILE_TOOLS` (`file_deliver`, `convert_from_markdown`) name no source, so
/// nothing can say their file is free of private words.
const SOURCED_TOOLS: &[&str] = &[
    "office_export",
    "canvas",
    "vault_export",
    "vault_export_pdf",
];

/// One file ready to send: where it is, and the name the chat shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OutFile {
    pub path: PathBuf,
    pub name: String,
    /// Vault-relative, for the notice when a send fails.
    pub rel: String,
}

/// Sends files to the one chat a reply goes to, after its text.
pub(crate) type FileSender = Arc<dyn Fn(Vec<OutFile>) + Send + Sync>;

/// Why a file was made but not sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Held {
    /// The turn read outside text.
    Tainted,
    /// The source note is private.
    PrivateSource,
    /// No source note could be found to check.
    UnknownSource,
    /// Not under `Exports/`, or not written during the turn.
    NotFresh,
    /// Over the platform's size limit.
    TooLarge,
    /// More than `MAX_FILES_PER_TURN`.
    TooMany,
}

impl Held {
    fn words(&self) -> &'static str {
        match self {
            Held::Tainted => "this turn read outside text",
            Held::PrivateSource => "it comes from a private note",
            Held::UnknownSource => "its source note is unknown",
            Held::NotFresh => "it was not made during this turn",
            Held::TooLarge => "it is too large for this chat",
            Held::TooMany => "too many files in one turn",
        }
    }
}

/// What to do with a finished turn's files.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Settled {
    pub send: Vec<OutFile>,
    pub held: Vec<(String, Held)>,
}

#[derive(Debug, Clone)]
struct Candidate {
    entry: Value,
    tool: String,
    args: Value,
}

#[derive(Default)]
struct State {
    /// Calls still running: id to tool and arguments.
    open: HashMap<String, (String, Value)>,
    found: Vec<Candidate>,
    tainted: bool,
}

/// What one turn made, watched through its session events.
#[derive(Clone)]
pub(crate) struct TurnFiles {
    vault: PathBuf,
    started: SystemTime,
    state: Arc<Mutex<State>>,
}

impl TurnFiles {
    /// Start watching a turn that begins now.
    pub(crate) fn start(vault: &Path) -> Self {
        Self {
            vault: vault.to_path_buf(),
            started: SystemTime::now(),
            state: Arc::default(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub(crate) fn observe(&self, event: &SessionEvent) {
        match event {
            SessionEvent::ToolStart {
                tool_name,
                tool_call_id,
                arguments,
            } if hq_tools::deliver::FILE_TOOLS.contains(&tool_name.as_str()) => {
                self.lock()
                    .open
                    .insert(tool_call_id.clone(), (tool_name.clone(), arguments.clone()));
            }
            SessionEvent::ToolEnd {
                tool_name,
                tool_call_id,
                result,
            } => {
                let args = self
                    .lock()
                    .open
                    .remove(tool_call_id)
                    .map(|(_, a)| a)
                    .unwrap_or(Value::Null);
                let entries =
                    hq_tools::deliver::files_from_tool_result(&self.vault, tool_name, result);
                let mut state = self.lock();
                for entry in entries {
                    state
                        .found
                        .retain(|c| !hq_tools::deliver::replaces(&entry, &c.entry));
                    state.found.push(Candidate {
                        entry,
                        tool: tool_name.clone(),
                        args: args.clone(),
                    });
                }
            }
            _ => {}
        }
    }

    /// The session's event hook, passing every event on to `next` too.
    pub(crate) fn event_hook(
        &self,
        next: Option<Box<dyn Fn(SessionEvent) + Send + Sync + 'static>>,
    ) -> Box<dyn Fn(SessionEvent) + Send + Sync + 'static> {
        let me = self.clone();
        Box::new(move |event| {
            me.observe(&event);
            if let Some(next) = &next {
                next(event);
            }
        })
    }

    /// The session's taint hook, passing the source on to `next` too. A turn that starts tainted
    /// (outside text in its prompt or in the reply it builds on) reports through it as well.
    pub(crate) fn taint_hook(&self, next: Option<TaintSink>) -> TaintSink {
        let me = self.clone();
        Arc::new(move |source: &str| {
            me.lock().tainted = true;
            if let Some(next) = &next {
                next(source);
            }
        })
    }

    /// Decide what happens to each file the turn made. `max_bytes` is the chat service's limit.
    pub(crate) fn settle(&self, max_bytes: u64) -> Settled {
        let (found, tainted) = {
            let state = self.lock();
            (state.found.clone(), state.tainted)
        };
        let mut out = Settled::default();
        let mut seen = std::collections::HashSet::new();
        for c in found {
            let Some(rel) = c.entry.get("path").and_then(Value::as_str) else {
                continue;
            };
            if !seen.insert(rel.to_string()) {
                continue;
            }
            let rel = rel.to_string();
            let verdict = if tainted {
                Err(Held::Tainted)
            } else if !self.is_fresh_export(&rel) {
                Err(Held::NotFresh)
            } else if !SOURCED_TOOLS.contains(&c.tool.as_str()) {
                Err(Held::UnknownSource)
            } else {
                match self.source_is_private(&c) {
                    None => Err(Held::UnknownSource),
                    Some(true) => Err(Held::PrivateSource),
                    Some(false) => Ok(()),
                }
            };
            let verdict = verdict.and_then(|()| {
                let size = c.entry.get("size").and_then(Value::as_u64).unwrap_or(0);
                if size > max_bytes {
                    Err(Held::TooLarge)
                } else if out.send.len() >= MAX_FILES_PER_TURN {
                    Err(Held::TooMany)
                } else {
                    Ok(())
                }
            });
            match verdict {
                Ok(()) => out.send.push(OutFile {
                    path: self.vault.join(&rel),
                    name: c
                        .entry
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("file")
                        .to_string(),
                    rel,
                }),
                Err(why) => out.held.push((rel, why)),
            }
        }
        out
    }

    fn is_fresh_export(&self, rel: &str) -> bool {
        if !Path::new(rel).starts_with(hq_tools::deliver::EXPORTS_DIR) {
            return false;
        }
        std::fs::metadata(self.vault.join(rel))
            .and_then(|m| m.modified())
            .is_ok_and(|t| t + CLOCK_SLACK >= self.started)
    }

    /// Whether the note this export was made from is private. `None` when no source can be named
    /// or read: the caller holds the file, since nothing says it is free of private words.
    fn source_is_private(&self, c: &Candidate) -> Option<bool> {
        let named = c
            .entry
            .get("note")
            .and_then(Value::as_str)
            .or_else(|| c.args.get("path").and_then(Value::as_str))?;
        let rel = self.resolve_note(named)?;
        let note = hq_vault::VaultClient::new(self.vault.clone())
            .ok()?
            .read_note(&rel)
            .ok()?;
        let visibility = note.frontmatter.get("visibility").and_then(|v| v.as_str());
        if visibility.is_some_and(|v| v.trim().eq_ignore_ascii_case("private")) {
            return Some(true);
        }
        let people: Vec<String> = match note.frontmatter.get("people") {
            Some(serde_yaml::Value::Sequence(items)) => items
                .iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
            Some(serde_yaml::Value::String(one)) => vec![one.clone()],
            _ => Vec::new(),
        };
        Some(matches!(
            Label::classify(&note.path, visibility, &people),
            Label::Private(_)
        ))
    }

    /// A vault-relative note path from what the tool was given: the path as is, or with `.md`.
    /// Anything that is not a plain path to a note that exists is unknown.
    fn resolve_note(&self, named: &str) -> Option<String> {
        let plain = |p: &str| {
            !p.is_empty()
                && Path::new(p)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
        };
        [named.to_string(), format!("{named}.md")]
            .into_iter()
            .find(|p| plain(p) && self.vault.join(p).is_file())
    }
}

/// Where one chat's files go, and the service's size limit for one file.
#[derive(Clone)]
pub(crate) struct FileTarget {
    pub send: FileSender,
    pub max_bytes: u64,
}

/// A turn's files and where to send them: what a finished turn needs to deliver them.
#[derive(Clone)]
pub(crate) struct FileDelivery {
    pub turn: TurnFiles,
    pub send: FileSender,
    pub max_bytes: u64,
}

impl FileDelivery {
    /// The delivery for a turn that begins now: `None` unless `relay.deliver_files` is on and the
    /// surface can send files to this chat.
    pub(crate) fn for_turn(
        config: &hq_core::config::HqConfig,
        target: Option<FileTarget>,
    ) -> Option<Self> {
        let target = target.filter(|_| config.relay.deliver_files)?;
        Some(Self {
            turn: TurnFiles::start(&config.vault_path),
            send: target.send,
            max_bytes: target.max_bytes,
        })
    }

    /// After the reply's text has gone out: send what qualifies, and say in the chat what was
    /// made but held back, so the owner knows to look in `Exports/`.
    pub(crate) fn deliver(&self, text: &ChatSender) {
        let settled = self.turn.settle(self.max_bytes);
        if !settled.send.is_empty() {
            (self.send)(settled.send);
        }
        if let Some(notice) = held_notice(&settled.held) {
            text(notice);
        }
    }
}

/// One line per file made but not sent. Only the vault path and the reason: nothing from inside
/// the file.
fn held_notice(held: &[(String, Held)]) -> Option<String> {
    if held.is_empty() {
        return None;
    }
    let lines: Vec<String> = held
        .iter()
        .map(|(rel, why)| format!("- `{rel}`: {}", why.words()))
        .collect();
    Some(format!(
        "Made but not sent to this chat (open it from the vault):\n{}",
        lines.join("\n")
    ))
}

#[cfg(test)]
mod tests;
