//! "HQ replied": the one decision about when a finished reply in the main chat alerts the owner.
//!
//! Every device used to decide alone, from its own screen, for every `turn_end` it heard. That
//! buzzed the phone while the owner read the answer on the laptop, and it buzzed once for each
//! turn HQ ran to drive a helper. One place decides now:
//!
//! * Only a reply to the owner counts: a turn the owner started, or one HQ ended by asking them
//!   something (`needs`). A helper's finished turn, a driver turn that only steered a session, a
//!   sub-agent notice and a guard notice are chat history, never an alert.
//! * Any device that says it is showing the chat (`presence`, a heartbeat while it is) means the
//!   owner is looking: nothing alerts anywhere.
//! * Otherwise the replies of a short window fold into one notice, and notices come at most once a
//!   minute, so a burst of "needs you" from several sessions is one line with a count.
//! * The notice has fixed words and reaches every device the same way: a `reply_notice` frame on
//!   the socket for the phone app and any page that is open, and Web Push for browsers. Both use
//!   one tag, so a browser that gets both shows one.
//!
//! Plan and policy: `docs/WEB_PUSH.md`, "What notifies you".

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;

use crate::WsState;

/// A device's "I am showing the chat" is believed this long. Clients repeat it every
/// 20 seconds while they show the chat, so a closed laptop or a killed app stops counting within a heartbeat or two.
const PRESENCE_TTL: Duration = Duration::from_secs(45);
/// Replies that land within this long of the first one fold into one notice.
const COALESCE: Duration = Duration::from_secs(15);
/// At most one notice in this long; what comes in meanwhile joins the next one.
const MIN_GAP: Duration = Duration::from_secs(60);
/// Devices remembered at once; an owner has a handful.
const MAX_DEVICES: usize = 32;
const MAX_CLIENT_ID: usize = 64;

/// What the listener learned from one `turn_end` frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reply {
    pub(crate) thread_id: Option<String>,
    /// HQ ended by asking the owner something, so this is a need and not news.
    pub(crate) needs: bool,
}

/// Reads a broadcast frame. `Some` only for a turn that ended in a reply meant for the owner:
/// not stopped by them, not waiting on an approval (that has its own item and its own alert), and
/// marked `for_owner` or `needs_owner` by the server that sent it.
pub(crate) fn reply_in(frame: &str) -> Option<Reply> {
    // Every text delta passes through here; the cheap test first.
    if !frame.contains(r#""type":"turn_end""#) {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(frame).ok()?;
    let flag = |key: &str| v.get(key).and_then(|x| x.as_bool()).unwrap_or(false);
    if flag("stopped") || flag("waiting_for_owner") {
        return None;
    }
    let (for_owner, needs) = (flag("for_owner"), flag("needs_owner"));
    if !for_owner && !needs {
        return None;
    }
    Some(Reply {
        thread_id: v
            .get("thread_id")
            .and_then(|t| t.as_str())
            .map(str::to_string),
        needs,
    })
}

/// Whether a reply that HQ wrote while steering a helper asks the owner something. The driver is
/// told to start such a reply with `Needs you:`, and the session notices use the same words.
pub(crate) fn asks_owner(text: &str) -> bool {
    text.trim_start()
        .trim_start_matches('*')
        .trim_start()
        .starts_with("Needs you:")
}

/// Whether a reply HQ wrote on its own proposes choices: it starts with `Needs you:`, or it
/// ends with a `Quick replies:` line (a next step offered as buttons). A proposal nobody sees is
/// the quiet after helpers finish, so it alerts like any other ask. Only the explicit line counts;
/// the yes/no guess `quick_replies::for_reply` makes for a plain question does not.
pub(crate) fn proposes_to_owner(text: &str) -> bool {
    asks_owner(text) || !hq_core::quick_replies::split_trailer(text).1.is_empty()
}

#[derive(Default)]
struct Pending {
    count: usize,
    needs: usize,
    thread_id: Option<String>,
    /// A task is already waiting out the window.
    scheduled: bool,
}

#[derive(Default)]
pub(crate) struct ReplyNotices {
    /// Devices that said they show the chat, with when they last said so.
    looking: Mutex<HashMap<String, Instant>>,
    pending: Mutex<Pending>,
    last_sent: Mutex<Option<Instant>>,
}

impl ReplyNotices {
    /// A device reports whether it is showing the chat right now.
    pub(crate) fn presence(&self, client: &str, looking: bool, now: Instant) {
        let client: String = client.chars().take(MAX_CLIENT_ID).collect();
        if client.is_empty() {
            return;
        }
        let mut map = self.looking.lock().unwrap_or_else(|e| e.into_inner());
        map.retain(|_, at| now.duration_since(*at) < PRESENCE_TTL);
        if !looking {
            map.remove(&client);
        } else if map.contains_key(&client) || map.len() < MAX_DEVICES {
            map.insert(client, now);
        }
    }

    /// Whether any device is showing the chat at `now`.
    pub(crate) fn is_looking(&self, now: Instant) -> bool {
        self.looking
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .any(|at| now.duration_since(*at) < PRESENCE_TTL)
    }

    /// Records a reply. Returns how long to wait before the notice goes out, when this reply
    /// starts a window; `None` when the owner is looking or a window is already open.
    fn note(&self, reply: &Reply, now: Instant) -> Option<Duration> {
        if self.is_looking(now) {
            return None;
        }
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        p.count += 1;
        p.needs += usize::from(reply.needs);
        p.thread_id = reply.thread_id.clone().or(p.thread_id.take());
        if p.scheduled {
            return None;
        }
        p.scheduled = true;
        let since_last = self
            .last_sent
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .map(|at| now.duration_since(at));
        let hold = since_last.map_or(Duration::ZERO, |s| MIN_GAP.saturating_sub(s));
        Some(COALESCE.max(hold))
    }

    /// Takes what the window gathered. `None` when the owner started looking meanwhile: the
    /// replies are in the chat in front of them.
    fn take(&self, now: Instant) -> Option<Notice> {
        let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        let gathered = std::mem::take(&mut *p);
        if self.is_looking(now) || gathered.count == 0 {
            return None;
        }
        *self.last_sent.lock().unwrap_or_else(|e| e.into_inner()) = Some(now);
        Some(Notice {
            count: gathered.count,
            // One question among the replies makes the whole notice a need: it is the line that matters.
            needs: gathered.needs > 0,
            thread_id: gathered.thread_id,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Notice {
    count: usize,
    needs: bool,
    thread_id: Option<String>,
}

/// Starts the listener: it hears every frame the chat sends and folds the replies for the owner
/// into notices. Runs for the life of the server.
pub(crate) fn spawn(state: Arc<WsState>) {
    let mut rx = state.tx.subscribe();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(frame) => {
                    if let Some(reply) = reply_in(&frame) {
                        schedule(&state, &reply);
                    }
                }
                // A burst of text deltas outran this listener; a missed `turn_end` costs one
                // alert, which the chat's unread badge still covers.
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

fn schedule(state: &Arc<WsState>, reply: &Reply) {
    let Some(wait) = state.reply_notices.note(reply, Instant::now()) else {
        return;
    };
    let state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(wait).await;
        if let Some(notice) = state.reply_notices.take(Instant::now()) {
            deliver(&state, notice).await;
        }
    });
}

async fn deliver(state: &Arc<WsState>, notice: Notice) {
    state.broadcast(
        &json!({
            "type": "reply_notice",
            "thread_id": notice.thread_id,
            "count": notice.count,
            "needs": notice.needs,
        })
        .to_string(),
    );
    if let Some(push) = state.web_push.clone() {
        match push.push_reply(&state.db, notice.count, notice.needs).await {
            Ok(n) => tracing::debug!(delivered = n, count = notice.count, "reply notice pushed"),
            Err(e) => tracing::warn!("web push: a reply notice was not sent: {e:#}"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(needs: bool) -> Reply {
        Reply {
            thread_id: Some("main".into()),
            needs,
        }
    }

    #[test]
    fn only_a_reply_for_the_owner_counts() {
        let end = |extra: &str| format!(r#"{{"type":"turn_end","thread_id":"t"{extra}}}"#);
        assert!(!reply_in(&end(r#","for_owner":true"#)).unwrap().needs);
        assert!(reply_in(&end(r#","needs_owner":true"#)).unwrap().needs);
        // A helper's turn, a notice and an old server's bare frame are chat history.
        assert!(reply_in(&end(r#","for_owner":false"#)).is_none());
        assert!(reply_in(&end("")).is_none());
        // The owner stopped it, or it waits on an approval that raises its own alert.
        assert!(reply_in(&end(r#","for_owner":true,"stopped":true"#)).is_none());
        assert!(reply_in(&end(r#","for_owner":true,"waiting_for_owner":true"#)).is_none());
        assert!(reply_in(r#"{"type":"text_delta","for_owner":true}"#).is_none());
        assert!(reply_in("not json, but turn_end").is_none());
    }

    #[test]
    fn a_reply_that_starts_with_needs_you_asks_the_owner() {
        assert!(asks_owner("Needs you: which repo should it use?"));
        assert!(asks_owner(
            "**Needs you: session x is waiting at a prompt.**"
        ));
        assert!(asks_owner("  \n**Needs you:** question"));
        assert!(!asks_owner("Sent to s1: the next step. Continuing."));
        assert!(!asks_owner("It says it needs you: not at the start"));
    }

    #[test]
    fn a_reply_with_a_quick_replies_line_is_a_proposal() {
        assert!(proposes_to_owner(
            "Both PRs are green.\nQuick replies: Start 023 | Review 019 first"
        ));
        assert!(proposes_to_owner("Needs you: pick one"));
        assert!(!proposes_to_owner("Closed s1: done."));
        // A plain question gets the yes/no guess in the app, but that guess is not a need.
        assert!(!proposes_to_owner("Should I restart the host?"));
    }

    #[test]
    fn a_device_showing_the_chat_silences_every_notice_until_it_stops() {
        let n = ReplyNotices::default();
        let t0 = Instant::now();
        n.presence("laptop", true, t0);
        assert!(n.is_looking(t0 + Duration::from_secs(30)));
        assert!(
            n.note(&reply(false), t0 + Duration::from_secs(30))
                .is_none()
        );
        assert!(
            n.take(t0 + Duration::from_secs(30)).is_none(),
            "nothing gathered"
        );
        // Heartbeats stopped (a closed lid): after the ttl it no longer counts.
        assert!(!n.is_looking(t0 + PRESENCE_TTL + Duration::from_secs(1)));
        // Another device keeps it alive; one that says it left does not.
        n.presence("phone", true, t0);
        n.presence("phone", false, t0 + Duration::from_secs(5));
        assert!(
            n.is_looking(t0 + Duration::from_secs(10)),
            "the laptop still looks"
        );
        n.presence("laptop", false, t0 + Duration::from_secs(10));
        assert!(!n.is_looking(t0 + Duration::from_secs(11)));
    }

    #[test]
    fn replies_in_a_window_become_one_notice_with_a_count() {
        let n = ReplyNotices::default();
        let t0 = Instant::now();
        let wait = n
            .note(&reply(false), t0)
            .expect("the first starts a window");
        assert_eq!(wait, COALESCE);
        assert!(n.note(&reply(false), t0 + Duration::from_secs(3)).is_none());
        assert!(n.note(&reply(true), t0 + Duration::from_secs(6)).is_none());
        let notice = n.take(t0 + wait).expect("one notice");
        assert_eq!(notice.count, 3);
        assert!(notice.needs, "a question among them makes it a need");
        assert_eq!(notice.thread_id.as_deref(), Some("main"));
        assert!(n.take(t0 + wait).is_none(), "taken once");
    }

    #[test]
    fn notices_come_at_most_once_a_minute() {
        let n = ReplyNotices::default();
        let t0 = Instant::now();
        n.note(&reply(false), t0);
        n.take(t0 + COALESCE).unwrap();
        let sent_at = t0 + COALESCE;
        // The next reply, ten seconds later, waits out the rest of the minute.
        let wait = n
            .note(&reply(false), sent_at + Duration::from_secs(10))
            .unwrap();
        assert_eq!(wait, MIN_GAP - Duration::from_secs(10));
        // A reply long after starts an ordinary window.
        let later = Instant::now() + Duration::from_secs(3600);
        let n2 = ReplyNotices::default();
        n2.note(&reply(false), t0);
        n2.take(t0).unwrap();
        assert_eq!(n2.note(&reply(false), later).unwrap(), COALESCE);
    }

    #[test]
    fn the_owner_arriving_during_the_window_drops_the_notice() {
        let n = ReplyNotices::default();
        let t0 = Instant::now();
        let wait = n.note(&reply(false), t0).unwrap();
        n.presence("phone", true, t0 + Duration::from_secs(5));
        assert!(n.take(t0 + wait).is_none());
        // The window closed with the take: the next reply opens a fresh one.
        n.presence("phone", false, t0 + wait);
        assert!(
            n.note(&reply(false), t0 + wait + Duration::from_secs(1))
                .is_some()
        );
    }

    #[test]
    fn presence_is_bounded() {
        let n = ReplyNotices::default();
        let t0 = Instant::now();
        for i in 0..100 {
            n.presence(&format!("c{i}"), true, t0);
        }
        assert_eq!(n.looking.lock().unwrap().len(), MAX_DEVICES);
        n.presence("", true, t0);
        assert_eq!(n.looking.lock().unwrap().len(), MAX_DEVICES);
    }

    fn test_state() -> Arc<WsState> {
        let vault = std::env::temp_dir().join(format!("hq-reply-test-{}", uuid::Uuid::new_v4()));
        Arc::new(WsState::new(vault, None))
    }

    fn frames(rx: &mut tokio::sync::broadcast::Receiver<String>) -> Vec<serde_json::Value> {
        let mut out = Vec::new();
        while let Ok(f) = rx.try_recv() {
            out.push(serde_json::from_str(&f).unwrap());
        }
        out
    }

    #[tokio::test(start_paused = true)]
    async fn a_burst_while_nobody_looks_is_one_notice_and_a_looking_device_makes_none() {
        let state = test_state();
        spawn(state.clone());
        let mut rx = state.tx.subscribe();
        let end = |extra: &str| format!(r#"{{"type":"turn_end","thread_id":"main"{extra}}}"#);

        // Three replies and a helper's finished turn within the window: one notice, counting three.
        for extra in [
            r#","for_owner":true"#,
            r#","for_owner":false"#,
            r#","for_owner":true"#,
            r#","needs_owner":true"#,
        ] {
            state.broadcast(&end(extra));
        }
        tokio::time::sleep(COALESCE + Duration::from_secs(1)).await;
        let notices: Vec<_> = frames(&mut rx)
            .into_iter()
            .filter(|f| f["type"] == "reply_notice")
            .collect();
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0]["count"], 3);
        assert_eq!(notices[0]["needs"], true);
        assert_eq!(notices[0]["thread_id"], "main");

        // A device that shows the chat: the next reply alerts nobody.
        state.reply_notices.presence("laptop", true, Instant::now());
        state.broadcast(&end(r#","for_owner":true"#));
        tokio::time::sleep(MIN_GAP + COALESCE).await;
        assert!(frames(&mut rx).iter().all(|f| f["type"] != "reply_notice"));
    }
}
