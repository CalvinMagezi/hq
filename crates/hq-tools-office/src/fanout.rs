//! `office_part`: several writers, one document, no collisions.
//!
//! HQ opens a note for fan-out with `plan` (a short style brief and nothing else), then helpers
//! `claim` one part each, `read` it, `write` it and call `done`. A helper's whole authority is the
//! lease HQ's plan makes possible: it reads and writes only the part it holds, in a note HQ opened,
//! and sees the style brief and that part, never the rest of the note. That keeps its prompt small
//! (token cost is the part plus about a hundred words) and the rest of the vault shut.
//!
//! Collisions are handled in two places. Different parts never collide, because a part is found by
//! its name (`hq-suite-adapter::parts`). The same part is refused twice over: a second helper cannot
//! claim a leased part, and a write quotes the part's hash, so if HQ edited the part meanwhile the
//! helper's write is refused with what to do. HQ's own `office_edit` is not blocked by a lease: HQ
//! is the merge point, and nothing is overwritten silently (the replaced text is kept for Undo).
//!
//! A lease lasts 30 minutes and every read or write renews it, so a helper that died frees its part
//! by itself. State is one small JSON file per note under `_data/office-parts/`, which no agent file
//! tool can write.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::{fanout_canvas, text};
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use hq_suite_adapter::edit::{self, Gate};
use hq_tool_api::office_qa::content_hash;
use hq_tool_api::registry::HqTool;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Where the plan files live, relative to the vault.
pub const DIR: &str = "_data/office-parts";
/// How long a lease lasts without a read or write.
pub const LEASE_MINUTES: i64 = 30;
/// Longest style brief, in characters.
pub const MAX_STYLE_CHARS: usize = 800;

/// The argument the session gateway sets, after proving who is calling, on a helper's call.
const CALLER_SESSION_ARG: &str = "_hq_caller_session";

/// A read-modify-write of a plan file takes this lock, so two helpers claiming at once cannot both
/// get the same part. HQ runs one process per vault.
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Lease {
    pub session: String,
    /// RFC 3339.
    pub expires: String,
    /// The hash the helper's next write must quote: what the part was when it was read, or what
    /// the helper's own last write left.
    pub base_hash: String,
    /// `leased` or `done`.
    pub state: String,
}

impl Lease {
    fn live(&self, now: DateTime<Utc>) -> bool {
        self.state == "done"
            || DateTime::parse_from_rfc3339(&self.expires)
                .map(|t| t.with_timezone(&Utc) > now)
                .unwrap_or(false)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Plan {
    pub note: String,
    pub style: String,
    pub opened_at: String,
    pub leases: BTreeMap<String, Lease>,
}

fn file_for(vault: &Path, note: &str) -> PathBuf {
    vault
        .join(DIR)
        .join(format!("{}.json", content_hash(&note.to_lowercase())))
}

fn load(vault: &Path, note: &str) -> Option<Plan> {
    let bytes = std::fs::read(file_for(vault, note)).ok()?;
    let p: Plan = serde_json::from_slice(&bytes).ok()?;
    p.note.eq_ignore_ascii_case(note).then_some(p)
}

fn save(vault: &Path, plan: &Plan) -> Result<()> {
    let file = file_for(vault, &plan.note);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    hq_core::fs_atomic::write_atomic(&file, &serde_json::to_vec(plan)?)?;
    Ok(())
}

fn expires(now: DateTime<Utc>) -> String {
    (now + Duration::minutes(LEASE_MINUTES)).to_rfc3339()
}

/// The part `session` holds right now, if any.
fn held_by<'a>(plan: &'a Plan, session: &str, now: DateTime<Utc>) -> Option<(&'a str, &'a Lease)> {
    plan.leases
        .iter()
        .find(|(_, l)| l.state == "leased" && l.session == session && l.live(now))
        .map(|(k, l)| (k.as_str(), l))
}

/// What the note's own parts look like to the planner: `(key, state)` in order.
fn listing(vault: &Path, note: &str) -> Result<Vec<(String, String, String)>> {
    if fanout_canvas::is_canvas(vault, note) {
        return fanout_canvas::listing(vault, note);
    }
    let l = edit::run(
        vault,
        &json!({"action": "parts", "note": note}),
        Gate::Agent,
    )?;
    Ok(l["parts"]
        .as_array()
        .context("the note has no parts")?
        .iter()
        .map(|p| {
            (
                p["key"].as_str().unwrap_or_default().to_string(),
                p["state"].as_str().unwrap_or_default().to_string(),
                p["hash"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect())
}

/// Picks the part a claim gets: the named one if it is free, else the first part that still needs
/// writing. Nothing is changed.
fn pick(
    plan: &Plan,
    parts: &[(String, String, String)],
    want: Option<&str>,
    now: DateTime<Utc>,
) -> Result<String> {
    let free = |key: &str| match plan.leases.get(key) {
        None => true,
        Some(l) => !l.live(now),
    };
    match want {
        Some(w) => {
            let key = w.trim();
            if !parts.iter().any(|(k, _, _)| k == key) {
                let keys: Vec<&str> = parts.iter().map(|(k, _, _)| k.as_str()).collect();
                bail!("there is no part `{key}`; the parts are: {}", keys.join(", "));
            }
            match plan.leases.get(key) {
                Some(l) if l.state == "done" => {
                    bail!("part `{key}` is already done; HQ can reopen it with `release`")
                }
                Some(l) if l.live(now) => {
                    bail!("part `{key}` is being written by another helper; claim another part")
                }
                _ => Ok(key.to_string()),
            }
        }
        None => parts
            .iter()
            .find(|(k, s, _)| free(k) && (s == "empty" || s == "drafting"))
            .map(|(k, _, _)| k.clone())
            .context(
                "no part is left to claim: every part is written, held or done. Tell HQ and end your turn",
            ),
    }
}

fn style_line(plan: &Plan) -> Value {
    if plan.style.is_empty() {
        Value::Null
    } else {
        json!(plan.style)
    }
}

fn caller(args: &Value) -> Option<String> {
    args.get(CALLER_SESSION_ARG)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// The brief HQ pastes into each helper's start prompt: short on purpose.
fn helper_brief(note: &str) -> String {
    format!(
        "You are one of several helpers writing parts of the note `{note}`. Call office_part with action claim and note `{note}` (through hq_call): it gives you one part and a short style brief. Write only that part with action write (the markdown goes under the part's heading; keep to the part), then action done. Claim again only if you have time left; when claim says nothing is left, call report_done."
    )
}

pub struct OfficePartTool {
    pub(crate) vault: PathBuf,
    pub(crate) seam: Option<hq_tool_api::office::SharedSeam>,
}

const HQ_ONLY: &[&str] = &["plan", "assign", "status", "release", "close"];

impl OfficePartTool {
    /// One call, with the clock passed in so tests can move it.
    pub fn call(&self, args: &Value, now: DateTime<Utc>) -> Result<Value> {
        let action = text(args, "action")?;
        let note = text(args, "note")?;
        let who = caller(args);
        if who.is_some() && HQ_ONLY.contains(&action) {
            bail!(
                "`{action}` is for HQ, which opened this note for you; use claim, read, write and done"
            );
        }
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let vault = self.vault.as_path();
        match action {
            "plan" => self.plan(vault, note, args, now),
            "status" => self.status(vault, note, now),
            "close" => {
                let file = file_for(vault, note);
                let was = file.exists();
                let _ = std::fs::remove_file(&file);
                Ok(json!({"closed": was, "note": note}))
            }
            "assign" | "release" => self.hq_lease(vault, note, action, args, now),
            "parts" => {
                let plan = self.open_plan(vault, note, who.is_some())?;
                let rows: Vec<Value> = listing(vault, note)?
                    .into_iter()
                    .map(|(key, state, _)| {
                        let l = plan.as_ref().and_then(|p| p.leases.get(&key));
                        let held = l.filter(|l| l.live(now));
                        json!({
                            "key": key,
                            "state": state,
                            "lease": held.map(|l| l.state.clone()),
                        })
                    })
                    .collect();
                Ok(json!({"parts": rows}))
            }
            "claim" | "read" | "write" | "done" | "picture" => {
                let session = who.context(
                    "this action is for a helper working on a part; HQ reads with office_edit `part` and writes with `replace_part`",
                )?;
                self.helper(vault, note, action, &session, args, now)
            }
            other => bail!(
                "unknown action `{other}`; use plan, assign, status, release, close, parts, claim, read, write or done"
            ),
        }
    }

    fn open_plan(&self, vault: &Path, note: &str, required: bool) -> Result<Option<Plan>> {
        let plan = load(vault, note);
        if required && plan.is_none() {
            bail!("`{note}` is not open for helpers: HQ opens a note with `plan` first");
        }
        Ok(plan)
    }

    fn plan(&self, vault: &Path, note: &str, args: &Value, now: DateTime<Utc>) -> Result<Value> {
        let style = args
            .get("style")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if style.chars().count() > MAX_STYLE_CHARS {
            bail!(
                "the style brief is at most {MAX_STYLE_CHARS} characters: say tone, audience, colour and nothing else"
            );
        }
        let parts = listing(vault, note)?;
        if parts.is_empty() {
            bail!("this note has no parts to hand out");
        }
        let mut plan = load(vault, note).unwrap_or_else(|| Plan {
            note: note.to_string(),
            opened_at: now.to_rfc3339(),
            ..Plan::default()
        });
        plan.style = style;
        save(vault, &plan)?;
        let open = parts
            .iter()
            .filter(|(k, s, _)| {
                (s == "empty" || s == "drafting") && plan.leases.get(k).is_none_or(|l| !l.live(now))
            })
            .count();
        Ok(json!({
            "open_for_helpers": true,
            "note": note,
            "parts": parts.len(),
            "to_write": open,
            "helper_brief": if fanout_canvas::is_canvas(vault, note) {
                fanout_canvas::brief(note)
            } else {
                helper_brief(note)
            },
            "next": if fanout_canvas::is_canvas(vault, note) {
                "Start one helper per board to design (or fewer) with `helper_brief` as the start of its prompt. Check progress with `status`. When all are done, look at them with canvas_look."
            } else {
                "Start one helper per part to write (or fewer) with `helper_brief` as the start of its prompt. Check progress with `status`. When all are done, run office_check."
            }
        }))
    }

    fn status(&self, vault: &Path, note: &str, now: DateTime<Utc>) -> Result<Value> {
        let plan = self.open_plan(vault, note, true)?.unwrap_or_default();
        let rows: Vec<Value> = listing(vault, note)?
            .into_iter()
            .map(|(key, state, _)| {
                let l = plan.leases.get(&key);
                let (holder, lease_state, minutes) = match l {
                    Some(l) if l.state == "done" => (Some(l.session.clone()), "done", None),
                    Some(l) if l.live(now) => {
                        let left = DateTime::parse_from_rfc3339(&l.expires)
                            .map(|t| (t.with_timezone(&Utc) - now).num_minutes())
                            .unwrap_or(0);
                        (Some(l.session.clone()), "leased", Some(left))
                    }
                    Some(_) => (None, "expired", None),
                    None => (None, "open", None),
                };
                json!({"key": key, "state": state, "lease": lease_state, "holder": holder, "minutes_left": minutes})
            })
            .collect();
        Ok(json!({"note": note, "style": style_line(&plan), "parts": rows}))
    }

    fn hq_lease(
        &self,
        vault: &Path,
        note: &str,
        action: &str,
        args: &Value,
        now: DateTime<Utc>,
    ) -> Result<Value> {
        let mut plan = self.open_plan(vault, note, true)?.unwrap_or_default();
        let key = text(args, "part")?.trim().to_string();
        let parts = listing(vault, note)?;
        let Some((_, _, hash)) = parts.iter().find(|(k, _, _)| *k == key) else {
            let keys: Vec<&str> = parts.iter().map(|(k, _, _)| k.as_str()).collect();
            bail!(
                "there is no part `{key}`; the parts are: {}",
                keys.join(", ")
            );
        };
        if action == "release" {
            let had = plan.leases.remove(&key).is_some();
            save(vault, &plan)?;
            return Ok(json!({"released": had, "part": key}));
        }
        let session = text(args, "session")?.to_string();
        if let Some(l) = plan.leases.get(&key)
            && l.live(now)
            && l.session != session
        {
            bail!("part `{key}` is held by another helper; `release` it first");
        }
        if let Some((held, _)) = held_by(&plan, &session, now)
            && held != key
        {
            bail!("that session already holds `{held}`");
        }
        plan.leases.insert(
            key.clone(),
            Lease {
                session,
                expires: expires(now),
                base_hash: hash.clone(),
                state: "leased".into(),
            },
        );
        save(vault, &plan)?;
        Ok(json!({"assigned": key}))
    }

    fn helper(
        &self,
        vault: &Path,
        note: &str,
        action: &str,
        session: &str,
        args: &Value,
        now: DateTime<Utc>,
    ) -> Result<Value> {
        let mut plan = self.open_plan(vault, note, true)?.unwrap_or_default();
        match action {
            "claim" => {
                if let Some((held, _)) = held_by(&plan, session, now) {
                    bail!(
                        "you already hold `{held}`: write it and call done (or read it again with `read`) before claiming another"
                    );
                }
                let parts = listing(vault, note)?;
                let want = args.get("part").and_then(Value::as_str);
                let key = pick(&plan, &parts, want, now)?;
                if fanout_canvas::is_canvas(vault, note) {
                    let (hash, mut out) =
                        fanout_canvas::read(vault, note, &key, style_line(&plan))?;
                    fanout_canvas::rules(&mut out);
                    out["lease_minutes"] = json!(LEASE_MINUTES);
                    plan.leases.insert(
                        key,
                        Lease {
                            session: session.to_string(),
                            expires: expires(now),
                            base_hash: hash,
                            state: "leased".into(),
                        },
                    );
                    save(vault, &plan)?;
                    return Ok(out);
                }
                let part = edit::run(
                    vault,
                    &json!({"action": "part", "note": note, "part": key}),
                    Gate::Agent,
                )?;
                plan.leases.insert(
                    key.clone(),
                    Lease {
                        session: session.to_string(),
                        expires: expires(now),
                        base_hash: part["hash"].as_str().unwrap_or_default().to_string(),
                        state: "leased".into(),
                    },
                );
                save(vault, &plan)?;
                let pictures = self.pictures_needed(vault, note, &key);
                let next = if pictures.is_empty() {
                    "Call office_part write with this part and your markdown (the text under the heading only), then done."
                } else {
                    "Call office_part write with this part and your markdown (the text under the heading only; keep the picture lines). If you can make images, make each picture in `pictures_needed` as a png or jpg file in your working folder and call office_part picture with its `slot` and `file`. Then done."
                };
                Ok(json!({
                    "part": key,
                    "style": style_line(&plan),
                    "markdown": part["markdown"],
                    "state": part["state"],
                    "pictures_needed": pictures,
                    "lease_minutes": LEASE_MINUTES,
                    "next": next,
                }))
            }
            "read" | "write" | "done" | "picture" => {
                let (key, lease) = held_by(&plan, session, now)
                    .map(|(k, l)| (k.to_string(), l.clone()))
                    .context("you hold no part (it may have expired): call claim")?;
                if let Some(named) = args.get("part").and_then(Value::as_str)
                    && named.trim() != key
                {
                    bail!("you hold `{key}`, not `{}`", named.trim());
                }
                match action {
                    "read" if fanout_canvas::is_canvas(vault, note) => {
                        let (hash, out) =
                            fanout_canvas::read(vault, note, &key, style_line(&plan))?;
                        let mut l = lease;
                        l.expires = expires(now);
                        l.base_hash = hash;
                        plan.leases.insert(key.clone(), l);
                        save(vault, &plan)?;
                        Ok(out)
                    }
                    "write" if fanout_canvas::is_canvas(vault, note) => {
                        // The gateway's proof of who is writing rides along, so the note's history
                        // names the helper.
                        let mut w = json!({"note": note, "part": key});
                        w[CALLER_SESSION_ARG] = json!(session);
                        let (hash, out) = fanout_canvas::write(
                            vault,
                            self.seam.as_ref(),
                            note,
                            &key,
                            text(args, "markdown")?,
                            &lease.base_hash,
                            &w,
                        )?;
                        let mut l = lease;
                        l.expires = expires(now);
                        l.base_hash = hash;
                        plan.leases.insert(key.clone(), l);
                        save(vault, &plan)?;
                        Ok(out)
                    }
                    "picture" if fanout_canvas::is_canvas(vault, note) => {
                        bail!(
                            "a canvas takes no picture slots: place a vault picture with <image src=\"…\"/> in your board's markup"
                        )
                    }
                    "read" => {
                        let part = edit::run(
                            vault,
                            &json!({"action": "part", "note": note, "part": key}),
                            Gate::Agent,
                        )?;
                        let mut l = lease;
                        l.expires = expires(now);
                        l.base_hash = part["hash"].as_str().unwrap_or_default().to_string();
                        plan.leases.insert(key.clone(), l);
                        save(vault, &plan)?;
                        Ok(json!({
                            "part": key,
                            "style": style_line(&plan),
                            "markdown": part["markdown"],
                            "state": part["state"],
                        }))
                    }
                    "picture" => {
                        let slot = text(args, "slot")?;
                        let file = text(args, "file")?;
                        let doc = hq_suite_adapter::edit_plan::load(vault, note)?.1;
                        let mine = hq_suite_adapter::slots::open_in_part(vault, note, &doc, &key);
                        if !mine.iter().any(|(src, _)| src == slot.trim()) {
                            let names: Vec<&str> = mine.iter().map(|(s, _)| s.as_str()).collect();
                            bail!(
                                "`{slot}` is not a picture still needed in your part `{key}`; the ones that are: {}",
                                if names.is_empty() {
                                    "none".to_string()
                                } else {
                                    names.join(", ")
                                }
                            );
                        }
                        let source = hq_tool_api::office::picture_source().context(
                            "pictures cannot be handed over from here: this HQ has no link to the helper's computer. Say so in report_done and name the file",
                        )?;
                        let (_mime, bytes) = source.fetch(session, file.trim())?;
                        let placed =
                            hq_suite_adapter::slots::fill(vault, note, slot.trim(), &bytes)?;
                        let mut l = lease;
                        l.expires = expires(now);
                        plan.leases.insert(key.clone(), l);
                        save(vault, &plan)?;
                        let left = hq_suite_adapter::slots::open_in_part(vault, note, &doc, &key)
                            .len()
                            .saturating_sub(1);
                        Ok(json!({"placed": placed, "pictures_left_in_your_part": left}))
                    }
                    "write" => {
                        let markdown = text(args, "markdown")?;
                        let mut w = json!({
                            "action": "replace_part",
                            "note": note,
                            "part": key,
                            "hash": lease.base_hash,
                            "markdown": markdown,
                        });
                        // The gateway's proof of who is writing rides along, so the note's history
                        // names the helper.
                        w[CALLER_SESSION_ARG] = json!(session);
                        let out = self.write(vault, note, &w)?;
                        let new_hash = out["part"]["hash"].as_str().unwrap_or_default().to_string();
                        let mut l = lease;
                        l.expires = expires(now);
                        l.base_hash = new_hash;
                        plan.leases.insert(key.clone(), l);
                        save(vault, &plan)?;
                        Ok(json!({
                            "written": key,
                            "next": "Call done when this part is finished, or write again to improve it."
                        }))
                    }
                    _ => {
                        let mut l = lease;
                        l.state = "done".into();
                        plan.leases.insert(key.clone(), l);
                        save(vault, &plan)?;
                        let parts = listing(vault, note)?;
                        let left = parts
                            .iter()
                            .filter(|(k, s, _)| {
                                (s == "empty" || s == "drafting")
                                    && plan.leases.get(k).is_none_or(|l| !l.live(now))
                            })
                            .count();
                        Ok(json!({
                            "done": key,
                            "parts_left_to_claim": left,
                            "next": if left > 0 {
                                "Claim another part if you have time, else call report_done."
                            } else {
                                "Nothing is left. Call report_done."
                            }
                        }))
                    }
                }
            }
            _ => unreachable!("checked by the caller"),
        }
    }

    fn pictures_needed(&self, vault: &Path, note: &str, key: &str) -> Vec<Value> {
        let Ok((_, doc)) = hq_suite_adapter::edit_plan::load(vault, note) else {
            return Vec::new();
        };
        hq_suite_adapter::slots::open_in_part(vault, note, &doc, key)
            .into_iter()
            .map(|(slot, alt)| json!({"slot": slot, "what_it_shows": alt}))
            .collect()
    }

    fn write(&self, vault: &Path, note: &str, args: &Value) -> Result<Value> {
        let out = match &self.seam {
            Some(seam) => {
                let mut out = None;
                seam.write(note, args, &mut || {
                    out = Some(edit::apply(vault, args, Gate::Agent)?);
                    Ok(())
                })?;
                out.context("the write produced no result")?
            }
            None => edit::apply(vault, args, Gate::Agent)?,
        };
        if let Some(revision) = out.get("revision").and_then(Value::as_str) {
            hq_tool_api::office::notify_note_changed(note, revision);
        }
        Ok(out)
    }
}

#[async_trait]
impl HqTool for OfficePartTool {
    fn name(&self) -> &str {
        "office_part"
    }

    fn search_hint(&self) -> Option<&str> {
        Some(
            "Several helpers write one document, deck or sheet together, each its own part. Open a note for helpers, claim a section or slide, write it, mark it done",
        )
    }

    fn description(&self) -> &str {
        "Let several helpers fill one document, deck or sheet at once, each its own part, with no \
         collisions. HQ: `plan` (`note`, optional `style`, at most 800 characters: tone, audience, \
         colour) opens the note for helpers and returns a short `helper_brief` to put at the start of \
         each helper's prompt; `status` shows who holds what; `assign` (`part`, `session`) and \
         `release` (`part`) move a part; `close` ends it. Helper: `claim` (optionally a `part`) \
         returns one part's text, the pictures it still needs and the style brief and nothing else of the note; `write` (`markdown`, \
         the text under the part's heading) fills it; `picture` (`slot`, `file`) puts an image file the \
         helper made in its own working folder into one of its part's picture slots; `read` reads it again; `done` finishes it; `parts` \
         lists the parts. A part is held for 30 minutes and every call renews it. A write is refused if \
         HQ changed the part since the helper read it. Parts are named like `section:Budget` or \
         `card:Q3 results` (see `office_edit` action `parts`)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["action", "note"],
            "properties": {
                "lease": { "type": "string" },
                "action": {"type": "string", "enum": ["plan", "assign", "status", "release", "close", "parts", "claim", "read", "write", "picture", "done"]},
                "note": {"type": "string", "description": "Vault-relative path of the note."},
                "part": {"type": "string", "description": "A part's key, such as `section:Budget`."},
                "style": {"type": "string", "description": "plan: the short style brief every helper gets."},
                "session": {"type": "string", "description": "assign: the helper session to give the part to."},
                "markdown": {"type": "string", "description": "write: the text under the part's heading (a sheet, tile or plot part: the whole block)."},
                "slot": {"type": "string", "description": "picture: the picture link in your part, as listed in `pictures_needed`."},
                "file": {"type": "string", "description": "picture: the png or jpg you made, a path inside your own working folder."}
            }
        })
    }

    fn category(&self) -> &str {
        "office"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let tool = OfficePartTool {
            vault: self.vault.clone(),
            seam: self.seam.clone(),
        };
        crate::file_work(move || tool.call(&args, Utc::now())).await?
    }
}

#[cfg(test)]
#[path = "fanout_tests.rs"]
mod tests;
