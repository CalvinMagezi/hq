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
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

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

/// Writes `bridge.<key>` (a list of device ids) to the config at `path`, changing nothing else.
fn write_peer_list(path: &Path, key: &'static str, ids: &[String]) -> Result<()> {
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
    let (content, _held) = hq_core::config::safe_write::open_for_edit(path)?;
    let text = edit_config_text(&content, &[(&["bridge", key], rendered, value)])?;
    commit(path, &text).map(drop)
}

/// Writes `bridge.facts_peers` to the config at `path`, changing nothing else.
pub(super) fn write_facts_peers(path: &Path, ids: &[String]) -> Result<()> {
    write_peer_list(path, "facts_peers", ids)
}

/// Lets `peer` ask this device how it is (`allow`), or stops it, in the config at `path`.
pub(super) fn facts_allow_in(path: &Path, peer: &str, allow: bool) -> Result<()> {
    let config = HqConfig::load_from_path(path).unwrap_or_default();
    let next = changed_list(&config.bridge.facts_peers, peer, allow)
        .map_err(|e| anyhow!("{e}").context("at most a few devices may ask how this one is"))?;
    write_facts_peers(path, &next)
}

/// Lets `peer` ask which apps this device has (`allow`), or stops it, in the config at `path`. A
/// list of its own, apart from `facts_peers`.
pub(super) fn apps_allow_in(path: &Path, peer: &str, allow: bool) -> Result<()> {
    let config = HqConfig::load_from_path(path).unwrap_or_default();
    let next = changed_list(&config.bridge.apps_peers, peer, allow)
        .map_err(|e| anyhow!("{e}").context("at most a few devices may ask for its apps"))?;
    write_peer_list(path, "apps_peers", &next)
}

/// Lets `peer` switch this phone's hotspot (`allow`), or stops it, in the config at `path`. A list
/// of its own: this one changes something on the phone.
pub(super) fn hotspot_allow_in(path: &Path, peer: &str, allow: bool) -> Result<()> {
    let config = HqConfig::load_from_path(path).unwrap_or_default();
    let next = changed_list(&config.bridge.hotspot_peers, peer, allow)
        .map_err(|e| anyhow!("{e}").context("at most a few devices may switch its hotspot"))?;
    write_peer_list(path, "hotspot_peers", &next)
}

/// Lets `peer` keep a live copy of this HQ (`allow`), or stops it, in the config at `path`.
pub(super) fn standby_allow_in(path: &Path, peer: &str, allow: bool) -> Result<()> {
    let config = HqConfig::load_from_path(path).unwrap_or_default();
    let next = changed_list(&config.bridge.standbys, peer, allow)
        .map_err(|_| anyhow!("too many devices keep a copy already; stop one first"))?;
    write_peer_list(path, "standbys", &next)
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
    let (content, _held) = hq_core::config::safe_write::open_for_edit(path)?;
    let listen_value = listen.map(|l| serde_yaml::Value::String(l.to_string()));
    let mut edits: Vec<(&[&str], String, serde_yaml::Value)> =
        vec![(&["bridge", "followers"], rendered, value)];
    if let (Some(l), Some(v)) = (listen, listen_value) {
        edits.push((&["bridge", "web_listen"], l.to_string(), v));
    }
    let text = edit_config_text(&content, &edits)?;
    commit(path, &text).map(drop)
}

/// Adds `peer` to `bridge.followers` in the config at `path`, and opens the web door too when none
/// is set. Returns whether the file changed: a phone already listed needs no restart of HQ.
pub(super) fn allow_in(path: &Path, peer: &str) -> Result<bool> {
    let config = HqConfig::load_from_path(path).unwrap_or_default();
    let listed = config
        .bridge
        .followers
        .iter()
        .any(|c| c.trim().eq_ignore_ascii_case(peer));
    if listed && config.bridge.web_listen.is_some() {
        return Ok(false);
    }
    let next = changed_list(&config.bridge.followers, peer, true)?;
    let listen = config
        .bridge
        .web_listen
        .is_none()
        .then_some(DEFAULT_WEB_LISTEN);
    write_followers_with(path, &next, listen)?;
    Ok(true)
}

/// How long one ask for the hub's sign-in may be repeated at most.
const MAX_WAIT: Duration = Duration::from_secs(120);
/// Between two asks while the hub has not listed this phone yet.
const ASK_PAUSE: Duration = Duration::from_secs(3);
/// The loopback port the shown HQ is reached on. It stays the same from one start to the next
/// because the web view files everything it keeps (the saved copy, the app's own files) under the
/// address with its port: a new port each start threw that away and fetched it all again.
const FOLLOW_PORT: u16 = 47470;

/// Listens on `preferred`, or on any free port when something else has it. The app takes the port
/// from `follow_given`, so a different one only costs the saved copy.
async fn listen_on(preferred: u16) -> std::io::Result<tokio::net::TcpListener> {
    match tokio::net::TcpListener::bind(("127.0.0.1", preferred)).await {
        Ok(listener) => Ok(listener),
        Err(e) => {
            tracing::warn!("follow port {preferred} is not free ({e}); using another");
            tokio::net::TcpListener::bind(("127.0.0.1", 0)).await
        }
    }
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
            let path = &self.provision.config;
            let config = HqConfig::load_from_path(path).unwrap_or_default();
            let next = changed_list(&config.bridge.followers, &peer.to_string(), allow)?;
            // Letting a phone show this HQ also opens the door it shows it through, once.
            let listen =
                (allow && config.bridge.web_listen.is_none()).then_some(DEFAULT_WEB_LISTEN);
            write_followers_with(path, &next, listen)?;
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

    /// Lets a paired device keep a live copy of this HQ, or stops it. The copy opens without the
    /// backup words, so only the owner's tap in the app sends this. Takes effect when the bridge
    /// restarts.
    pub(super) async fn standby_allow(&self, id: String, allow: bool) {
        let result = (|| -> Result<String> {
            let peer: EndpointId = id
                .trim()
                .parse()
                .map_err(|_| anyhow!("that is not a device id"))?;
            // Stopping works for a device that is no longer paired, so its line can be cleared.
            if allow && !peers::is_paired(self.bridge.db(), &peer.to_string())? {
                bail!("that device is not paired with this phone");
            }
            standby_allow_in(&self.provision.config, &peer.to_string(), allow)?;
            Ok(peer.to_string())
        })();
        match result {
            Ok(id) => {
                self.emit(json!({
                    "event": "standby_allowed", "id": id, "allow": allow, "restart": true,
                }))
                .await
            }
            Err(e) => self.fail("standby_allow", format!("{e:#}")).await,
        }
    }

    /// Lets a paired device ask how this one is (battery, storage, memory, heat, network), or stops
    /// it. Takes effect when the bridge restarts.
    pub(super) async fn facts_allow(&self, id: String, allow: bool) {
        let result = (|| -> Result<String> {
            let peer: EndpointId = id
                .trim()
                .parse()
                .map_err(|_| anyhow!("that is not a device id"))?;
            if !peers::is_paired(self.bridge.db(), &peer.to_string())? {
                bail!("that device is not paired with this phone");
            }
            facts_allow_in(&self.provision.config, &peer.to_string(), allow)?;
            Ok(peer.to_string())
        })();
        match result {
            Ok(id) => {
                self.emit(json!({
                    "event": "facts_allowed", "id": id, "allow": allow, "restart": true,
                }))
                .await
            }
            Err(e) => self.fail("facts_allow", format!("{e:#}")).await,
        }
    }

    /// Lets a paired device ask which apps this phone has (recent or installed, by name), or stops
    /// it. Its own switch, apart from "how this phone is". Takes effect when the bridge restarts.
    pub(super) async fn apps_allow(&self, id: String, allow: bool) {
        let result = (|| -> Result<String> {
            let peer: EndpointId = id
                .trim()
                .parse()
                .map_err(|_| anyhow!("that is not a device id"))?;
            if !peers::is_paired(self.bridge.db(), &peer.to_string())? {
                bail!("that device is not paired with this phone");
            }
            apps_allow_in(&self.provision.config, &peer.to_string(), allow)?;
            Ok(peer.to_string())
        })();
        match result {
            Ok(id) => {
                self.emit(json!({
                    "event": "apps_allowed", "id": id, "allow": allow, "restart": true,
                }))
                .await
            }
            Err(e) => self.fail("apps_allow", format!("{e:#}")).await,
        }
    }

    /// Lets a paired device switch this phone's hotspot, or stops it. Its own switch. Takes effect
    /// when the bridge restarts.
    pub(super) async fn hotspot_allow(&self, id: String, allow: bool) {
        let result = (|| -> Result<String> {
            let peer: EndpointId = id
                .trim()
                .parse()
                .map_err(|_| anyhow!("that is not a device id"))?;
            if !peers::is_paired(self.bridge.db(), &peer.to_string())? {
                bail!("that device is not paired with this phone");
            }
            hotspot_allow_in(&self.provision.config, &peer.to_string(), allow)?;
            Ok(peer.to_string())
        })();
        match result {
            Ok(id) => {
                self.emit(json!({
                    "event": "hotspot_allowed", "id": id, "allow": allow, "restart": true,
                }))
                .await
            }
            Err(e) => self.fail("hotspot_allow", format!("{e:#}")).await,
        }
    }

    /// The phone that just paired on a ticket made for adding a phone may show this HQ. `Ok(true)`
    /// means the list changed, so HQ has to start again to offer the sign-in.
    pub(super) fn let_it_show(&self, joiner: &str) -> Result<bool> {
        let peer: EndpointId = joiner
            .parse()
            .map_err(|_| anyhow!("that is not a device id"))?;
        allow_in(&self.provision.config, &peer.to_string())
    }

    /// Asks the paired hub for its sign-in and opens the loopback port that reaches its web app.
    /// With `wait_secs` it asks again every few seconds until the hub gives it, since a hub lists
    /// a phone it has just paired only when HQ starts again.
    pub(super) fn follow_request(self: &Arc<Self>, id: String, wait_secs: Option<u64>) {
        let me = self.clone();
        let wait = Duration::from_secs(wait_secs.unwrap_or(0)).min(MAX_WAIT);
        let task = tokio::spawn(async move {
            match me.ask_hub(id.trim(), wait).await {
                Ok((port, token)) => {
                    me.emit(json!({"event": "follow_given", "port": port, "token": token}))
                        .await
                }
                Err(e) => me.fail("follow_request", format!("{e:#}")).await,
            }
        });
        if let Some(old) = self.slots.lock().unwrap().follow_ask.replace(task) {
            old.abort();
        }
    }

    async fn ask_hub(self: &Arc<Self>, id: &str, wait: Duration) -> Result<(u16, String)> {
        let peer: EndpointId = id.parse().map_err(|_| anyhow!("that is not a device id"))?;
        let peer = peer.to_string();
        let peer_key = peer.clone();
        if !peers::is_paired(self.bridge.db(), &peer)? {
            bail!("that device is not paired with this phone");
        }
        let until = Instant::now() + wait;
        let grant = loop {
            match hq_bridge::follow::fetch_grant(&self.bridge, &peer).await {
                Ok(grant) => break grant,
                Err(_) if Instant::now() + ASK_PAUSE < until => tokio::time::sleep(ASK_PAUSE).await,
                Err(e) => return Err(e),
            }
        };
        // An earlier ask in this run still holds the port: end it and wait until it has let go.
        let old = self.slots.lock().unwrap().follow.take();
        if let Some(old) = old {
            old.abort();
            let _ = old.await;
        }
        let listener = listen_on(FOLLOW_PORT).await?;
        let port = listener.local_addr()?.port();
        let probe = hq_bridge::LinkProbe::default();
        let task = tokio::spawn(hq_bridge::run_forward_probed(
            self.bridge.dialer(),
            peer,
            WEB.to_string(),
            listener,
            Default::default(),
            probe.clone(),
        ));
        {
            let mut slots = self.slots.lock().unwrap();
            if let Some(old) = slots.follow.replace(task) {
                old.abort();
            }
            slots.grant = Some((port, grant.web_token.clone()));
            slots.link = Some(probe);
        }
        self.start_standby(peer_key.clone());
        self.start_hub_watch(peer_key);
        Ok((port, grant.web_token))
    }

    /// Keeps a live copy of the shown hub's vault, in place of any already being kept. A hub that
    /// does not list this phone in `bridge.standbys` says no, and nothing is copied.
    fn start_standby(self: &Arc<Self>, peer: String) {
        let me = self.clone();
        let task = tokio::spawn(async move {
            crate::commands::bridge_standby::keep(&me.bridge, peer).await;
        });
        if let Some(old) = self.slots.lock().unwrap().standby.replace(task) {
            old.abort();
        }
    }

    /// Closes the port that reaches the hub's web app.
    pub(super) async fn follow_stop(&self) {
        let (task, ask) = {
            let mut slots = self.slots.lock().unwrap();
            slots.grant = None;
            slots.link = None;
            if let Some(watch) = slots.watch.take() {
                watch.abort();
            }
            if let Some(pull) = slots.warm.take() {
                pull.abort();
            }
            if let Some(standby) = slots.standby.take() {
                standby.abort();
            }
            (slots.follow.take(), slots.follow_ask.take())
        };
        if let Some(ask) = ask {
            ask.abort();
        }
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

    #[tokio::test]
    async fn the_follow_port_is_the_same_next_time_and_a_taken_one_is_worked_around() {
        // A port that was free a moment ago stands in for the fixed one, so the test owns it.
        let first = listen_on(0).await.unwrap();
        let port = first.local_addr().unwrap().port();
        let other = listen_on(port).await.unwrap();
        assert_ne!(other.local_addr().unwrap().port(), port);
        drop(first);
        let again = listen_on(port).await.unwrap();
        assert_eq!(again.local_addr().unwrap().port(), port);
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
    fn letting_a_device_ask_how_this_one_is_touches_only_its_own_list() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(
            &path,
            "model: x\nbridge:\n  followers: [\"{F}\"]\n".replace("{F}", &id(9)),
        )
        .unwrap();
        let a = id(1);
        facts_allow_in(&path, &a, true).unwrap();
        facts_allow_in(&path, &a, true).unwrap();
        let config = HqConfig::load_from_path(&path).unwrap();
        assert_eq!(config.bridge.facts_peers, vec![a.clone()], "listed once");
        assert_eq!(config.bridge.followers, vec![id(9)], "followers untouched");
        facts_allow_in(&path, &a, false).unwrap();
        assert!(
            HqConfig::load_from_path(&path)
                .unwrap()
                .bridge
                .facts_peers
                .is_empty()
        );
    }

    #[test]
    fn letting_a_device_ask_for_apps_is_a_separate_list_from_how_this_one_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "model: x\n").unwrap();
        let (a, b) = (id(1), id(2));
        facts_allow_in(&path, &a, true).unwrap();
        apps_allow_in(&path, &b, true).unwrap();
        apps_allow_in(&path, &b, true).unwrap();
        let config = HqConfig::load_from_path(&path).unwrap();
        assert_eq!(
            config.bridge.facts_peers,
            vec![a.clone()],
            "seeing how it is is not seeing its apps"
        );
        assert_eq!(config.bridge.apps_peers, vec![b.clone()], "listed once");
        apps_allow_in(&path, &b, false).unwrap();
        hotspot_allow_in(&path, &a, true).unwrap();
        let config = HqConfig::load_from_path(&path).unwrap();
        assert_eq!(config.bridge.hotspot_peers, vec![a.clone()]);
        hotspot_allow_in(&path, &a, false).unwrap();
        let config = HqConfig::load_from_path(&path).unwrap();
        assert!(config.bridge.hotspot_peers.is_empty());
        assert!(config.bridge.apps_peers.is_empty());
        assert_eq!(config.bridge.facts_peers, vec![a]);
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

    #[test]
    fn adding_a_phone_lists_it_once_and_opens_the_door() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "model: x\n").unwrap();
        let (a, b) = (id(1), id(2));
        assert!(
            allow_in(&path, &a).unwrap(),
            "the first add changes the file"
        );
        assert!(
            !allow_in(&path, &a.to_uppercase()).unwrap(),
            "a phone already listed changes nothing, so HQ is not restarted for it"
        );
        assert!(allow_in(&path, &b).unwrap());
        let v: serde_yaml::Value =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let listed: Vec<&str> = v["bridge"]["followers"]
            .as_sequence()
            .unwrap()
            .iter()
            .filter_map(|i| i.as_str())
            .collect();
        assert_eq!(listed, vec![a.as_str(), b.as_str()]);
        assert_eq!(v["bridge"]["web_listen"].as_str(), Some(DEFAULT_WEB_LISTEN));
        assert_eq!(v["model"].as_str(), Some("x"));
    }

    #[test]
    fn adding_a_phone_keeps_a_door_the_owner_set_and_obeys_the_cap() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "bridge:\n  web_listen: 127.0.0.1:6000\n").unwrap();
        assert!(allow_in(&path, &id(1)).unwrap());
        let v: serde_yaml::Value =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["bridge"]["web_listen"].as_str(), Some("127.0.0.1:6000"));
        for n in 2..=MAX_FOLLOWERS {
            allow_in(&path, &id(n)).unwrap();
        }
        let full = allow_in(&path, &id(99)).unwrap_err().to_string();
        assert!(full.contains("remove one first"), "{full}");
    }
}
