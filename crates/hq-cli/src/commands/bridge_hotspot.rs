//! Switching a paired phone's hotspot when a chat asks (`docs/POWER_CUTS.md`).
//!
//! The `phone_hotspot` tool runs in the hub; the bridge is a separate process, so the tool leaves a
//! one line request file (`<name or nothing>\t<verb>\t<ts>`) and waits for this task's reply file.
//! This task finds the paired phone, asks it over the `hotspot` service, and writes
//! `{"ts","status","device","body"}` beside the config. `status` is `ok` (the phone's own reply is
//! in `body`), `not_agreed`, `no_peer`, `which` (more than one phone lets HQ, so one must be named:
//! `devices`) or `silent`.

use super::{Control, asks::Asks};
use hq_bridge::{Bridge, hotspot};
use serde_json::{Value, json};
use std::sync::{Arc, Weak};
use std::time::Duration;

/// How often the request file is looked at where the system cannot say it changed.
const POLL: Duration = Duration::from_millis(700);
/// How long each phone is given to say it lets this one, when none was named.
const PROBE: Duration = Duration::from_secs(12);

fn modified(path: &std::path::Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// `<name>\t<verb>\t<ts>`, or `None` for anything else.
fn parse(line: &str) -> Option<(String, String, i64)> {
    let mut it = line.trim_end_matches(['\r', '\n']).split('\t');
    let (name, verb, ts) = (it.next()?, it.next()?, it.next()?);
    if !hotspot::VERBS.contains(&verb) || name.len() > 64 {
        return None;
    }
    Some((name.to_string(), verb.to_string(), ts.parse().ok()?))
}

fn reply(ts: i64, status: &str, device: Option<&str>, body: Option<Value>) -> Value {
    json!({ "ts": ts, "status": status, "device": device, "body": body })
}

pub(super) async fn run(control: Weak<Control>) {
    let want = hq_tools::phone_hotspot::pull_want_path();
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
        let Some((name, verb, ts)) = std::fs::read_to_string(&want).ok().and_then(|l| parse(&l))
        else {
            continue;
        };
        seen = now;
        let out = switch(&c, &name, &verb, ts).await;
        let path = hq_tools::phone_hotspot::pull_reply_path();
        let part = path.with_extension("part");
        if std::fs::write(&part, out.to_string()).is_ok() && std::fs::rename(&part, &path).is_err()
        {
            let _ = std::fs::remove_file(&part);
        }
    }
}

/// What one phone said to one ask.
enum Said {
    Body(Value),
    NotAgreed,
    Silent,
}

async fn say(bridge: &Bridge, peer: &str, verb: &str) -> Said {
    match hotspot::ask_hotspot(bridge, peer, verb).await {
        Ok(bytes) => serde_json::from_slice(&bytes).map_or(Said::Silent, Said::Body),
        Err(e) if e.to_string().contains("not agreed") => Said::NotAgreed,
        Err(_) => Said::Silent,
    }
}

fn answered(ts: i64, label: &str, said: Said) -> Value {
    match said {
        Said::Body(body) => reply(ts, "ok", Some(label), Some(body)),
        Said::NotAgreed => reply(ts, "not_agreed", Some(label), None),
        Said::Silent => reply(ts, "silent", Some(label), None),
    }
}

async fn switch(c: &Arc<Control>, name: &str, verb: &str, ts: i64) -> Value {
    let Ok(mut peers) = hq_db::bridge::list(c.bridge.db(), false) else {
        return reply(ts, "silent", None, None);
    };
    if !name.is_empty() {
        peers.retain(|p| hq_tools::phone_hotspot::is_named(name, &p.label));
    }
    match peers.as_slice() {
        [] => return reply(ts, "no_peer", None, None),
        [only] => return answered(ts, &only.label, say(&c.bridge, &only.id, verb).await),
        _ => {}
    }
    // Several phones: find the one that lets this HQ, without switching anything.
    let mut probes = tokio::task::JoinSet::new();
    for peer in peers {
        let c = c.clone();
        probes.spawn(async move {
            let said = tokio::time::timeout(PROBE, say(&c.bridge, &peer.id, "status"))
                .await
                .unwrap_or(Said::Silent);
            (peer, said)
        });
    }
    let (mut agreed, mut refused) = (Vec::new(), false);
    while let Some(Ok((peer, said))) = probes.join_next().await {
        match said {
            Said::Body(body) => agreed.push((peer, body)),
            Said::NotAgreed => refused = true,
            Said::Silent => {}
        }
    }
    if agreed.len() > 1 {
        let mut names: Vec<String> = agreed.into_iter().map(|(p, _)| p.label).collect();
        names.sort();
        return json!({ "ts": ts, "status": "which", "devices": names });
    }
    match agreed.pop() {
        None => reply(
            ts,
            if refused { "not_agreed" } else { "silent" },
            None,
            None,
        ),
        Some((peer, body)) if verb == "status" => reply(ts, "ok", Some(&peer.label), Some(body)),
        Some((peer, _)) => answered(ts, &peer.label, say(&c.bridge, &peer.id, verb).await),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_line_may_leave_the_phone_unnamed() {
        assert_eq!(parse("\ton\t12\n"), Some(("".into(), "on".into(), 12)));
        assert_eq!(
            parse("Spare phone\tstatus\t12"),
            Some(("Spare phone".into(), "status".into(), 12))
        );
        assert_eq!(parse("\treboot\t12"), None);
        assert_eq!(parse("on\t12"), None);
        assert_eq!(parse("\ton\tsoon"), None);
        assert_eq!(parse(&format!("{}\ton\t1", "x".repeat(65))), None);
    }

    #[test]
    fn a_reply_carries_the_ask_it_answers() {
        let v = answered(7, "Spare phone", Said::Body(json!({"hotspot": true})));
        assert_eq!(
            (v["ts"].as_i64(), v["status"].as_str()),
            (Some(7), Some("ok"))
        );
        assert_eq!(v["device"], "Spare phone");
        assert_eq!(answered(7, "p", Said::NotAgreed)["status"], "not_agreed");
        assert!(answered(7, "p", Said::Silent)["body"].is_null());
    }
}
