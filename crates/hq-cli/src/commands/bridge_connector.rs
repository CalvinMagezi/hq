//! The owner's controls for the Claude connector on the `hq bridge run` loop (`connector_status`,
//! `connector_arm`, `connector_disarm`, `connector_revoke`, `connector_resume`, `connector_off`):
//! what `hq connector`
//! does on a machine with a shell, for a phone that has none. Protocol: `docs/HQ_MOBILE.md`.

use super::Control;
use anyhow::{Result, bail};
use hq_core::config::HqConfig;
use hq_db::{Database, copy_hold, mcp_connector as store};
use serde_json::{Value, json};

const DEFAULT_ARM_MINUTES: i64 = 10;
const MAX_ARM_MINUTES: i64 = 60;
const SECS_PER_MINUTE: i64 = 60;

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// Opens the window for a new connection. Refused while the connector is off: a window nothing
/// serves helps nobody.
fn arm_window(db: &Database, enabled: bool, at: i64, minutes: Option<i64>) -> Result<i64> {
    if !enabled {
        bail!("the connector is off; turn it on first");
    }
    let until = at
        + minutes
            .unwrap_or(DEFAULT_ARM_MINUTES)
            .clamp(1, MAX_ARM_MINUTES)
            * SECS_PER_MINUTE;
    db.with_conn(|c| store::arm(c, until))?;
    Ok(until)
}

fn status_event(db: &Database, config: &HqConfig, at: i64) -> Result<Value> {
    let armed = db.with_conn(|c| store::armed_until(c, at))?;
    let grants: Vec<Value> = db
        .with_conn(|c| store::list_grants(c, false, at))?
        .into_iter()
        .map(|g| {
            json!({
                "id": g.id, "label": g.label, "client": g.client_name, "scope": g.grant_scope,
                "last_used_at": g.last_used_at, "held": g.held,
            })
        })
        .collect();
    Ok(json!({
        "event": "connector_status", "enabled": config.mcp_connector.enabled,
        "public_url": config.mcp_connector.public_url, "armed_until": armed, "grants": grants,
    }))
}

impl Control {
    pub(super) async fn connector_status(&self) {
        let event =
            HqConfig::load().and_then(|config| status_event(self.bridge.db(), &config, now()));
        match event {
            Ok(event) => self.emit(event).await,
            Err(e) => self.fail("connector_status", format!("{e:#}")).await,
        }
    }

    pub(super) async fn connector_arm(&self, minutes: Option<i64>) {
        let enabled = HqConfig::load()
            .map(|c| c.mcp_connector.enabled)
            .unwrap_or(false);
        match arm_window(self.bridge.db(), enabled, now(), minutes) {
            Ok(until) => {
                self.emit(json!({"event": "connector_armed", "until": until}))
                    .await
            }
            Err(e) => self.fail("connector_arm", format!("{e:#}")).await,
        }
    }

    pub(super) async fn connector_disarm(&self) {
        match self.bridge.db().with_conn(store::close_window) {
            Ok(()) => self.emit(json!({"event": "connector_disarmed"})).await,
            Err(e) => self.fail("connector_disarm", format!("{e:#}")).await,
        }
    }

    pub(super) async fn connector_revoke(&self, id: String) {
        let result = self
            .bridge
            .db()
            .with_conn(|c| store::revoke_grant(c, &id, "revoked by the owner", now()));
        match result {
            Ok(changed) => {
                self.emit(json!({"event": "connector_revoked", "id": id, "changed": changed}))
                    .await
            }
            Err(e) => self.fail("connector_revoke", format!("{e:#}")).await,
        }
    }

    pub(super) async fn connector_resume(&self, id: String) {
        let result = self
            .bridge
            .db()
            .with_conn(|c| copy_hold::resume_grant(c, &id, now()));
        match result {
            Ok(changed) => {
                self.emit(json!({"event": "connector_resumed", "id": id, "changed": changed}))
                    .await
            }
            Err(e) => self.fail("connector_resume", format!("{e:#}")).await,
        }
    }

    /// Disconnects every client and closes the window.
    pub(super) async fn connector_off(&self) {
        let result = self
            .bridge
            .db()
            .with_conn(|c| store::revoke_all(c, "owner turned the connector off", now()));
        match result {
            Ok(revoked) => {
                self.emit(json!({"event": "connector_off", "revoked": revoked}))
                    .await
            }
            Err(e) => self.fail("connector_off", format!("{e:#}")).await,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_000_000;

    #[test]
    fn a_window_opens_for_ten_minutes_by_default_and_never_past_an_hour() {
        let db = Database::open_memory().unwrap();
        assert_eq!(arm_window(&db, true, NOW, None).unwrap(), NOW + 600);
        assert_eq!(arm_window(&db, true, NOW, Some(600)).unwrap(), NOW + 3600);
        assert_eq!(arm_window(&db, true, NOW, Some(0)).unwrap(), NOW + 60);
    }

    #[test]
    fn a_window_is_refused_while_the_connector_is_off() {
        let db = Database::open_memory().unwrap();
        assert!(arm_window(&db, false, NOW, None).is_err());
        assert_eq!(db.with_conn(|c| store::armed_until(c, NOW)).unwrap(), None);
    }

    #[test]
    fn status_shows_the_window_and_no_grants_on_a_fresh_phone() {
        let db = Database::open_memory().unwrap();
        arm_window(&db, true, NOW, None).unwrap();
        let mut config = HqConfig::default();
        config.mcp_connector.enabled = true;
        config.mcp_connector.public_url = Some("https://x.edge.example.com".into());
        let status = status_event(&db, &config, NOW).unwrap();
        assert_eq!(status["armed_until"], NOW + 600);
        assert_eq!(status["enabled"], true);
        assert_eq!(status["grants"].as_array().unwrap().len(), 0);
        db.with_conn(store::close_window).unwrap();
        assert!(status_event(&db, &config, NOW).unwrap()["armed_until"].is_null());
    }
}
