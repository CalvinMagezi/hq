//! The owner's controls for showing one phone's HQ on another, on the `hq bridge run` loop
//! (`follow_allow`, `follow_request`, `follow_stop`). Design: `docs/plans/hub-follow-and-failover.md`.
//! Protocol: `docs/HQ_MOBILE.md`.
//!
//! On the phone that holds HQ, `follow_allow` adds or removes a paired phone in `bridge.followers`;
//! the bridge offers the web sign-in to that list when HQ restarts, which the app does. On the
//! phone that shows it, `follow_request` asks the hub for the sign-in, opens a loopback port that
//! reaches the hub's `web` service and answers `follow_given` with the port and the token. The app
//! shows `http://127.0.0.1:<port>` with that token; it never needs to know the hub's address.

use super::Control;
use anyhow::{Result, anyhow, bail};
use hq_bridge::EndpointId;
use hq_core::config::{HqConfig, MAX_FOLLOWERS};
use hq_db::bridge as peers;
use hq_tools::{config_edit::commit, task_lifecycle_settings::edit_config_text};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

/// The service on the hub that serves its web app to paired devices.
const WEB: &str = "web";

/// The followers after one change: `id` added or removed, lowercased, no repeats, in order.
pub(super) fn changed_list(current: &[String], id: &str, allow: bool) -> Result<Vec<String>> {
    let id = id.trim().to_ascii_lowercase();
    let mut out: Vec<String> = current
        .iter()
        .map(|c| c.trim().to_ascii_lowercase())
        .filter(|c| *c != id)
        .collect();
    if allow {
        if out.len() >= MAX_FOLLOWERS {
            bail!("at most {MAX_FOLLOWERS} phones may show this HQ; remove one first");
        }
        out.push(id);
    }
    Ok(out)
}

/// The address the paired-devices web door gets when letting a phone show this HQ finds none set.
pub(super) const DEFAULT_WEB_LISTEN: &str = "127.0.0.1:5690";

/// Writes `bridge.followers` to the config at `path`, changing nothing else, and also sets `bridge.web_listen` to `listen` when one is given, since
/// a phone cannot show this HQ until the web server opens its paired-devices door.
pub(super) fn write_followers_with(
    path: &Path,
    ids: &[String],
    listen: Option<&str>,
) -> Result<()> {
    let rendered = format!(
        "[{}]",
        ids.iter()
            .map(|i| format!("\"{i}\""))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let value = serde_yaml::Value::Sequence(
        ids.iter()
            .map(|i| serde_yaml::Value::String(i.clone()))
            .collect(),
    );
    let content = std::fs::read_to_string(path).unwrap_or_default();
    let listen_value = listen.map(|l| serde_yaml::Value::String(l.to_string()));
    let mut edits: Vec<(&[&str], String, serde_yaml::Value)> =
        vec![(&["bridge", "followers"], rendered, value)];
    if let (Some(l), Some(v)) = (listen, listen_value) {
        edits.push((&["bridge", "web_listen"], l.to_string(), v));
    }
    let text = edit_config_text(&content, &edits)?;
    commit(path, &text).map(drop)
}

impl Control {
    /// Lets a paired phone show this HQ, or stops letting it. Takes effect when HQ restarts.
    pub(super) async fn follow_allow(&self, id: String, allow: bool) {
        let result = (|| -> Result<String> {
            let peer: EndpointId = id
                .trim()
                .parse()
                .map_err(|_| anyhow!("that is not a device id"))?;
            if !peers::is_paired(self.bridge.db(), &peer.to_string())? {
                bail!("that device is not paired with this phone");
            }
            let config = HqConfig::load().unwrap_or_default();
            let next = changed_list(&config.bridge.followers, &peer.to_string(), allow)?;
            // Letting a phone show this HQ also opens the door it shows it through, once.
            let listen =
                (allow && config.bridge.web_listen.is_none()).then_some(DEFAULT_WEB_LISTEN);
            write_followers_with(&HqConfig::config_file_path(), &next, listen)?;
            Ok(peer.to_string())
        })();
        match result {
            Ok(id) => {
                self.emit(json!({
                    "event": "follow_allowed", "id": id, "allow": allow, "restart": true,
                }))
                .await
            }
            Err(e) => self.fail("follow_allow", format!("{e:#}")).await,
        }
    }

    /// Asks the paired hub for its sign-in and opens the loopback port that reaches its web app.
    pub(super) async fn follow_request(self: &Arc<Self>, id: String) {
        match self.open_follow(id.trim()).await {
            Ok((port, token)) => {
                self.emit(json!({"event": "follow_given", "port": port, "token": token}))
                    .await
            }
            Err(e) => self.fail("follow_request", format!("{e:#}")).await,
        }
    }

    async fn open_follow(self: &Arc<Self>, id: &str) -> Result<(u16, String)> {
        let peer: EndpointId = id.parse().map_err(|_| anyhow!("that is not a device id"))?;
        let peer = peer.to_string();
        let peer_key = peer.clone();
        if !peers::is_paired(self.bridge.db(), &peer)? {
            bail!("that device is not paired with this phone");
        }
        let grant = hq_bridge::follow::fetch_grant(&self.bridge, &peer).await?;
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let task = tokio::spawn(hq_bridge::run_forward(
            self.bridge.dialer(),
            peer,
            WEB.to_string(),
            listener,
            Default::default(),
        ));
        {
            let mut slots = self.slots.lock().unwrap();
            if let Some(old) = slots.follow.replace(task) {
                old.abort();
            }
            slots.grant = Some((port, grant.web_token.clone()));
        }
        self.start_hub_watch(peer_key);
        Ok((port, grant.web_token))
    }

    /// Closes the port that reaches the hub's web app.
    pub(super) async fn follow_stop(&self) {
        let task = {
            let mut slots = self.slots.lock().unwrap();
            slots.grant = None;
            if let Some(watch) = slots.watch.take() {
                watch.abort();
            }
            slots.follow.take()
        };
        let was_open = task.is_some();
        if let Some(task) = task {
            task.abort();
        }
        self.emit(json!({"event": "follow_stopped", "was_open": was_open}))
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: usize) -> String {
        format!("{n:064x}")
    }

    #[test]
    fn a_list_changes_one_id_at_a_time() {
        let a = id(1);
        let b = id(2);
        let two = changed_list(std::slice::from_ref(&a), &b.to_uppercase(), true).unwrap();
        assert_eq!(two, vec![a.clone(), b.clone()]);
        assert_eq!(
            changed_list(&two, &a, true).unwrap(),
            vec![b.clone(), a.clone()]
        );
        assert_eq!(changed_list(&two, &a, false).unwrap(), vec![b.clone()]);
        assert!(changed_list(&[], &a, false).unwrap().is_empty());
    }

    #[test]
    fn the_list_has_a_cap() {
        let full: Vec<String> = (0..MAX_FOLLOWERS).map(id).collect();
        assert!(changed_list(&full, &id(99), true).is_err());
        assert!(changed_list(&full, &id(0), false).is_ok());
    }

    #[test]
    fn writing_the_list_changes_only_that_key() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(
            &path,
            "ws_port: 5678\nbridge:\n  web_listen: 127.0.0.1:5690\n  services:\n    web: 127.0.0.1:5690\nmodel: x\n",
        )
        .unwrap();
        let a = id(1);
        write_followers_with(&path, std::slice::from_ref(&a), None).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let v: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
        assert_eq!(v["bridge"]["followers"][0].as_str(), Some(a.as_str()));
        assert_eq!(v["bridge"]["web_listen"].as_str(), Some("127.0.0.1:5690"));
        assert_eq!(v["model"].as_str(), Some("x"));
        // Removing the last one leaves an empty list the config still reads.
        write_followers_with(&path, &[], None).unwrap();
        let again: serde_yaml::Value =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert!(
            again["bridge"]["followers"]
                .as_sequence()
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn allowing_a_phone_can_open_the_web_door_too() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "model: x\n").unwrap();
        write_followers_with(&path, &[id(1)], Some(DEFAULT_WEB_LISTEN)).unwrap();
        let v: serde_yaml::Value =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["bridge"]["web_listen"].as_str(), Some(DEFAULT_WEB_LISTEN));
        assert_eq!(v["bridge"]["followers"][0].as_str(), Some(id(1).as_str()));
        assert_eq!(v["model"].as_str(), Some("x"));
        // The door is an address the config check accepts.
        let cfg: hq_core::config::BridgeServicesConfig =
            serde_yaml::from_value(v["bridge"].clone()).unwrap();
        assert!(cfg.web_listen().unwrap().is_some());
    }

    #[test]
    fn a_file_with_no_bridge_section_gets_one() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        write_followers_with(&path, &[id(3)], None).unwrap();
        let v: serde_yaml::Value =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["bridge"]["followers"][0].as_str(), Some(id(3).as_str()));
    }
}
