//! Registering this phone with an `hq edge` (`edge_register` on the `hq bridge run` loop): the
//! same registration as `hq bridge register`, driven by the app's pairing screen.
//!
//! The six digits are shown here and typed on the edge machine, so the person at the edge holds
//! the comparison, exactly as in `bridge_control::join`. Nothing is recorded unless the edge
//! accepts them. The protocol: `docs/HQ_MOBILE.md`.

use super::{Control, SHOWN_CHARS, SHOWN_ERROR_CHARS};
use hq_bridge::{JoinResult, Ticket, Tuning, code::printable};
use hq_core::config::HqConfig;
use hq_db::bridge as peers;
use hq_tools::{config_edit::commit, task_lifecycle_settings::edit_config_text};
use serde_json::{Value, json};
use std::sync::Arc;

impl Control {
    pub(super) fn edge_register(self: &Arc<Self>, link: String, replace: bool, also: bool) {
        let mut slots = self.slots.lock().unwrap();
        if slots.edge.as_ref().is_some_and(|t| !t.is_finished()) {
            drop(slots);
            return self.emit_now(json!({
                "event": "error", "cmd": "edge_register",
                "message": "a registration is already in progress",
            }));
        }
        slots.edge = Some(tokio::spawn(
            self.clone().run_edge_register(link, replace, also),
        ));
    }

    async fn run_edge_register(self: Arc<Self>, link: String, replace: bool, mut also: bool) {
        let ticket = match Ticket::parse(&link) {
            Ok(ticket) => ticket,
            Err(e) => return self.edge_failed(format!("{e:#}")).await,
        };
        match peers::edge_get(self.bridge.db()) {
            // A pasted link must not swap the real edge for another one by accident.
            Ok(Some(_)) if !replace && !also => {
                return self
                    .edge_failed("this phone is already registered with an edge".into())
                    .await;
            }
            // With none yet, a further edge is simply the first.
            Ok(None) => also = false,
            Ok(_) => {}
            Err(e) => return self.edge_failed(format!("{e:#}")).await,
        }
        let show = |sas: &str| {
            // Queued with a wait: without the digits the person at the edge has nothing to
            // compare and the registration times out.
            let events = self.events.clone();
            let digits = json!({"event": "edge_digits", "value": sas});
            tokio::spawn(async move {
                let _ = events.send(digits).await;
            });
        };
        let tuning = Tuning::default();
        let result = if also {
            self.bridge.register_also(&ticket, &tuning, show).await
        } else {
            self.bridge.register(&ticket, &tuning, show).await
        };
        match result {
            Ok(JoinResult::Paired(joined)) if also => self.edge_added(&joined.card.id).await,
            Ok(JoinResult::Paired(_)) => self.edge_registered().await,
            Ok(JoinResult::Refused(why)) => self.edge_failed(why).await,
            Ok(JoinResult::Declined { .. }) => {
                self.edge_failed("the edge did not accept the digits".into())
                    .await
            }
            Err(e) => self.edge_failed(format!("{e:#}")).await,
        }
    }

    async fn edge_registered(&self) {
        match peers::edge_get(self.bridge.db()) {
            Ok(Some(edge)) => self.emit(edge_event("edge_registered", &edge)).await,
            Ok(None) => {
                self.edge_failed("the edge accepted but the registration is not recorded".into())
                    .await
            }
            Err(e) => self.edge_failed(format!("{e:#}")).await,
        }
    }

    async fn edge_added(&self, id: &str) {
        match peers::edges(self.bridge.db()) {
            Ok(edges) => match edges.iter().find(|e| e.id == id) {
                Some(edge) => self.emit(edge_event("edge_added", edge)).await,
                None => {
                    self.edge_failed(
                        "the edge accepted but the registration is not recorded".into(),
                    )
                    .await
                }
            },
            Err(e) => self.edge_failed(format!("{e:#}")).await,
        }
    }

    async fn edge_failed(&self, why: String) {
        self.emit(json!({
            "event": "edge_failed", "why": printable(&why, SHOWN_ERROR_CHARS),
        }))
        .await;
    }

    pub(super) async fn edge_status(&self) {
        match peers::edges(self.bridge.db()) {
            Ok(edges) => match edges.split_first() {
                Some((first, rest)) => {
                    let mut status = edge_event("edge_status", first);
                    status["also"] = rest
                        .iter()
                        .map(|e| Value::from(printable(&e.hostname, SHOWN_CHARS)))
                        .collect();
                    self.emit(status).await
                }
                None => {
                    self.emit(json!({"event": "edge_status", "registered": false}))
                        .await
                }
            },
            Err(e) => self.fail("edge_status", format!("{e:#}")).await,
        }
    }

    pub(super) async fn edge_forget(&self) {
        match peers::edge_clear(self.bridge.db()) {
            Ok(changed) => {
                self.emit(json!({"event": "edge_forgotten", "changed": changed}))
                    .await
            }
            Err(e) => self.fail("edge_forget", format!("{e:#}")).await,
        }
    }
}

/// The scope the consent page preselects. The owner can still pick another when approving.
const CONNECTOR_DEFAULT_SCOPE: &str = "read_only";
const CONNECTOR_ACME_DIRECTORY: &str = "letsencrypt";

type Change = (&'static [&'static str], String, serde_yaml::Value);

fn change(path: &'static [&'static str], value: serde_yaml::Value) -> Change {
    let rendered = match &value {
        serde_yaml::Value::String(s) => format!("\"{s}\""),
        serde_yaml::Value::Bool(b) => b.to_string(),
        other => format!("{other:?}"),
    };
    (path, rendered, value)
}

/// The config edits that let claude.ai reach this phone at its edge name. The consent page stays
/// on this phone's own loopback address, so approving a connection needs the phone in hand.
fn connector_changes(hostname: &str, ws_port: u16) -> Vec<Change> {
    use serde_yaml::Value::{Bool, String as Text};
    vec![
        change(&["mcp_connector", "enabled"], Bool(true)),
        change(
            &["mcp_connector", "public_url"],
            Text(format!("https://{hostname}")),
        ),
        change(
            &["mcp_connector", "authorize_url"],
            Text(format!("http://127.0.0.1:{ws_port}")),
        ),
        change(
            &["mcp_connector", "default_scope"],
            Text(CONNECTOR_DEFAULT_SCOPE.into()),
        ),
        change(&["mcp_connector", "tls", "enabled"], Bool(true)),
        change(&["mcp_connector", "tls", "agree_to_ca_terms"], Bool(true)),
        change(
            &["mcp_connector", "tls", "acme_directory"],
            Text(CONNECTOR_ACME_DIRECTORY.into()),
        ),
    ]
}

fn write_changes(path: &std::path::Path, changes: &[Change]) -> anyhow::Result<()> {
    let (content, _held) = hq_core::config::safe_write::open_for_edit(path)?;
    let text = edit_config_text(&content, changes)?;
    commit(path, &text).map(drop)
}

/// Writes the connector settings for the registered edge. Synchronous, so no config or edit state
/// is held across an await in the control loop.
fn enable_connector(db: &hq_db::Database) -> anyhow::Result<(String, u16)> {
    let edge =
        peers::edge_get(db)?.ok_or_else(|| anyhow::anyhow!("register with an edge first"))?;
    let port = HqConfig::load()
        .map(|c| c.ws_port)
        .unwrap_or_else(|_| HqConfig::default().ws_port);
    write_changes(
        &HqConfig::config_file_path(),
        &connector_changes(&edge.hostname, port),
    )?;
    Ok((edge.hostname, port))
}

fn disable_connector() -> anyhow::Result<()> {
    write_changes(
        &HqConfig::config_file_path(),
        &[change(
            &["mcp_connector", "enabled"],
            serde_yaml::Value::Bool(false),
        )],
    )
}

impl Control {
    /// Turns the connector on at the registered edge's name. `agree_to_ca_terms` must be true: it
    /// accepts the certificate authority's subscriber agreement, which the owner said yes to.
    pub(super) async fn connector_enable(&self, agree_to_ca_terms: bool) {
        if !agree_to_ca_terms {
            return self
                .fail(
                    "connector_enable",
                    "the certificate authority's terms were not accepted",
                )
                .await;
        }
        match enable_connector(self.bridge.db()) {
            Ok((hostname, port)) => {
                self.emit(json!({
                    "event": "connector_enabled", "public_url": format!("https://{hostname}"),
                    "consent_url": format!("http://127.0.0.1:{port}"),
                }))
                .await
            }
            Err(e) => self.fail("connector_enable", format!("{e:#}")).await,
        }
    }

    pub(super) async fn connector_disable(&self) {
        match disable_connector() {
            Ok(()) => self.emit(json!({"event": "connector_disabled"})).await,
            Err(e) => self.fail("connector_disable", format!("{e:#}")).await,
        }
    }
}

fn edge_event(name: &str, edge: &peers::EdgeRecord) -> Value {
    json!({
        "event": name, "registered": true, "id": edge.id, "relay": edge.relay,
        "domain": printable(&edge.domain, SHOWN_CHARS),
        "hostname": printable(&edge.hostname, SHOWN_CHARS),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXISTING: &str = "ws_port: 5678\nprofile: mobile\nmcp_connector:\n  enabled: false\n";

    fn temp_config(text: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, text).unwrap();
        (dir, path)
    }

    #[test]
    fn the_connector_is_written_at_the_edge_name_with_its_own_tls() {
        let (_dir, path) = temp_config(EXISTING);
        write_changes(&path, &connector_changes("abc.edge.example.com", 5678)).unwrap();
        let config = HqConfig::load_from_path(&path).unwrap();
        let c = &config.mcp_connector;
        assert!(c.enabled && c.tls.enabled && c.tls.agree_to_ca_terms);
        assert_eq!(
            c.public_url.as_deref(),
            Some("https://abc.edge.example.com")
        );
        assert_eq!(c.authorize_url.as_deref(), Some("http://127.0.0.1:5678"));
        assert_eq!(c.default_scope.as_deref(), Some("read_only"));
        assert_eq!(c.tls.acme_directory.as_deref(), Some("letsencrypt"));
        assert_eq!(config.ws_port, 5678, "the rest of the file is as it was");
    }

    #[test]
    fn turning_it_off_changes_only_the_switch() {
        let (_dir, path) = temp_config(EXISTING);
        write_changes(&path, &connector_changes("abc.edge.example.com", 5678)).unwrap();
        write_changes(
            &path,
            &[change(
                &["mcp_connector", "enabled"],
                serde_yaml::Value::Bool(false),
            )],
        )
        .unwrap();
        let c = HqConfig::load_from_path(&path).unwrap().mcp_connector;
        assert!(!c.enabled);
        assert_eq!(
            c.public_url.as_deref(),
            Some("https://abc.edge.example.com")
        );
    }

    #[test]
    fn a_file_that_is_not_yaml_is_left_alone() {
        let (_dir, path) = temp_config("a: [unclosed\n");
        assert!(write_changes(&path, &connector_changes("h.example.com", 5678)).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a: [unclosed\n");
    }
}
