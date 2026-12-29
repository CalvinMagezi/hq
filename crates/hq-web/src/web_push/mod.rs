//! Web Push: the server end of push notifications to the PWA (`docs/WEB_PUSH.md`).
//!
//! Browsers subscribe through `/api/notifications/push/*` (see [`api`]). New inbox items
//! (`value_items`) are taken by the dispatcher, encrypted per subscription ([`encrypt`]),
//! signed for with the server's VAPID key ([`vapid`]) and posted to each browser's push
//! service. Anything that writes the inbox, `notify_owner` included, gets pushed without
//! holding a key, since every process shares the vault database.

pub(crate) mod api;
pub(crate) mod encrypt;
mod gate;
pub(crate) mod vapid;

use anyhow::{Context, Result};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use chrono::Utc;
use hq_core::config::WebPushConfig;
use hq_core::types::{ValueItem, ValueKind, ValueState};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::WsState;

/// How often an item held back (quiet hours) is looked at again.
const HELD_RECHECK: Duration = Duration::from_secs(60);
/// How long nothing is sent after a push service could not be reached. Shorter than
/// [`HELD_RECHECK`], so the next look is not skipped.
const UNREACHED_PAUSE: Duration = Duration::from_secs(45);
/// Items older than this are never pushed, so a server that was down does not replay them.
const PUSH_WINDOW_MINUTES: i64 = 60;
/// How long a push service keeps a message for a device that is offline.
const PUSH_TTL_SECS: u32 = 24 * 60 * 60;
/// Failed pushes in a row after which a subscription is dropped.
const MAX_FAILURES: i64 = 5;
const TITLE_CHARS: usize = 120;
/// Waiting items a returning subscription gets again at most; the worker folds the rest.
const REPLAY_MAX: usize = 50;
/// Where a tap goes when the item names no page.
const DEFAULT_LINK: &str = "/inbox";

/// Inbox sources that are always pushed: what agents send through `notify_owner`, a new device
/// signing in, which the owner must hear about even with no chat app connected, and due-date
/// reminders.
const ALWAYS_PUSHED_SOURCES: &[&str] = &[
    hq_tools::notify::NOTIFY_SOURCE,
    crate::device_auth::DEVICE_SIGN_IN_SOURCE,
    // A reminder the person asked for in chat: it is only useful if it reaches them.
    hq_core::types::DUE_REMINDER_SOURCE,
    // A reminder the owner set for a time: it must ring when they chose.
    hq_core::types::REMINDER_SOURCE,
    // A CI watch the owner asked for in chat: "ping me when green" is only useful if it reaches them.
    hq_core::types::PR_WATCH_SOURCE,
    hq_core::types::WATCHER_SOURCE,
    // Notes the owner pressed "Take notes" for: they are waiting to hear where those went.
    hq_core::types::MEET_NOTES_SOURCE,
    // The one message that says a walk-away or a charter is over, with what waits.
    hq_tools::charter::BRIEF_SOURCE,
    // A question with a deadline: a default may fire if it is not seen.
    hq_db::owner_decisions::SOURCE,
];

/// A request that never buzzes and never counts: the day's message says it waits.
const QUIET_ASK_SOURCE: &str = hq_agent::skill_review::HOLD_SOURCE;

/// Whether an inbox item may buzz the owner's devices at all: the one rule behind web push and the
/// phone's notices, so they cannot disagree.
///
/// Only HQ itself reaches the owner, and only for what counts toward Needs you
/// (`notifications_api`, `docs/plans/quiet-fleet.md`): a decision that is theirs (`owner_only`) or
/// any approval that is not a dismiss-only notice and not a helper's request its own fleet answers.
/// The always-pushed sources (`notify_owner` from the owner's own agents, a new sign-in,
/// reminders) alert too. `push_all` adds every other item of the owner's own topics, never a
/// helper's. A tip, a digest and an upkeep note wait in the Inbox.
pub(crate) fn alerts_owner(
    source: &str,
    owner_only: bool,
    needs_answer: bool,
    dedup_key: Option<&str>,
    push_all: bool,
) -> bool {
    use hq_db::inbox_prefs::{Audience, Topic, audience};
    if audience(source, owner_only, needs_answer) != Audience::Owner {
        return false;
    }
    // The morning brief's one notice: counts only, raised at most once a day by the brief itself.
    if source == hq_core::briefs::NOTICE_SOURCE {
        return true;
    }
    // Starting, resuming or handing work to a helper is routine plumbing. The card waits in
    // Needs you; the outcome (done, stuck, a gate at the outer boundary) is what buzzes.
    if is_helper_start_key(dedup_key) {
        return false;
    }
    if needs_answer {
        // A skill change waiting for a yes counts in Needs you and waits there: it is never urgent.
        if source == QUIET_ASK_SOURCE {
            return false;
        }
        // Staged work waits in the Inbox and the Decision Desk; the owner opens it when ready.
        if source == hq_core::handoff::SOURCE {
            return false;
        }
        return owner_only
            || (!crate::notifications_api::is_notice(dedup_key)
                && Topic::of_source(source) != Topic::Helpers);
    }
    push_all || ALWAYS_PUSHED_SOURCES.contains(&source)
}

/// The tools whose approval card is a helper start (`owner-approval:<chat>:<tool>:<digest>`).
const HELPER_START_TOOLS: [&str; 3] = [
    "harness_session_spawn",
    "work_intake",
    "harness_session_resume",
];

/// Whether `key` is the approval card of a helper start, resume or handoff.
fn is_helper_start_key(key: Option<&str>) -> bool {
    let Some(rest) = key.and_then(|k| k.strip_prefix("owner-approval:")) else {
        return false;
    };
    let mut parts = rest.rsplit(':');
    let _digest = parts.next();
    parts
        .next()
        .is_some_and(|tool| HELPER_START_TOOLS.contains(&tool))
}

/// Requests from helpers for a folder or a sandbox change that HQ's own policy did not settle.
/// However many a team files at once, they share one notification slot (`HELPER_ACCESS_TAG`), so
/// the newest replaces the last instead of one buzz per helper.
fn is_helper_access(item: &ValueItem) -> bool {
    matches!(
        item.source_task.as_str(),
        "sandbox-grants" | "session-folders"
    )
}

/// Tag shared by every helper access request on the lock screen.
const HELPER_ACCESS_TAG: &str = "hq-helper-access";

pub(crate) struct WebPush {
    key: vapid::VapidKey,
    subject: String,
    pub(crate) config: WebPushConfig,
    http: reqwest::Client,
    gate: gate::Gate,
    /// Until when the dispatcher rests, after a pass that could not reach a push service.
    paused_until: std::sync::Mutex<Option<std::time::Instant>>,
}

/// How long a push service keeps a reply notice for an offline device. A reply that waited
/// longer than this is already old news in the chat.
const REPLY_TTL_SECS: u32 = 60 * 60;

/// The push service's delivery hints for one message (RFC 8030).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Delivery<'a> {
    pub(crate) urgent: bool,
    pub(crate) ttl_secs: u32,
    /// Replaces an earlier message with the same topic that has not been delivered yet.
    /// Base64url characters only, at most 32.
    pub(crate) topic: Option<&'a str>,
}

/// What one push to one subscription came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PushOutcome {
    Sent,
    /// The push service says the subscription is gone; it was removed.
    Removed,
    Failed(String),
    /// No answer from the push service: this server's network, so not the subscription's fault.
    Unreached(String),
}

impl WebPush {
    pub(crate) fn new(
        vault_path: &Path,
        config: &WebPushConfig,
        web_allowed_origins: &[String],
    ) -> Result<Self> {
        let key = vapid::VapidKey::load_or_create(&vapid::key_path(vault_path))?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .build()
            .context("building the push HTTP client")?;
        Ok(Self {
            key,
            subject: config.effective_subject(web_allowed_origins),
            config: config.clone(),
            http,
            gate: gate::Gate::new(config.quiet_hours_utc.as_deref(), config.non_urgent_per_day),
            paused_until: std::sync::Mutex::new(None),
        })
    }

    pub(crate) fn public_key(&self) -> String {
        self.key.public_key_b64()
    }

    /// Whether the dispatcher pushes `item`. Never one that is device-only (how the person uses
    /// HQ): a push crosses a third party's push service, even if encrypted.
    fn wants(&self, item: &ValueItem) -> bool {
        if item.is_device_only() {
            return false;
        }
        let open = matches!(
            item.state,
            ValueState::Pending | ValueState::Routed | ValueState::Delivered
        );
        let needs_answer = matches!(item.kind, ValueKind::ActionNeeded | ValueKind::Proposal);
        open && alerts_owner(
            &item.source_task,
            item.owner_only,
            needs_answer,
            item.dedup_key.as_deref(),
            self.config.push_all,
        )
    }

    /// Pushes `payload` to one subscription, recording the result on it.
    pub(crate) async fn send(
        &self,
        db: &hq_db::Database,
        sub: &hq_db::push_subscriptions::PushSubscription,
        payload: &[u8],
        urgent: bool,
    ) -> PushOutcome {
        let opts = Delivery {
            urgent,
            ttl_secs: PUSH_TTL_SECS,
            topic: None,
        };
        self.send_with(db, sub, payload, opts).await
    }

    /// [`Self::send`] with the push service's own delivery hints.
    pub(crate) async fn send_with(
        &self,
        db: &hq_db::Database,
        sub: &hq_db::push_subscriptions::PushSubscription,
        payload: &[u8],
        opts: Delivery<'_>,
    ) -> PushOutcome {
        let outcome = match self.post(sub, payload, opts).await {
            Ok(status) if status.is_success() => PushOutcome::Sent,
            Ok(status) if status.as_u16() == 404 || status.as_u16() == 410 => PushOutcome::Removed,
            Ok(status) => PushOutcome::Failed(format!("push service answered {status}")),
            Err(e) if e.is::<reqwest::Error>() => PushOutcome::Unreached(format!("{e:#}")),
            Err(e) => PushOutcome::Failed(format!("{e:#}")),
        };
        let recorded = match &outcome {
            PushOutcome::Sent => hq_db::push_subscriptions::record_success(db, &sub.endpoint),
            PushOutcome::Removed => {
                hq_db::push_subscriptions::delete(db, &sub.endpoint).map(|_| ())
            }
            // Not counted: a few notices during one short drop would remove a good subscription.
            PushOutcome::Unreached(err) => {
                tracing::debug!(endpoint = %host_of(&sub.endpoint), "web push: no answer: {err}");
                Ok(())
            }
            PushOutcome::Failed(err) => {
                hq_db::push_subscriptions::record_failure(db, &sub.endpoint, err).and_then(|n| {
                    if n >= MAX_FAILURES {
                        tracing::warn!(endpoint = %host_of(&sub.endpoint), failures = n, "web push: dropping a subscription that keeps failing");
                        hq_db::push_subscriptions::delete(db, &sub.endpoint)?;
                    }
                    Ok(())
                })
            }
        };
        if let Err(e) = recorded {
            tracing::warn!("web push: could not record a push result: {e:#}");
        }
        outcome
    }

    async fn post(
        &self,
        sub: &hq_db::push_subscriptions::PushSubscription,
        payload: &[u8],
        opts: Delivery<'_>,
    ) -> Result<reqwest::StatusCode> {
        let endpoint = reqwest::Url::parse(&sub.endpoint).context("bad endpoint")?;
        let keys = encrypt::ReceiverKeys::new(
            &B64.decode(sub.p256dh.trim_end_matches('='))?,
            &B64.decode(sub.auth.trim_end_matches('='))?,
        )?;
        let body = encrypt::encrypt(&keys, payload)?;
        let mut req = self.http.post(endpoint.clone());
        // A push service holds one message per topic for a device that is offline, so a phone
        // that was off for an hour wakes to the newest reply notice, not to a pile of them.
        if let Some(topic) = opts.topic {
            req = req.header("Topic", topic);
        }
        let res = req
            .header("TTL", opts.ttl_secs.to_string())
            .header("Urgency", if opts.urgent { "high" } else { "normal" })
            .header("Content-Encoding", "aes128gcm")
            .header("Content-Type", "application/octet-stream")
            .header(
                "Authorization",
                self.key.authorization(&endpoint, &self.subject)?,
            )
            .body(body)
            .send()
            .await?;
        Ok(res.status())
    }

    /// One pass of the dispatcher: claims each new item it wants and pushes it. An urgent one that
    /// reached no browser because a push service did not answer is given back for a later pass.
    pub(crate) async fn dispatch_once(&self, db: &hq_db::Database) -> Result<usize> {
        let paused = *self.paused_until.lock().expect("push pause lock poisoned");
        if paused.is_some_and(|until| std::time::Instant::now() < until) {
            return Ok(0);
        }
        self.gate.refresh(db, Utc::now());
        let since = Utc::now()
            - chrono::Duration::minutes(PUSH_WINDOW_MINUTES)
            - self.gate.extra_lookback();
        let mut pushed = 0;
        for item in hq_db::value_items::list_unpushed(db, &since)? {
            // Claimed even when unwanted, so it is not looked at again.
            if !self.wants(&item) {
                hq_db::value_items::claim_push(db, &item.id)?;
                continue;
            }
            // Walking away: what waits for the owner waits in the inbox and in the end summary.
            if walk_away_holds(db, &item) {
                hq_db::value_items::claim_push(db, &item.id)?;
                tracing::debug!(id = %item.id, "web push: walking away, left in the inbox");
                continue;
            }
            if skip_permissions_holds(db, &item) {
                hq_db::value_items::claim_push(db, &item.id)?;
                tracing::debug!(id = %item.id, "web push: skip permissions is on, left in the inbox");
                continue;
            }
            let decision = if rings_always(&item) || rings_in_sleep(db, &item) {
                gate::Decision::Send
            } else {
                self.gate.decide(Utc::now(), is_urgent(&item))
            };
            match decision {
                // Left unclaimed: a later pass sends it when quiet hours end.
                gate::Decision::Hold => continue,
                gate::Decision::Fold => {
                    hq_db::value_items::claim_push(db, &item.id)?;
                    tracing::debug!(id = %item.id, "web push: folded or over budget, left in the inbox");
                    continue;
                }
                gate::Decision::Send => {}
            }
            if !hq_db::value_items::claim_push(db, &item.id)? {
                continue;
            }
            // A silenced topic waits in the inbox without a push. Read per item: the owner
            // may silence one between two items of the same pass.
            if hq_db::inbox_prefs::Silenced::load(db)?.covers(&item.source_task) {
                tracing::debug!(id = %item.id, "web push: its topic is silenced, not pushed");
                continue;
            }
            let subs = hq_db::push_subscriptions::list(db)?;
            let outcomes = self.push_item(db, &item, &subs).await;
            let delivered = outcomes.iter().filter(|o| **o == PushOutcome::Sent).count();
            let unreached = outcomes
                .iter()
                .any(|o| matches!(o, PushOutcome::Unreached(_)));
            if delivered == 0 && unreached && is_urgent(&item) {
                hq_db::value_items::release_push(db, &item.id)?;
                *self.paused_until.lock().expect("push pause lock poisoned") =
                    Some(std::time::Instant::now() + UNREACHED_PAUSE);
                tracing::warn!(id = %item.id, "web push: no push service answered, tried again soon");
                continue;
            }
            tracing::debug!(id = %item.id, delivered, "web push: pushed an inbox item");
            pushed += 1;
        }
        Ok(pushed)
    }

    /// Pushes one item to each subscription that receives its kind, with or without its first
    /// line as each chose. Returns what came of each.
    async fn push_item(
        &self,
        db: &hq_db::Database,
        item: &ValueItem,
        subs: &[hq_db::push_subscriptions::PushSubscription],
    ) -> Vec<PushOutcome> {
        let kind = PushKind::of(item);
        let urgent = kind == PushKind::Needs;
        let who = helper_name(db, item);
        let plain = payload(item, who.as_deref(), false);
        let detailed = payload(item, who.as_deref(), true);
        let sends = subs.iter().filter(|s| s.receives(kind.name())).map(|sub| {
            let body = if sub.details { &detailed } else { &plain };
            self.send(db, sub, body, urgent)
        });
        futures::future::join_all(sends).await
    }

    /// Tells every browser that wants it that HQ replied (or needs the owner), once. The words
    /// are fixed: no browser, old service worker or push service receives the reply's text.
    /// Quiet hours drop it: the reply is in the chat, and a night's worth of "HQ replied" at
    /// seven in the morning says nothing the chat does not.
    pub(crate) async fn push_reply(
        &self,
        db: &hq_db::Database,
        count: usize,
        needs: bool,
        topic_id: Option<&str>,
    ) -> Result<usize> {
        self.gate.refresh(db, Utc::now());
        if self.gate.is_quiet(Utc::now()) {
            return Ok(0);
        }
        let kind = if needs {
            PushKind::Needs
        } else {
            PushKind::Updates
        };
        let payload = reply_payload(count, needs, topic_id);
        let opts = Delivery {
            urgent: needs,
            ttl_secs: REPLY_TTL_SECS,
            topic: Some(if needs {
                REPLY_TOPIC_NEEDS
            } else {
                REPLY_TOPIC
            }),
        };
        let subs = hq_db::push_subscriptions::list(db)?;
        let sends = subs
            .iter()
            .filter(|s| s.receives(kind.name()))
            .map(|sub| self.send_with(db, sub, &payload, opts));
        let outcomes = futures::future::join_all(sends).await;
        Ok(outcomes.iter().filter(|o| **o == PushOutcome::Sent).count())
    }

    /// Posts each item still waiting, of the kinds a subscription just gained, to that
    /// subscription once. The service worker tags them by item id and folds past the newest few.
    pub(crate) async fn replay(
        &self,
        db: &hq_db::Database,
        endpoint: &str,
        gained: &[PushKind],
    ) -> Result<usize> {
        let Some(sub) = hq_db::push_subscriptions::get(db, endpoint)? else {
            return Ok(0);
        };
        let mut waiting = Vec::new();
        for state in [
            ValueState::Pending,
            ValueState::Routed,
            ValueState::Delivered,
        ] {
            waiting.extend(hq_db::value_items::list_by_state(db, state)?);
        }
        let now = Utc::now();
        let quiet = hq_db::inbox_prefs::Silenced::load(db)?;
        waiting.retain(|i| {
            let live = i.expires_at.is_none_or(|at| at > now);
            live && self.wants(i)
                && !quiet.covers(&i.source_task)
                && gained.contains(&PushKind::of(i))
        });
        waiting.sort_by_key(|i| i.created_at);
        let skip = waiting.len().saturating_sub(REPLAY_MAX);
        let mut sent = 0;
        for item in waiting.iter().skip(skip) {
            // A push service that refuses one stops the replay: five failures in a row would
            // drop the subscription, and a gone one has nothing left to post to.
            let outcomes = self.push_item(db, item, std::slice::from_ref(&sub)).await;
            if !outcomes.contains(&PushOutcome::Sent) {
                break;
            }
            sent += 1;
        }
        Ok(sent)
    }
}

/// Whether the owner is walking away and this is something HQ asks of them (an approval, a
/// question). Those do not ping: they queue in the inbox for the end summary
/// (`hq_core::walk_away`). A `notify_owner` message, a reminder, a CI watch and a sign-in still
/// ring, since only HQ's own judgement that something truly needs them sends those.
pub(crate) fn walk_away_holds(db: &hq_db::Database, item: &ValueItem) -> bool {
    PushKind::of(item) == PushKind::Needs
        && !walk_away_rings(item.source_task.as_str())
        && hq_db::charters::walking_away(db, Utc::now().timestamp())
}

/// While skip permissions is on, an approval HQ held (money, a message to somebody) waits in Needs
/// you and in the one line at the end of the reply, with no push of its own. A question HQ really
/// has still rings.
pub(crate) fn skip_permissions_holds(db: &hq_db::Database, item: &ValueItem) -> bool {
    item.source_task == hq_db::owner_approvals::SOURCE
        && hq_db::skip_permissions::is_on(db, Utc::now().timestamp())
}

/// The sources that ring while walking away.
pub(crate) fn walk_away_rings(source: &str) -> bool {
    source == hq_tools::notify::NOTIFY_SOURCE
        || source == crate::device_auth::DEVICE_SIGN_IN_SOURCE
        || source == hq_core::types::DUE_REMINDER_SOURCE
        || source == hq_core::types::REMINDER_SOURCE
        || source == hq_core::types::PR_WATCH_SOURCE
        || source == hq_core::types::WATCHER_SOURCE
        || source == hq_core::types::MEET_NOTES_SOURCE
}

/// Approvals, `notify_owner` messages and due reminders: never held by the budget or the hourly fold.
fn is_urgent(item: &ValueItem) -> bool {
    PushKind::of(item) == PushKind::Needs
        || ALWAYS_PUSHED_SOURCES.contains(&item.source_task.as_str())
        // One a day, and it is the point of the brief: never folded into an earlier push.
        || item.source_task == hq_core::briefs::NOTICE_SOURCE
}

/// Whether the owner's quiet hours are in force at `now`: their own answer on the Notifications
/// card when there is one, else the config file's window (`configured`). The same window the push
/// gate holds pushes by, for a reader that has no gate (the phone's list of what to post).
pub(crate) fn in_quiet_hours(
    db: &hq_db::Database,
    configured: Option<&str>,
    now: chrono::DateTime<Utc>,
) -> bool {
    let gate = gate::Gate::new(configured, 0);
    gate.refresh(db, now);
    gate.is_quiet(now)
}

/// A reminder rings at the time the owner chose, quiet hours or not: the follow-ups of a nudge are
/// already planned outside them (`reminders.quiet_hours`), and a time someone set is the point.
fn rings_always(item: &ValueItem) -> bool {
    matches!(
        item.source_task.as_str(),
        hq_core::types::DUE_REMINDER_SOURCE | hq_core::types::REMINDER_SOURCE
    )
}

/// A question that is urgent and sensitive (it names money, access, deletion or publishing, and
/// the model said `urgency: now`) may buzz once during quiet hours. It is the only way a push gets
/// through them; the pulse's repeats never do (`pulse::asks`).
pub(crate) fn rings_in_sleep(db: &hq_db::Database, item: &ValueItem) -> bool {
    if item.source_task != "owner-ask" {
        return false;
    }
    hq_db::owner_asks::get_by_item(db, &item.id)
        .ok()
        .flatten()
        .is_some_and(|ask| {
            ask.urgency == hq_core::ask::Urgency::Now.as_str()
                && hq_core::ask::Risk::parse(&ask.risk).is_some_and(|r| r >= hq_core::ask::Risk::R2)
        })
}

/// Which notification switch an item belongs to (`push_subscriptions.kinds`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PushKind {
    Needs,
    Updates,
}

impl PushKind {
    pub(crate) fn of(item: &ValueItem) -> Self {
        let needs = matches!(item.kind, ValueKind::ActionNeeded | ValueKind::Proposal)
            || item.source_task == crate::device_auth::DEVICE_SIGN_IN_SOURCE;
        if needs { Self::Needs } else { Self::Updates }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Needs => hq_db::push_subscriptions::KIND_NEEDS,
            Self::Updates => hq_db::push_subscriptions::KIND_UPDATES,
        }
    }
}

/// Every task source shares this prefix (`hq_tools::tasks::json`).
const TASK_SOURCE_PREFIX: &str = "task_";
/// The supervisor's dedup keys name the session: a blocked one, and one stuck at a prompt.
const BLOCKED_KEY_PREFIX: &str = "session-blocked-";
const STUCK_KEY_PREFIX: &str = "session-dismiss-cap-";
const FILE_BODY: &str = "Open HQ to get it.";
const NEEDS_BODY: &str = "Open HQ to see what it wants to do.";
/// A push with details on carries at most this much of the item's first line.
const DETAIL_CHARS: usize = 120;

/// The helper an item is about, by its display name, when it names a harness session.
fn helper_name(db: &hq_db::Database, item: &ValueItem) -> Option<String> {
    let from_alert = hq_db::dialog_alerts::get(db, &item.id)
        .ok()
        .flatten()
        .map(|a| a.session_id);
    let from_key = || {
        let key = item.dedup_key.as_deref()?;
        let rest = key
            .strip_prefix(BLOCKED_KEY_PREFIX)
            .and_then(|r| r.rsplit_once('-').map(|(id, _seq)| id))
            .or_else(|| key.strip_prefix(STUCK_KEY_PREFIX))?;
        Some(rest.to_string())
    };
    let session = from_alert.or_else(from_key)?;
    let row = db
        .with_conn(|c| hq_db::harness_sessions_registry::get(c, &session))
        .ok()
        .flatten()?;
    Some(harness_display_name(&row.harness))
}

/// The name people know a harness by, matching the web app's `AGENT_NAMES`.
fn harness_display_name(harness: &str) -> String {
    let known = match harness {
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        "cursor" => "Cursor",
        "pi" => "Pi",
        "opencode" => "OpenCode",
        "kimi" => "Kimi",
        "qwen" => "Qwen",
        "antigravity" => "Antigravity",
        "github-copilot" | "copilot" | "copilot-lean" => "GitHub Copilot",
        "hermes" => "Hermes",
        "openclaw" => "OpenClaw",
        _ => return "A helper".into(),
    };
    known.into()
}

/// The words a push shows, built here so no client ever receives an item's content
/// (`docs/plans/ux-run/web/wave-0/01-live-bugs.md`). `who` is the helper's display name, if any.
fn words(item: &ValueItem, who: Option<&str>, details: bool) -> (String, String) {
    let stuck = item
        .dedup_key
        .as_deref()
        .is_some_and(|k| k.starts_with(STUCK_KEY_PREFIX));
    let (title, body) = if item.source_task == crate::device_auth::DEVICE_SIGN_IN_SOURCE {
        ("A new sign-in to your HQ".to_string(), "Open HQ to see it.")
    } else if hides_content(item) {
        // A file's name and the item's headline can say what the file is about (a client, a
        // figure), so a push says only that one is ready. The file itself is fetched in the app.
        // A reminder is the exception: its title is the owner's own words, pushed already.
        ("A file is ready".to_string(), FILE_BODY)
    } else if stuck {
        ("A helper is stuck".to_string(), "Open HQ to see which one.")
    } else if is_helper_access(item) {
        // The path or host a helper asked for stays in HQ.
        (
            "Helpers need access".to_string(),
            "Open HQ to see what they asked for.",
        )
    } else if PushKind::of(item) == PushKind::Updates {
        // An update's title is the sender's own headline; its body stays in HQ.
        (clip(&item.title, TITLE_CHARS), "")
    } else if item.source_task.starts_with(TASK_SOURCE_PREFIX) {
        ("A task needs your OK".to_string(), NEEDS_BODY)
    } else {
        (format!("{} needs your OK", who.unwrap_or("HQ")), NEEDS_BODY)
    };
    let first_line = item.body.lines().map(str::trim).find(|l| !l.is_empty());
    let body = match first_line {
        Some(line) if details && !hides_content(item) => clip(line, DETAIL_CHARS),
        _ => body.to_string(),
    };
    (title, body)
}

/// The JSON the service worker turns into a notification: words, a page to open and a tag.
/// Never actions, tokens or the item's id, so a push cannot answer anything.
pub(crate) fn payload(item: &ValueItem, who: Option<&str>, details: bool) -> Vec<u8> {
    let (title, body) = words(item, who, details);
    let tag = if is_helper_access(item) {
        HELPER_ACCESS_TAG.to_string()
    } else {
        format!("hq-inbox-{}", item.id)
    };
    let body = serde_json::json!({
        "title": title,
        "body": body,
        "kind": PushKind::of(item).name(),
        "url": open_path(item),
        "tag": tag,
    });
    serde_json::to_vec(&body).unwrap_or_default()
}

/// A file item's push says only that a file is ready, so its first line never goes in either.
fn hides_content(item: &ValueItem) -> bool {
    item.artifact_path.is_some() && item.source_task != hq_core::types::REMINDER_SOURCE
}

/// The page a tap opens. An item with a file opens its own inbox page, never the file's address:
/// a browser navigating to `/api/vault-asset` sends no bearer token and gets a 401, so the app
/// fetches the file itself, signed in, from the item.
fn open_path(item: &ValueItem) -> String {
    if item.artifact_path.is_some() {
        return format!("/inbox/val_{}", item.id);
    }
    item.link
        .as_deref()
        .filter(|l| is_app_path(l))
        .unwrap_or(DEFAULT_LINK)
        .to_string()
}

/// Tag and topic of a reply notice: one on the lock screen and one at the push service, so the
/// newest replaces the last.
pub(crate) const REPLY_TAG: &str = "hq-chat-reply";
const REPLY_TAG_NEEDS: &str = "hq-chat-needs";
const REPLY_TOPIC: &str = "hq-reply";
const REPLY_TOPIC_NEEDS: &str = "hq-reply-needs";

/// The push for `count` replies HQ gave while the owner was not looking. Fixed words.
pub(crate) fn reply_payload(count: usize, needs: bool, topic_id: Option<&str>) -> Vec<u8> {
    let (title, body, tag, kind) = if needs {
        (
            "HQ needs you",
            "Open HQ to see what it asks.",
            REPLY_TAG_NEEDS,
            PushKind::Needs,
        )
    } else {
        (
            "HQ replied",
            "Open HQ to read it.",
            REPLY_TAG,
            PushKind::Updates,
        )
    };
    let title = if count > 1 {
        format!("{title} ({count})")
    } else {
        title.to_string()
    };
    let body = serde_json::json!({
        "title": title,
        "body": body,
        "kind": kind.name(),
        "url": topic_id.map_or_else(|| "/chat".to_string(), |id| format!("/topics/{id}")),
        "tag": tag,
    });
    serde_json::to_vec(&body).unwrap_or_default()
}

/// A path on this web app, never another origin.
pub(crate) fn is_app_path(link: &str) -> bool {
    link.starts_with('/') && !link.starts_with("//") && !link.contains('\\')
}

fn clip(s: &str, max: usize) -> String {
    hq_core::text::truncate_chars_ellipsis(s.trim(), max)
}

/// The endpoint's host, for logs: the path is a per-device secret.
fn host_of(endpoint: &str) -> String {
    reqwest::Url::parse(endpoint)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default()
}

/// Starts the dispatcher loop when push is on.
pub(crate) fn spawn_dispatcher(state: Arc<WsState>) {
    let Some(push) = state.web_push.clone() else {
        return;
    };
    tokio::spawn(async move {
        let mut changes = state.db.changes();
        loop {
            if let Err(e) = push.dispatch_once(&state.db).await {
                tracing::warn!("web push: dispatch failed: {e:#}");
            }
            // An item left unpushed (held until quiet hours end) is looked at again soon; with
            // none, sleep until the inbox changes. It used to look every 3 s.
            let held = hq_db::value_items::list_unpushed(
                &state.db,
                &(Utc::now() - chrono::Duration::minutes(PUSH_WINDOW_MINUTES)),
            )
            .map(|items| !items.is_empty())
            .unwrap_or(true);
            let wait = if held {
                HELD_RECHECK
            } else {
                hq_db::changes::IDLE_FALLBACK
            };
            changes.wait(wait).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, body::Bytes, http::HeaderMap, routing::post};
    use ring::agreement;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Received {
        requests: Mutex<Vec<(String, HeaderMap, Bytes)>>,
    }

    /// A stand-in push service on loopback: `/ok/*` takes a push, `/gone/*` answers 410,
    /// `/down/*` answers 500.
    async fn mock_push_service() -> (String, Arc<Received>) {
        let received = Arc::new(Received::default());
        let r = received.clone();
        let app = Router::new().route(
            "/{kind}/{id}",
            post(
                move |axum::extract::Path((kind, id)): axum::extract::Path<(String, String)>,
                      headers: HeaderMap,
                      body: Bytes| {
                    let r = r.clone();
                    async move {
                        r.requests
                            .lock()
                            .unwrap()
                            .push((format!("{kind}/{id}"), headers, body));
                        match kind.as_str() {
                            "ok" => axum::http::StatusCode::CREATED,
                            "gone" => axum::http::StatusCode::GONE,
                            _ => axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                        }
                    }
                },
            ),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        (format!("http://{addr}"), received)
    }

    fn browser_keys() -> (String, String) {
        let rng = ring::rand::SystemRandom::new();
        let key = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
        let public = key.compute_public_key().unwrap();
        (B64.encode(public.as_ref()), B64.encode([9u8; 16]))
    }

    #[test]
    fn helper_chatter_is_never_pushed_even_with_push_all() {
        let dir = tempfile::tempdir().unwrap();
        let wp = push(dir.path(), true);
        let chatter = ValueItem::new("harness-sessions", ValueKind::Fyi, "turn done", "b");
        assert!(!wp.wants(&chatter));
        let ask = ValueItem::new(
            "harness-sessions",
            ValueKind::ActionNeeded,
            "needs you",
            "b",
        );
        assert!(
            !wp.wants(&ask),
            "a helper's request its fleet answers is not pushed, even with push_all"
        );
        assert!(
            wp.wants(&ask.owner_only(true)),
            "a helper's request only the owner can decide is"
        );
    }

    #[test]
    fn only_what_needs_the_owner_alerts() {
        let alerts = |source: &str, owner_only, key: Option<&str>| {
            alerts_owner(source, owner_only, true, key, false)
        };
        // Helpers: the fleet answers first (`owner_only` is set only for what it cannot).
        assert!(!alerts(
            "session-supervisor",
            false,
            Some("session-blocked-hs-1-2")
        ));
        assert!(alerts(
            "session-supervisor",
            true,
            Some("session-blocked-hs-1-2")
        ));
        // HQ's own and a task's approvals.
        assert!(alerts("owner-approval", false, None));
        // Starting, resuming or handing work to a helper waits in Needs you without a buzz, however
        // the card is bound; an approval for anything else from the same chat still rings.
        for tool in HELPER_START_TOOLS {
            let key = format!("owner-approval:web:main:{tool}:0123abcd");
            assert!(!alerts("owner-approval", true, Some(&key)), "{tool}");
        }
        assert!(alerts(
            "owner-approval",
            true,
            Some("owner-approval:web:main:host_run:0123abcd")
        ));
        assert!(alerts(
            "owner-approval",
            true,
            Some("owner-approval:web:main:pr_merge:0123abcd")
        ));
        assert!(alerts("task_ready_for_review", false, None));
        // A dismiss-only notice asks for no decision.
        assert!(!alerts("disk-watchdog", false, Some("disk-watchdog-root")));
        // A skill change waiting for a yes never buzzes, with push_all too.
        assert!(!alerts(
            "skill_hold",
            false,
            Some("skill-hold:sheets:0123456789ab")
        ));
        assert!(!alerts_owner("skill_hold", false, true, None, true));
        // Updates: only what the owner's own agents sent, reminders and sign-ins, unless push_all.
        let update = |source: &str, push_all| alerts_owner(source, false, false, None, push_all);
        assert!(update(hq_tools::notify::NOTIFY_SOURCE, false));
        assert!(update(hq_core::types::REMINDER_SOURCE, false));
        // A CI watch the owner asked for rings when it settles.
        assert!(update(hq_core::types::PR_WATCH_SOURCE, false));
        // Tips, digests and upkeep notes wait in the Inbox, unless push_all asks for everything.
        assert!(!update("daily_brief", false));
        assert!(!update("backup_digest", false));
        assert!(update("daily_brief", true));
        // The morning brief's one notice rings on its own; the brief card it points at does not.
        assert!(update(hq_core::briefs::NOTICE_SOURCE, false));
        assert!(!update(hq_core::briefs::BRIEF_SOURCE, false));
        // A helper's notify_owner is the helpers' own traffic, whatever push_all says.
        assert!(!update(hq_tools::notify::HELPER_NOTIFY_SOURCE, false));
        assert!(!update(hq_tools::notify::HELPER_NOTIFY_SOURCE, true));
    }

    fn push(dir: &Path, push_all: bool) -> WebPush {
        let cfg = WebPushConfig {
            enabled: true,
            push_all,
            ..Default::default()
        };
        WebPush::new(dir, &cfg, &[]).unwrap()
    }

    /// An empty push to every subscription; how many took it.
    async fn broadcast(push: &WebPush, db: &hq_db::Database) -> usize {
        let subs = hq_db::push_subscriptions::list(db).unwrap();
        let sends = subs.iter().map(|sub| push.send(db, sub, b"{}", false));
        let outcomes = futures::future::join_all(sends).await;
        outcomes.iter().filter(|o| **o == PushOutcome::Sent).count()
    }

    fn subscribe(db: &hq_db::Database, endpoint: &str) {
        let (p256dh, auth) = browser_keys();
        hq_db::push_subscriptions::upsert(db, endpoint, &p256dh, &auth, None, None).unwrap();
    }

    #[tokio::test]
    async fn pushes_agent_items_once_and_skips_plain_notices() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, received) = mock_push_service().await;
        subscribe(&db, &format!("{base}/ok/a"));
        let push = push(dir.path(), false);

        let agent = ValueItem::new(
            hq_tools::notify::NOTIFY_SOURCE,
            ValueKind::Fyi,
            "Deploy finished",
            "v1.2 is live",
        )
        .with_link("/tasks");
        let notice = ValueItem::new("task_stale_pass", ValueKind::Fyi, "Stale tasks", "3");
        let approval = ValueItem::new("self-update", ValueKind::ActionNeeded, "Approve", "b");
        for item in [&agent, &notice, &approval] {
            hq_db::value_items::emit(&db, item).unwrap();
        }

        assert_eq!(push.dispatch_once(&db).await.unwrap(), 2);
        assert_eq!(push.dispatch_once(&db).await.unwrap(), 0, "nothing twice");

        let reqs = received.requests.lock().unwrap();
        assert_eq!(reqs.len(), 2);
        let (_, headers, body) = &reqs[0];
        assert_eq!(headers["content-encoding"], "aes128gcm");
        assert_eq!(headers["ttl"], PUSH_TTL_SECS.to_string());
        assert_eq!(headers["urgency"], "normal");
        assert!(
            headers["authorization"]
                .to_str()
                .unwrap()
                .starts_with("vapid t=")
        );
        assert_eq!(&body[16..20], &4096u32.to_be_bytes(), "an aes128gcm body");
        assert_eq!(reqs[1].1["urgency"], "high", "an approval is urgent");
        drop(reqs);
        assert!(
            hq_db::push_subscriptions::list(&db).unwrap()[0]
                .last_ok_at
                .is_some()
        );
    }

    #[tokio::test]
    async fn push_all_pushes_every_new_item() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, received) = mock_push_service().await;
        subscribe(&db, &format!("{base}/ok/a"));
        let item = ValueItem::new("task_briefing", ValueKind::Fyi, "While you were away", "3");
        hq_db::value_items::emit(&db, &item).unwrap();
        assert_eq!(push(dir.path(), true).dispatch_once(&db).await.unwrap(), 1);
        assert_eq!(received.requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_due_reminder_is_pushed_without_push_all() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, received) = mock_push_service().await;
        subscribe(&db, &format!("{base}/ok/a"));
        let item = ValueItem::new(
            hq_core::types::DUE_REMINDER_SOURCE,
            ValueKind::Fyi,
            "Due today: pay rent",
            "INB-1",
        );
        hq_db::value_items::emit(&db, &item).unwrap();
        assert_eq!(push(dir.path(), false).dispatch_once(&db).await.unwrap(), 1);
        assert_eq!(received.requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn a_reminder_the_owner_set_is_pushed_without_push_all() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, received) = mock_push_service().await;
        subscribe(&db, &format!("{base}/ok/a"));
        let item = ValueItem::new(
            hq_core::types::REMINDER_SOURCE,
            ValueKind::Fyi,
            "Call Moses",
            "Due 4:00 pm today.",
        );
        assert!(
            is_urgent(&item),
            "a reminder is never held by the hourly fold"
        );
        hq_db::value_items::emit(&db, &item).unwrap();
        assert_eq!(push(dir.path(), false).dispatch_once(&db).await.unwrap(), 1);
        assert_eq!(received.requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn the_morning_notice_is_pushed_as_counts_and_the_brief_itself_never_is() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, received) = mock_push_service().await;
        subscribe(&db, &format!("{base}/ok/a"));
        let brief = ValueItem::new(
            hq_core::briefs::BRIEF_SOURCE,
            ValueKind::Fyi,
            "Morning",
            "2 need you",
        );
        let notice = ValueItem::new(
            hq_core::briefs::NOTICE_SOURCE,
            ValueKind::Fyi,
            "Morning: 2 decisions, 1 helper failed",
            "",
        )
        .with_dedup_key("brief-notice-2030-01-02");
        assert!(
            is_urgent(&notice),
            "one a day: never folded into an earlier push"
        );
        hq_db::value_items::emit(&db, &brief).unwrap();
        hq_db::value_items::emit(&db, &notice).unwrap();
        // Only the notice goes, even with push_all on.
        assert_eq!(push(dir.path(), true).dispatch_once(&db).await.unwrap(), 1);
        assert_eq!(received.requests.lock().unwrap().len(), 1);
        let said = parsed(&notice, None, true);
        assert_eq!(said["title"], "Morning: 2 decisions, 1 helper failed");
        assert_eq!(said["body"], "");
        assert_eq!(said["kind"], "updates");
        assert_eq!(said["url"], "/inbox");
    }

    #[tokio::test]
    async fn adoption_data_is_never_pushed_even_with_push_all() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, received) = mock_push_service().await;
        subscribe(&db, &format!("{base}/ok/a"));
        let item = ValueItem::new(
            hq_core::types::ADOPTION_DIGEST_SOURCE,
            ValueKind::ActionNeeded,
            "How HQ was used this week",
            "private",
        );
        hq_db::value_items::emit(&db, &item).unwrap();
        assert_eq!(push(dir.path(), true).dispatch_once(&db).await.unwrap(), 0);
        assert!(received.requests.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_silenced_topic_is_not_pushed_and_hq_s_own_request_still_is() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, received) = mock_push_service().await;
        subscribe(&db, &format!("{base}/ok/a"));
        assert!(hq_db::inbox_prefs::silence(&db, hq_db::inbox_prefs::ALL, None).unwrap());
        let helper = ValueItem::new(
            "session-supervisor",
            ValueKind::ActionNeeded,
            "Helper 'x' is waiting for you",
            "b",
        );
        let ask = ValueItem::new(
            "owner-approval",
            ValueKind::ActionNeeded,
            "HQ wants to run web_fetch",
            "b",
        );
        hq_db::value_items::emit(&db, &helper).unwrap();
        hq_db::value_items::emit(&db, &ask).unwrap();
        assert_eq!(push(dir.path(), false).dispatch_once(&db).await.unwrap(), 1);
        assert_eq!(received.requests.lock().unwrap().len(), 1);
        // Turning the topic back on does not push what arrived while it was silent.
        hq_db::inbox_prefs::unsilence(&db, hq_db::inbox_prefs::ALL).unwrap();
        assert_eq!(push(dir.path(), false).dispatch_once(&db).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn a_gone_subscription_is_removed_and_a_failing_one_dropped_after_five() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, _) = mock_push_service().await;
        let gone = format!("{base}/gone/a");
        let down = format!("{base}/down/b");
        subscribe(&db, &gone);
        subscribe(&db, &down);
        let push = push(dir.path(), false);

        assert_eq!(broadcast(&push, &db).await, 0);
        let left = hq_db::push_subscriptions::list(&db).unwrap();
        assert_eq!(left.len(), 1, "the 410 subscription is gone");
        assert_eq!(left[0].endpoint, down);
        assert_eq!(left[0].failures, 1);

        for _ in 1..MAX_FAILURES {
            broadcast(&push, &db).await;
        }
        assert!(hq_db::push_subscriptions::list(&db).unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_notice_nobody_could_be_reached_for_is_sent_when_the_network_is_back() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        // A port nothing listens on: the connection is refused, as with no network.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = closed.local_addr().unwrap();
        drop(closed);
        subscribe(&db, &format!("http://{addr}/ok/a"));
        let push = push(dir.path(), false);
        let item = ValueItem::new(hq_tools::notify::NOTIFY_SOURCE, ValueKind::Fyi, "Done", "b");
        hq_db::value_items::emit(&db, &item).unwrap();
        let since = Utc::now() - chrono::Duration::minutes(5);
        let waiting = || {
            hq_db::value_items::list_unpushed(&db, &since)
                .unwrap()
                .len()
        };
        let rested = || *push.paused_until.lock().unwrap() = None;

        for _ in 0..=MAX_FAILURES {
            assert_eq!(push.dispatch_once(&db).await.unwrap(), 0);
            assert_eq!(waiting(), 1, "it waits for a later pass");
            rested();
        }
        let subs = hq_db::push_subscriptions::list(&db).unwrap();
        assert_eq!(subs[0].failures, 0, "a dropped network is not its fault");

        let (base, received) = mock_push_service().await;
        subscribe(&db, &format!("{base}/ok/b"));
        assert_eq!(push.dispatch_once(&db).await.unwrap(), 1);
        assert_eq!(waiting(), 0);
        assert_eq!(push.dispatch_once(&db).await.unwrap(), 0, "nothing twice");
        assert_eq!(received.requests.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn an_unreached_push_service_is_left_alone_for_a_while() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, received) = mock_push_service().await;
        subscribe(&db, &format!("{base}/ok/a"));
        let push = push(dir.path(), false);
        *push.paused_until.lock().unwrap() = Some(std::time::Instant::now() + UNREACHED_PAUSE);
        let item = ValueItem::new(hq_tools::notify::NOTIFY_SOURCE, ValueKind::Fyi, "Done", "b");
        hq_db::value_items::emit(&db, &item).unwrap();
        assert_eq!(push.dispatch_once(&db).await.unwrap(), 0);
        assert!(received.requests.lock().unwrap().is_empty());
    }

    fn parsed(item: &ValueItem, who: Option<&str>, details: bool) -> serde_json::Value {
        let raw = payload(item, who, details);
        assert!(raw.len() < encrypt::MAX_PLAINTEXT);
        serde_json::from_slice(&raw).unwrap()
    }

    #[test]
    fn requests_from_a_team_of_helpers_share_one_notification_slot() {
        let ask = |source: &str, title: &str| {
            ValueItem::new(source, ValueKind::ActionNeeded, title, "body")
                .with_dedup_key("sandbox-grant:abc".to_string())
        };
        let a = parsed(&ask("sandbox-grants", "Allow x?"), None, false);
        let b = parsed(&ask("session-folders", "Allow y?"), None, false);
        assert_eq!(a["tag"], HELPER_ACCESS_TAG);
        assert_eq!(a["tag"], b["tag"], "one slot, the newest replaces the last");
        assert_eq!(a["title"], "Helpers need access");
        assert!(!a.to_string().contains("Allow x"), "the ask stays in HQ");
        // Anything else keeps a tag of its own.
        let other = parsed(&ask("owner-approval", "Run it?"), None, false);
        assert_ne!(other["tag"], HELPER_ACCESS_TAG);
    }

    #[test]
    fn payload_keeps_links_on_the_app() {
        let mut item = ValueItem::new("agent_notify", ValueKind::Fyi, "x".repeat(200), "y");
        item.link = Some("https://example.com".into());
        let v = parsed(&item, None, false);
        assert_eq!(v["title"].as_str().unwrap().chars().count(), TITLE_CHARS);
        assert_eq!(v["url"], DEFAULT_LINK);
        assert_eq!(
            DEFAULT_LINK, "/inbox",
            "HQ writes the new link forms (web wave 2, rule 5)"
        );
        item.link = Some("/chat?thread=t1".into());
        assert_eq!(parsed(&item, None, false)["url"], "/chat?thread=t1");
    }

    #[test]
    fn a_push_for_a_file_names_neither_the_file_nor_the_headline() {
        let item = ValueItem::new(
            "agent_notify",
            ValueKind::Fyi,
            "Acme Ltd payroll for November",
            "Totals inside.\nSecond line.",
        )
        .with_link("/tasks")
        .with_file("Exports/2026-12/Acme-payroll.xlsx");
        for details in [false, true] {
            let v = parsed(&item, None, details);
            let text = v.to_string();
            assert_eq!(v["title"], "A file is ready");
            assert_eq!(v["body"], FILE_BODY);
            assert!(!text.contains("Acme"), "{text}");
            assert!(!text.contains("xlsx"), "{text}");
            assert!(!text.contains("Exports"), "{text}");
            assert!(!text.contains("vault-asset"), "{text}");
            // It opens the item inside the app, where the owner is signed in.
            assert_eq!(v["url"], format!("/inbox/val_{}", item.id));
        }
    }

    #[test]
    fn a_reminder_with_a_file_keeps_its_own_words_and_opens_the_inbox_item() {
        let item = ValueItem::new(
            hq_core::types::REMINDER_SOURCE,
            ValueKind::Fyi,
            "Send the payroll report",
            "Due 4:00 pm today.",
        )
        .with_file("Exports/2026-12/Acme-payroll.xlsx");
        let v = parsed(&item, None, false);
        let text = v.to_string();
        assert_ne!(v["title"], "A file is ready");
        assert!(!text.contains("xlsx"), "{text}");
        assert!(!text.contains("Exports"), "{text}");
        assert_eq!(v["url"], format!("/inbox/val_{}", item.id));
    }

    fn blocked_item() -> ValueItem {
        ValueItem::new(
            "session-supervisor",
            ValueKind::ActionNeeded,
            "Helper 'copilot' is waiting for you",
            "Session hs-1 on laptop is blocked on a prompt or approval:\nrm -rf /tmp/x",
        )
        .with_dedup_key("session-blocked-hs-1-7")
        // Only a block the owner must decide is pushed.
        .owner_only(true)
    }

    #[test]
    fn a_blocked_sessions_push_names_the_helper_and_carries_no_command_or_answer() {
        let item = blocked_item();
        let raw = payload(&item, Some("Claude Code"), false);
        assert!(!String::from_utf8_lossy(&raw).contains("rm -rf"));
        let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(v["title"], "Claude Code needs your OK");
        assert_eq!(v["body"], "Open HQ to see what it wants to do.");
        for retired in ["actions", "tokens", "item"] {
            assert!(v.get(retired).is_none(), "no {retired} in a push");
        }
        assert_eq!(parsed(&item, None, false)["title"], "HQ needs your OK");
    }

    #[test]
    fn details_show_the_first_line_never_the_command() {
        let v = parsed(&blocked_item(), Some("Codex"), true);
        assert_eq!(v["title"], "Codex needs your OK");
        assert_eq!(
            v["body"],
            "Session hs-1 on laptop is blocked on a prompt or approval:"
        );
    }

    #[test]
    fn a_notify_owner_push_is_its_title_only() {
        let item = ValueItem::new(
            hq_tools::notify::NOTIFY_SOURCE,
            ValueKind::Fyi,
            "Payment",
            "Your card ending in the secret-tail was charged",
        );
        let raw = payload(&item, None, false);
        // A word no generated id can contain: the push tag holds a random id, and a run of
        // digits such as a card number turns up in one now and then.
        assert!(!String::from_utf8_lossy(&raw).contains("secret-tail"));
        let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        assert_eq!(v["title"], "Payment");
        assert_eq!(v["body"], "");
        assert_eq!(v["kind"], "updates");
    }

    #[test]
    fn task_stuck_and_sign_in_pushes_use_fixed_words() {
        let task = ValueItem::new(
            "task_ready_for_review",
            ValueKind::ActionNeeded,
            "T-1: Pay rent",
            "Pay the rent by Friday",
        );
        let raw = payload(&task, None, false);
        assert!(!String::from_utf8_lossy(&raw).contains("Pay rent"));
        assert_eq!(parsed(&task, None, false)["title"], "A task needs your OK");

        let stuck = ValueItem::new(
            "session-supervisor",
            ValueKind::ActionNeeded,
            "Helper 'x' keeps showing a prompt",
            "Session hs-2 on laptop",
        )
        .with_dedup_key("session-dismiss-cap-hs-2");
        let v = parsed(&stuck, Some("Codex"), false);
        assert_eq!(v["title"], "A helper is stuck");
        assert_eq!(v["body"], "Open HQ to see which one.");

        let sign_in = ValueItem::new(
            crate::device_auth::DEVICE_SIGN_IN_SOURCE,
            ValueKind::Fyi,
            "A new device signed in to HQ",
            "at 10:00 UTC",
        );
        let v = parsed(&sign_in, None, false);
        assert_eq!(v["title"], "A new sign-in to your HQ");
        assert_eq!(v["body"], "Open HQ to see it.");
        assert_eq!(v["kind"], "needs");
    }

    #[test]
    fn a_helpers_name_comes_from_its_session() {
        let db = hq_db::Database::open_memory().unwrap();
        db.with_conn(|c| {
            hq_db::harness_sessions_registry::insert(
                c,
                &hq_db::harness_sessions_registry::NewSession {
                    id: "hs-1",
                    harness: "codex",
                    label: "x",
                    cwd: "/tmp",
                    mission_id: None,
                    placement: hq_db::harness_sessions_registry::Placement {
                        host: "laptop",
                        agent_name: "a",
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
        assert_eq!(helper_name(&db, &blocked_item()).as_deref(), Some("Codex"));
    }

    fn choose(db: &hq_db::Database, endpoint: &str, kinds: &str, details: bool) {
        let (p256dh, auth) = browser_keys();
        let choice = hq_db::push_subscriptions::Choice {
            kinds: Some(kinds),
            details: Some(details),
        };
        hq_db::push_subscriptions::upsert_with(db, endpoint, &p256dh, &auth, None, None, &choice)
            .unwrap();
    }

    #[tokio::test]
    async fn each_subscription_gets_only_its_kinds() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, received) = mock_push_service().await;
        choose(&db, &format!("{base}/ok/updates"), "updates", false);
        choose(&db, &format!("{base}/ok/both"), "needs,updates", false);
        hq_db::value_items::emit(&db, &blocked_item()).unwrap();
        push(dir.path(), false).dispatch_once(&db).await.unwrap();
        let reqs = received.requests.lock().unwrap();
        let to: Vec<&str> = reqs.iter().map(|r| r.0.as_str()).collect();
        assert_eq!(
            to,
            ["ok/both"],
            "a Needs you item skips an updates-only browser"
        );
    }

    #[tokio::test]
    async fn a_kind_turned_back_on_replays_what_still_waits_once() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, received) = mock_push_service().await;
        let endpoint = format!("{base}/ok/a");
        choose(&db, &endpoint, "updates", false);
        hq_db::value_items::emit(&db, &blocked_item()).unwrap();
        let fyi = ValueItem::new(hq_tools::notify::NOTIFY_SOURCE, ValueKind::Fyi, "n", "b");
        hq_db::value_items::emit(&db, &fyi).unwrap();
        let push = push(dir.path(), false);
        push.dispatch_once(&db).await.unwrap();
        assert_eq!(
            received.requests.lock().unwrap().len(),
            1,
            "the update only"
        );

        choose(&db, &endpoint, "needs,updates", false);
        let sent = push
            .replay(&db, &endpoint, &[PushKind::Needs])
            .await
            .unwrap();
        assert_eq!(sent, 1, "the waiting Needs you item, once");
        let mut lapsed = blocked_item().with_dedup_key("session-blocked-hs-9-1");
        lapsed.expires_at = Some(Utc::now() - chrono::Duration::minutes(1));
        hq_db::value_items::emit(&db, &lapsed).unwrap();
        let sent = push
            .replay(&db, &endpoint, &[PushKind::Needs])
            .await
            .unwrap();
        assert_eq!(
            sent, 1,
            "the same waiting item again, not the one that ran out"
        );
        assert_eq!(received.requests.lock().unwrap().len(), 3);
    }

    #[tokio::test]
    async fn a_reply_notice_has_fixed_words_goes_to_its_kind_and_replaces_the_last() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, received) = mock_push_service().await;
        choose(&db, &format!("{base}/ok/updates"), "updates", false);
        choose(&db, &format!("{base}/ok/needs"), "needs", false);
        let push = push(dir.path(), false);

        assert_eq!(push.push_reply(&db, 1, false, None).await.unwrap(), 1);
        {
            let reqs = received.requests.lock().unwrap();
            assert_eq!(reqs.len(), 1);
            assert_eq!(
                reqs[0].0, "ok/updates",
                "a reply goes to the Updates switch"
            );
            assert_eq!(reqs[0].1["topic"], REPLY_TOPIC);
            assert_eq!(reqs[0].1["ttl"], REPLY_TTL_SECS.to_string());
            assert_eq!(reqs[0].1["urgency"], "normal");
        }
        assert_eq!(push.push_reply(&db, 3, true, None).await.unwrap(), 1);
        let reqs = received.requests.lock().unwrap();
        assert_eq!(
            reqs[1].0, "ok/needs",
            "a question goes to the Needs you switch"
        );
        assert_eq!(reqs[1].1["urgency"], "high");
        assert_eq!(reqs[1].1["topic"], REPLY_TOPIC_NEEDS);
    }

    #[test]
    fn a_reply_notice_says_nothing_of_the_reply() {
        let one: serde_json::Value =
            serde_json::from_slice(&reply_payload(1, false, None)).unwrap();
        assert_eq!(one["title"], "HQ replied");
        assert_eq!(one["url"], "/chat");
        assert_eq!(one["tag"], REPLY_TAG);
        assert_eq!(one["kind"], "updates");
        let many: serde_json::Value =
            serde_json::from_slice(&reply_payload(4, true, Some("t1"))).unwrap();
        assert_eq!(many["title"], "HQ needs you (4)");
        assert_eq!(many["url"], "/topics/t1", "a topic's reply opens the topic");
        assert_eq!(many["kind"], "needs");
        assert_ne!(many["tag"], one["tag"], "a need never replaces plain news");
    }

    #[tokio::test]
    async fn quiet_hours_drop_a_reply_notice() {
        let dir = tempfile::TempDir::new().unwrap();
        let db = hq_db::Database::open_memory().unwrap();
        let (base, received) = mock_push_service().await;
        subscribe(&db, &format!("{base}/ok/a"));
        // Around the clock time now: a fixed window always leaves its end minute out, and a run
        // that lands on it is not quiet.
        let hour = chrono::Duration::hours(1);
        let at = |t: chrono::DateTime<Utc>| t.format("%H:%M").to_string();
        let cfg = WebPushConfig {
            enabled: true,
            quiet_hours_utc: Some(format!(
                "{}-{}",
                at(Utc::now() - hour),
                at(Utc::now() + hour)
            )),
            ..Default::default()
        };
        let push = WebPush::new(dir.path(), &cfg, &[]).unwrap();
        assert_eq!(push.push_reply(&db, 1, false, None).await.unwrap(), 0);
        assert!(received.requests.lock().unwrap().is_empty());
    }
}
