//! Fetching a paired phone's apps when a chat asks (`docs/plans/host-state-tools.md`, slice S6).
//!
//! The `device_apps` tool runs in the hub; the bridge is a separate process, so the tool leaves a one
//! line request file (`<machine id>\t<kind>`) and waits for this task's reply file. This task finds
//! the paired device the machine id names, asks it over the `device-apps` service, and writes
//! `{"id","kind","ts","status","body"}` beside the config. `status` is `ok` (the device's own reply
//! is in `body`, uncleaned: the tool cleans it), `not_agreed` (the device does not list this one for
//! apps), `no_peer` or `silent`. Nothing is kept: the tool deletes the reply once read.

use super::{Control, asks::Asks};
use serde_json::{Value, json};
use std::sync::Weak;
use std::time::Duration;

/// How often the request file is looked at where the system cannot say it changed.
const POLL: Duration = Duration::from_millis(700);

fn modified(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// `<machine id>\t<kind>\t<ts>`, or `None` for anything else.
fn parse(line: &str) -> Option<(String, String, i64)> {
    let mut it = line.trim().split('\t');
    let (id, kind, ts) = (it.next()?, it.next()?, it.next()?);
    if !hq_bridge::apps::KINDS.contains(&kind) || id.len() > 64 {
        return None;
    }
    Some((id.to_string(), kind.to_string(), ts.parse().ok()?))
}

fn reply(id: &str, kind: &str, ts: i64, status: &str, body: Option<Value>) -> Value {
    json!({ "id": id, "kind": kind, "ts": ts, "status": status, "body": body })
}

pub(super) async fn run(control: Weak<Control>) {
    let want = hq_tools::device_apps::pull_want_path();
    let mut seen = modified(&want);
    let mut asks = Asks::new(&want, POLL);
    loop {
        asks.wait(Duration::MAX).await;
        let Some(c) = control.upgrade() else { return };
        let now = modified(&want);
        if now.is_none() || now == seen {
            continue;
        }
        // Only a whole request counts as seen: one read while it was being written is read again.
        let Some((id, kind, ts)) = std::fs::read_to_string(&want).ok().and_then(|l| parse(&l))
        else {
            continue;
        };
        seen = now;
        let out = fetch(&c, &id, &kind, ts).await;
        let path = hq_tools::device_apps::pull_reply_path();
        let part = path.with_extension("part");
        if std::fs::write(&part, out.to_string()).is_ok() && std::fs::rename(&part, &path).is_err()
        {
            let _ = std::fs::remove_file(&part);
        }
    }
}

async fn fetch(c: &Control, id: &str, kind: &str, ts: i64) -> Value {
    let db = c.bridge.db().clone();
    let Ok(peers) = hq_db::bridge::list(&db, false) else {
        return reply(id, kind, ts, "silent", None);
    };
    let Some(peer) = peers
        .into_iter()
        .find(|p| hq_tools::device_apps::peer_is(id, &p.label))
    else {
        return reply(id, kind, ts, "no_peer", None);
    };
    match hq_bridge::apps::fetch_apps(&c.bridge, &peer.id, kind).await {
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes) {
            Ok(body) => reply(id, kind, ts, "ok", Some(body)),
            Err(_) => reply(id, kind, ts, "silent", None),
        },
        Err(e) if e.to_string().contains("not agreed") => reply(id, kind, ts, "not_agreed", None),
        Err(_) => reply(id, kind, ts, "silent", None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_line_names_a_machine_a_known_kind_and_a_time() {
        assert_eq!(
            parse("phone-note\trecent\t12\n"),
            Some(("phone-note".into(), "recent".into(), 12))
        );
        assert_eq!(parse("phone-note\trunning\t12"), None);
        assert_eq!(parse("phone-note\trecent"), None);
        assert_eq!(parse("phone-note\trecent\tsoon"), None);
        assert_eq!(parse(&format!("{}\trecent\t1", "x".repeat(65))), None);
    }

    #[test]
    fn a_reply_carries_the_ask_it_answers() {
        let v = reply("phone-note", "recent", 12, "ok", Some(json!({"apps": []})));
        assert_eq!(v["ts"], 12);
        assert_eq!(v["status"], "ok");
        assert!(reply("p", "recent", 1, "silent", None)["body"].is_null());
    }
}
