//! Several agents working through one connected tool: a vault file on its way out (`files`),
//! what comes back (`returned`), and what was already done (`sent`).
//!
//! Every connected `<server>_call` goes through [`Around`], whoever makes it. Nothing here widens
//! who is asked: the owner's card is raised as before, and [`card_facts`] adds to it what the
//! arguments alone do not show.

pub mod files;
mod listed;
pub mod returned;
pub mod sent;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, RwLock};

use anyhow::Result;
use hq_db::Database;
use hq_db::connected_sends::{self as store, SentFile, Upload};
use hq_tool_api::connected::{self, Reach};
use serde_json::{Value, json};

use listed::Listed;

/// The vault each server's files are read from, told when its tools are built.
static VAULTS: LazyLock<RwLock<HashMap<String, PathBuf>>> = LazyLock::new(Default::default);

pub fn set_vault(server: &str, vault: &Path) {
    if let Ok(mut all) = VAULTS.write() {
        all.insert(server.to_string(), vault.to_path_buf());
    }
}

fn vault_of(server: &str) -> Option<PathBuf> {
    VAULTS.read().ok()?.get(server).cloned()
}

/// What one call gave the outside, kept from before it ran to after.
pub struct Outgoing {
    /// The call's arguments with each named file in its place.
    pub args: Value,
    listed: Vec<Listed>,
}

/// One connected `<server>_call` and what it needs.
pub struct Around {
    pub vault: PathBuf,
    pub db: Option<Arc<Database>>,
}

fn inner(args: &Value) -> &Value {
    args.get("args").unwrap_or(&Value::Null)
}

fn actor(args: &Value) -> Option<&str> {
    args.get(hq_db::actors::ACTOR_ARG).and_then(Value::as_str)
}

fn uploads(db: Option<&Database>, server: &str) -> Vec<Upload> {
    db.and_then(|db| {
        db.with_conn(|c| store::uploads(c, server))
            .map_err(|e| tracing::warn!(error = %e, "connected: uploads could not be read"))
            .ok()
    })
    .unwrap_or_default()
}

impl Around {
    /// Why a file the call names cannot be sent. Asked before the owner is.
    pub fn check(&self, args: &Value) -> Result<(), String> {
        let check = || -> Result<()> {
            for file in files::refs(inner(args))? {
                files::open(&self.vault, &file.path)?;
            }
            Ok(())
        };
        check().map_err(|e| format!("{e:#}."))
    }

    /// The arguments as the server is to get them. `tool` is the `<server>_call` name.
    pub fn outgoing(&self, tool: &str, args: &Value) -> Result<Outgoing> {
        let server = connected::server_of(tool).unwrap_or_default();
        let known = uploads(self.db.as_deref(), server);
        let listed = listed::of(Some(&self.vault), &known, inner(args));
        let (filled, _) = files::fill_in(&self.vault, inner(args))?;
        Ok(Outgoing {
            args: filled,
            listed,
        })
    }

    /// The answer as the agent is to see it, with what happened written down.
    pub fn after(
        &self,
        tool: &str,
        item: Option<String>,
        args: &Value,
        sent: Outgoing,
        result: Result<Value>,
    ) -> Result<Value> {
        let server = connected::server_of(tool).unwrap_or_default().to_string();
        let who = sent::caller(self.db.as_deref(), actor(args));
        if let (Some(db), Ok(answer)) = (&self.db, &result) {
            remember_uploads(db, &server, &who, &sent.listed, answer);
        }
        if let Some(db) = &self.db
            && connected::reach(tool, args) == Reach::Acts
        {
            let files = sent.listed.iter().map(Listed::as_sent).collect::<Vec<_>>();
            let by = sent::By {
                who,
                actor: actor(args).map(str::to_string),
                item,
            };
            sent::record(db, tool, args, by, files, result.as_ref().err());
        }
        let mut answer = result?;
        let pictures = returned::take(&mut answer, &self.vault, self.db.as_ref());
        if !pictures.is_empty()
            && let Some(obj) = answer.as_object_mut()
        {
            let files: Vec<Value> = pictures
                .iter()
                .map(|p| json!(p.to_string_lossy()))
                .collect();
            obj.insert(hq_tool_api::pictures::KEY.into(), Value::Array(files));
        }
        Ok(answer)
    }
}

/// Which file each handle in an upload's answer stands for, so a later send can name it.
fn remember_uploads(db: &Database, server: &str, who: &str, listed: &[Listed], answer: &Value) {
    let carried: Vec<&Listed> = listed.iter().filter(|l| l.sha256.is_some()).collect();
    if carried.is_empty() {
        return;
    }
    let handles = listed::handles(answer);
    let at = store::stamp(chrono::Utc::now());
    for file in &carried {
        let by_name = handles
            .iter()
            .find(|h| h.name.as_deref() == Some(file.name.as_str()));
        let only = (carried.len() == 1 && handles.len() == 1).then(|| &handles[0]);
        let Some(handle) = by_name.or(only) else {
            continue;
        };
        let upload = Upload {
            at: at.clone(),
            server: server.to_string(),
            who: who.to_string(),
            name: file.name.clone(),
            path: file.path.clone(),
            bytes: file.bytes.unwrap_or_default(),
            sha256: file.sha256.clone().unwrap_or_default(),
            handle: handle.fields.clone(),
        };
        if let Err(e) = db.with_conn(|c| store::record_upload(c, &upload)) {
            tracing::warn!(error = %e, "connected: an upload was not written down");
        }
    }
}

/// What the owner's card for this call says beyond its arguments: the files that go with it, and
/// whether it was done before. `None` when there is neither. An approval is bound to this text, so
/// a file that changes, or the same send made meanwhile, asks again.
pub fn card_facts(db: &Database, tool: &str, args: &Value) -> Result<Option<String>> {
    let Some(server) = connected::server_of(tool) else {
        return Ok(None);
    };
    let known = uploads(Some(db), server);
    let vault = vault_of(server);
    let mut lines = Vec::new();
    for file in listed::of(vault.as_deref(), &known, inner(args)) {
        lines.push(file.line());
        if let (Some(asked), Some(sha)) = (&file.asked, &file.sha256) {
            lines.push(format!("{FINGERPRINT}{asked} | {sha}"));
        }
    }
    lines.extend(sent::already(db, tool, args)?);
    Ok((!lines.is_empty()).then(|| lines.join("\n")))
}

const FINGERPRINT: &str = "Fingerprint: ";

/// `args` (the gateway tool's, `tool` and `args`) held to the files the owner's card named:
/// `approved` is the [`card_facts`] text they said yes to.
pub fn pinned(args: &Value, approved: &str) -> Value {
    let hashes: HashMap<String, String> = approved
        .lines()
        .filter_map(|l| l.strip_prefix(FINGERPRINT)?.rsplit_once(" | "))
        .map(|(path, sha)| (path.to_string(), sha.to_string()))
        .collect();
    if hashes.is_empty() {
        args.clone()
    } else {
        files::pin(args, &hashes)
    }
}

/// Whether the call carries files, so a short summary of its arguments is not the whole decision.
pub fn has_files(args: &Value) -> bool {
    !listed::of(None, &[], inner(args)).is_empty()
}

impl Listed {
    fn as_sent(&self) -> SentFile {
        SentFile {
            name: self.name.clone(),
            path: self.path.clone(),
            bytes: self.bytes,
        }
    }
}

#[cfg(test)]
mod tests;
