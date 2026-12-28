//! `watcher`: HQ waits for something so the owner does not have to, with no model call while it
//! waits. A web page changing, a site going down, new mail, a computer coming online, a vault note
//! changing, a password left in a file, and on the phone a text message, an app's notification or the battery.
//!
//! HQ looks at what it can see on the daemon's minute tick ([`sweep`]). The phone's kinds are
//! matched on the phone: it fetches the rules, applies them there and reports only that one fired
//! ([`phone_fired`]), so no message leaves the phone. A watch on messages also waits for one tap
//! on the phone before it starts, so a rule slipped in by outside text cannot probe them.
//!
//! A watch may carry `then`: what HQ should do when it fires, in the owner's words. That runs as
//! a turn HQ started itself, with everything such a turn is not allowed to do.
//!
//! Plan and limits: `docs/WATCHERS.md`.

pub mod look;
pub mod running;
pub mod sweep;

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use chrono::{NaiveDateTime, Utc};
use chrono_tz::Tz;
use hq_core::watch::{KINDS, Spec};
use hq_db::Database;
use hq_db::watches::{self, NewWatch, Watch};
use serde_json::{Map, Value, json};

use crate::agent_host::blocking;
use crate::reminders::fire::when_words;
use crate::reminders::schedule::resolve_wall_clock;
use hq_tool_api::registry::{HqTool, ToolPolicy};
use hq_tool_api::util::arg_str;

pub use look::{Resolve, Senses};
pub use sweep::{NOTICE_KIND, Swept, phone_fired, sweep, then_prompt};

pub const TOOL: &str = "watcher";
/// Watches open at once.
pub const MAX_OPEN: usize = 30;
const DEFAULT_DAYS: i64 = 30;
const MAX_DAYS: i64 = 180;
/// Days a message watch waits to be turned on before it is dropped.
const ARM_DAYS: i64 = 7;
const MAX_TITLE: usize = 80;
const MAX_THEN: usize = 1000;
/// How long `list` still shows a watch that ended.
const SHOW_ENDED_SECS: i64 = 7 * 24 * 60 * 60;

/// Arguments that belong to the watch's rule.
const SPEC_KEYS: &[&str] = &[
    "kind",
    "url",
    "when",
    "phrase",
    "query",
    "server",
    "tool",
    "input",
    "host",
    "path",
    "from",
    "contains",
    "min_amount",
    "app",
    "level",
];

pub struct WatcherTool {
    db: Arc<Database>,
    senses: Arc<Senses>,
    /// The web chat this session answers, which hears what a watch it makes finds.
    chat: Option<String>,
}

/// The senses of a running HQ: the web as `web` reads it, the vault at `vault`, and the owner's
/// computers from the config.
pub fn senses(
    web: Arc<dyn hq_core::watch::WatchWeb>,
    apps: Arc<dyn hq_core::watch::WatchApps>,
    vault: std::path::PathBuf,
) -> Arc<Senses> {
    Arc::new(Senses {
        web,
        apps,
        vault,
        resolve: Arc::new(crate::agent_host::host),
    })
}

pub fn create_watcher_tools(
    db: Arc<Database>,
    senses: Arc<Senses>,
    chat: Option<String>,
) -> Vec<Box<dyn HqTool>> {
    vec![Box::new(WatcherTool { db, senses, chat })]
}

fn text<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn creating(args: &Value) -> bool {
    text(args, "action") == Some("create")
}

/// Whether a call asks HQ to do something on its own later, when a watch fires.
pub fn sets_up_an_action(args: &Value) -> bool {
    creating(args) && text(args, "then").is_some()
}

/// The web address a call would start reading again and again.
pub fn watched_url(args: &Value) -> Option<&str> {
    if creating(args) {
        text(args, "url")
    } else {
        None
    }
}

/// The words on the owner's card, when a call needs one: what is waited for and what HQ would do.
pub fn describe(args: &Value) -> Option<String> {
    let what = spec_from(args).ok()?.describe();
    let then = text(args, "then")?;
    Some(format!(
        "If approved, HQ waits until {what}, and then does this on its own: \"{then}\""
    ))
}

/// The rule a call names.
pub fn spec_from(args: &Value) -> Result<Spec> {
    let mut picked = Map::new();
    for key in SPEC_KEYS {
        match args.get(*key) {
            Some(Value::String(s)) if s.trim().is_empty() => {}
            Some(Value::Null) | None => {}
            // A model may send the arguments as text.
            Some(Value::String(s)) if *key == "input" => {
                let v: Value = serde_json::from_str(s)
                    .map_err(|_| anyhow::anyhow!("`input` is not a JSON object"))?;
                picked.insert((*key).to_string(), v);
            }
            Some(Value::String(s)) => {
                picked.insert((*key).to_string(), json!(s.trim()));
            }
            Some(v) => {
                picked.insert((*key).to_string(), v.clone());
            }
        }
    }
    let kind = text(args, "kind").unwrap_or_default().to_string();
    if !KINDS.contains(&kind.as_str()) {
        bail!("`kind` is one of {}", KINDS.join(", "));
    }
    let spec: Spec = serde_json::from_value(Value::Object(picked))
        .map_err(|e| anyhow::anyhow!("that {kind} watch is not complete: {e}"))?;
    spec.validate().map_err(|e| anyhow::anyhow!(e))?;
    Ok(spec)
}

/// One line, short: titles are shown in the chat and in pushes.
fn title_of(args: &Value, spec: &Spec) -> String {
    let title = text(args, "title").map_or_else(|| spec.describe(), str::to_string);
    let one_line = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() > MAX_TITLE {
        format!(
            "{}…",
            one_line.chars().take(MAX_TITLE - 1).collect::<String>()
        )
    } else {
        one_line
    }
}

fn owner_zone(db: &Database) -> Tz {
    hq_db::owner_prefs::timezone(db).unwrap_or(chrono_tz::UTC)
}

/// `by` as a UTC epoch, in the owner's time zone.
fn deadline(args: &Value, tz: Tz, now: i64) -> Result<Option<i64>> {
    let Some(by) = text(args, "by") else {
        return Ok(None);
    };
    let naive = ["%Y-%m-%dT%H:%M", "%Y-%m-%d %H:%M"]
        .iter()
        .find_map(|f| NaiveDateTime::parse_from_str(by, f).ok())
        .ok_or_else(|| {
            anyhow::anyhow!("`by` looks like 2026-11-27T16:00, the owner's local time; got '{by}'")
        })?;
    let at = resolve_wall_clock(tz, naive);
    if at <= now {
        bail!(
            "`by` has already passed (it is {} now)",
            when_words(now, now, tz)
        );
    }
    if at > now + MAX_DAYS * 86_400 {
        bail!("`by` is more than {MAX_DAYS} days away");
    }
    Ok(Some(at))
}

/// A watch as the tool and the apps show it.
pub fn watch_json(w: &Watch, now: i64, tz: Tz) -> Value {
    let spec: Option<Spec> = serde_json::from_str(&w.spec).ok();
    let time = |t: i64| when_words(t, now, tz);
    json!({
        "id": w.id,
        "ref": w.short_ref(),
        "title": w.title,
        "kind": w.kind,
        "status": w.status,
        "waiting_for": spec.as_ref().map(Spec::describe),
        "on_phone": spec.as_ref().is_some_and(Spec::on_phone),
        "repeats": w.repeats,
        "then": w.then_prompt,
        "checks_every_minutes": (w.every_secs > 0).then_some(w.every_secs / 60),
        "until": time(w.expires_at),
        "tell_me_if_not_by": w.deadline_at.map(time),
        "fired": w.fired_count,
        "last_fired": w.last_fired_at.map(time),
        "trouble": w.failing_since.and(w.last_error.as_deref()),
    })
}

/// Open watches and those that ended this week, as `list` and the apps show them. With
/// `with_rules`, the phone's watches carry their rule, for the phone to apply.
pub fn listed(db: &Database, now: i64, with_rules: bool) -> Result<Vec<Value>> {
    let tz = owner_zone(db);
    Ok(watches::list(db, now - SHOW_ENDED_SECS)?
        .iter()
        .map(|w| {
            let mut v = watch_json(w, now, tz);
            let rule = serde_json::from_str::<Spec>(&w.spec)
                .ok()
                .filter(|s| with_rules && s.on_phone());
            if let Some(rule) = rule {
                v["spec"] = json!(rule);
            }
            v
        })
        .collect())
}

impl WatcherTool {
    async fn create(&self, args: &Value) -> Result<Value> {
        let spec = spec_from(args)?;
        let now = Utc::now().timestamp();
        let tz = owner_zone(&self.db);
        let then = text(args, "then");
        if then.is_some_and(|t| t.chars().count() > MAX_THEN) {
            bail!("`then` is longer than {MAX_THEN} characters");
        }
        let deadline = deadline(args, tz, now)?;
        let days = match args.get("days").and_then(Value::as_i64) {
            None if matches!(spec, Spec::Passwords { .. }) => MAX_DAYS,
            None => DEFAULT_DAYS,
            Some(d) if (1..=MAX_DAYS).contains(&d) => d,
            Some(_) => bail!("`days` is from 1 to {MAX_DAYS}"),
        };
        let mut expires = now + days * 86_400;
        if let Some(d) = deadline {
            expires = expires.max(d + 86_400);
        }
        let (usual, least) = spec.every();
        let every = args
            .get("every_minutes")
            .and_then(Value::as_i64)
            .filter(|_| usual > 0)
            .map_or(usual, |m| m.saturating_mul(60).clamp(least, 24 * 60 * 60));
        let repeats = args
            .get("repeat")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| spec.repeats_by_default());
        let stored = serde_json::to_string(&spec)?;
        if let Some(w) = watches::open(&self.db)?
            .into_iter()
            .find(|w| w.spec == stored)
        {
            let mut v = watch_json(&w, now, tz);
            v["note"] = json!("Already watching exactly this; nothing new was started.");
            return Ok(v);
        }

        let mut state = look::State::default();
        let mut warning = None;
        if !spec.on_phone() {
            let (first, rule, senses) = (spec.clone(), spec.clone(), self.senses.clone());
            let (looked, seen_state) = blocking(move || {
                let mut state = look::State::default();
                let looked = look::look(&first, &mut state, &senses);
                (looked, state)
            })
            .await?;
            state = seen_state;
            match looked {
                Ok(_) => {
                    if let Some(why) = look::already(&rule, &state) {
                        bail!("{why}, so there is nothing to wait for. Nothing is being watched.");
                    }
                }
                // A computer that is asleep now may answer later; a page or note that cannot be
                // read at all is more likely the wrong address.
                Err(e) if matches!(rule, Spec::Mail { .. } | Spec::Computer { .. }) => {
                    warning = Some(format!(
                        "I could not check just now ({e}). The watch keeps trying."
                    ));
                }
                Err(e) => bail!("{e}. Nothing is being watched."),
            }
        }
        let status = if spec.needs_arming() {
            expires = expires.min(now + ARM_DAYS * 86_400).max(now + 86_400);
            watches::WAITING_PHONE
        } else {
            watches::WATCHING
        };
        let id = uuid::Uuid::new_v4().to_string();
        let title = title_of(args, &spec);
        let made = watches::create(
            &self.db,
            &NewWatch {
                id: &id,
                kind: spec.kind(),
                title: &title,
                spec: &stored,
                then_prompt: then,
                repeats,
                every_secs: every,
                created_at: now,
                expires_at: expires,
                deadline_at: deadline,
                first_check_at: now + every,
                status,
                state: &state.to_json(),
                owner_thread: self.chat.as_deref(),
            },
            MAX_OPEN,
        )?;
        let Some(w) = made else {
            bail!("{MAX_OPEN} watches are already open; stop one with watcher action stop first");
        };
        let mut v = watch_json(&w, now, tz);
        v["note"] = json!(if spec.needs_arming() {
            "Saved, not watching yet. It starts after one tap on the owner's phone, which shows a \
             notice to turn it on (HQ app, Settings, Watches). The message never leaves the phone; \
             you only learn that it matched. Say both in a line."
        } else if spec.on_phone() {
            "Saved. The owner's phone picks it up the next time it checks in, usually within a \
             few minutes. Do not wait or poll."
        } else {
            "Watching. Do not wait, poll or check again yourself: HQ says so in the chat and \
             with a notification when it happens. Tell the owner in one or two lines exactly what \
             it waits for and where, how often it looks, until when, and that Work lists it with \
             Stop."
        });
        let there = state.files_with_passwords();
        if there > 0 {
            v["already_there"] = json!(format!(
                "Files there that hold a password or key today: {there}. This watch only speaks of new ones: `lockbox_from_file` with sweep lists these."
            ));
        }
        if let Some(why) = warning {
            v["warning"] = json!(why);
        }
        Ok(v)
    }

    fn list(&self) -> Result<Value> {
        let now = Utc::now().timestamp();
        // Pull request checks and routines are watched too, though other tools make them.
        let also: Vec<_> = running::running(&self.db, now)?
            .into_iter()
            .filter(|r| r.source != running::WATCH)
            .collect();
        Ok(json!({ "watches": listed(&self.db, now, false)?, "also_running": also }))
    }

    fn stop(&self, args: &Value) -> Result<Value> {
        let now = Utc::now().timestamp();
        let wanted = arg_str(args, "id");
        let wanted = wanted.trim();
        let targets = if wanted.eq_ignore_ascii_case("all") {
            watches::open(&self.db)?
        } else {
            match watches::find(&self.db, wanted)? {
                Some(w) => vec![w],
                None => {
                    bail!("no open watch matches `{wanted}`; watcher action list shows their refs")
                }
            }
        };
        let mut stopped = Vec::new();
        for w in targets {
            if watches::cancel(&self.db, &w.id, now)? {
                stopped.push(w.title.clone());
            }
        }
        Ok(json!({ "stopped": stopped }))
    }
}

#[async_trait]
impl HqTool for WatcherTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "Wait for something so the owner need not: create, list or stop (id or \"all\"). kind: page (url; when changes/appears/disappears, phrase), site (url), mail (Gmail query only), connected (Zoho mail or any other connected app: server e.g. hq_zoho or google, tool, input, a read you tried that lists items), computer (host; online/offline), note (vault path), passwords (path of a folder on host), matched on the phone: sms (from, contains, min_amount), notification (app, from, contains; never bank or money apps, use sms), battery (low/unplugged/plugged, level). then: what to do when it fires. by: say if nothing by this local time. repeat, days. A clock time is remind_create, CI is pr_watch."
    }

    fn search_hint(&self) -> Option<&str> {
        Some("watch a page, site, mail, text or notification")
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["create", "list", "stop"] },
                "kind": { "type": "string", "enum": KINDS },
                "title": { "type": "string", "description": "A few words naming it" },
                "url": { "type": "string" },
                "when": { "type": "string" },
                "phrase": { "type": "string" },
                "query": { "type": "string" },
                "server": { "type": "string" },
                "tool": { "type": "string" },
                "input": { "type": "object" },
                "host": { "type": "string" },
                "path": { "type": "string" },
                "from": { "type": "string" },
                "contains": { "type": "string" },
                "min_amount": { "type": "integer" },
                "app": { "type": "string" },
                "level": { "type": "integer" },
                "then": { "type": "string" },
                "by": { "type": "string", "description": "2026-11-27T16:00" },
                "repeat": { "type": "boolean" },
                "days": { "type": "integer" },
                "every_minutes": { "type": "integer" },
                "id": { "type": "string" }
            },
            "required": ["action"]
        })
    }

    fn category(&self) -> &str {
        "scheduling"
    }

    fn tool_policy(&self) -> ToolPolicy {
        ToolPolicy::Weak
    }

    fn requires_live_user_turn(&self) -> bool {
        true
    }

    fn is_destructive(&self) -> bool {
        false
    }

    fn checks_arguments(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        match text(&args, "action") {
            Some("create") => self.create(&args).await,
            Some("list") => self.list(),
            Some("stop") => self.stop(&args),
            _ => bail!("action is create, list or stop"),
        }
    }
}

#[cfg(test)]
mod tests;
