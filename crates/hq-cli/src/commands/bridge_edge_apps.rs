//! Serving this computer's `edge_apps` behind the forwarder (`docs/EDGE.md`, "Your apps").
//!
//! The bridge takes the forwarder's streams. With no app listed they go straight to the
//! connector's door, as always. With apps listed this process takes them first: an app's name is
//! served here ([`AppDoor`]) and every other stream goes on to the connector's door untouched.

use anyhow::{Context, Result};
use hq_bridge::{Bridge, DoorTarget, EdgeDoor, InProcessListener};
use hq_core::config::{DoorTarget as ConnectorTarget, EdgeAppsSettings, HqConfig};
use hq_web::tls::AppDoor;
use std::{path::PathBuf, sync::Arc};
use tokio::task::{JoinHandle, JoinSet};

/// What was decided before the bridge started, when its own id is not yet known.
pub(super) struct Planned {
    settings: EdgeAppsSettings,
    vault: PathBuf,
    streams: InProcessListener,
    connector: Option<ConnectorTarget>,
}

/// When apps are listed and this machine takes the forwarder's streams, points the edge door at
/// this process. A mistake in `edge_apps` is said and leaves the door as it was: it must not take
/// the bridge, and the way into this machine, down with it.
pub(super) fn plan(config: Option<&HqConfig>, door: &mut Option<EdgeDoor>) -> Option<Planned> {
    let config = config?;
    let settings = match config.edge_apps_settings() {
        Ok(Some(settings)) => settings,
        Ok(None) => return None,
        Err(why) => {
            eprintln!("edge_apps is not served: {why}");
            return None;
        }
    };
    let Some(door) = door.as_mut() else {
        eprintln!("edge_apps is not served: this bridge does not take the forwarder's streams");
        return None;
    };
    let (mine, streams) = hq_bridge::in_process();
    let connector = match std::mem::replace(&mut door.target, DoorTarget::InProcess(mine)) {
        DoorTarget::Unix(path) => Some(ConnectorTarget::Unix(path)),
        DoorTarget::Tcp(addr) => Some(ConnectorTarget::Tcp(addr)),
        DoorTarget::InProcess(_) => None,
    };
    Some(Planned {
        settings,
        vault: config.vault_path.clone(),
        streams,
        connector,
    })
}

/// The running door. Dropping it stops serving and renewing.
pub(super) struct Serving {
    router: JoinHandle<()>,
    renewal: JoinHandle<()>,
}

impl Drop for Serving {
    fn drop(&mut self) {
        self.router.abort();
        self.renewal.abort();
    }
}

impl Planned {
    pub(super) fn start(self, bridge: &Bridge) -> Result<()> {
        let label = hq_bridge::device_label(&bridge.id());
        let apps = AppDoor::new(&self.settings, &label, &self.vault)
            .context("starting the door for edge_apps")?;
        for name in apps.names() {
            eprintln!(
                "App {}: https://{} goes to port {} on this computer.",
                name.app, name.host, name.port
            );
        }
        let renewal = tokio::spawn({
            let apps = apps.clone();
            async move { apps.run().await }
        });
        let router = tokio::spawn(route(apps, self.streams, self.connector));
        bridge.hold(Serving { router, renewal });
        Ok(())
    }
}

/// Every stream from the forwarder, each on its own task. The bridge bounds how many there are.
async fn route(
    apps: Arc<AppDoor>,
    mut streams: InProcessListener,
    connector: Option<ConnectorTarget>,
) {
    let connector = Arc::new(connector);
    let mut running = JoinSet::new();
    loop {
        tokio::select! {
            next = streams.accept() => {
                let Some(stream) = next else { break };
                let (apps, connector) = (apps.clone(), connector.clone());
                running.spawn(async move {
                    if let Err(e) = apps.route(stream, connector.as_ref().as_ref()).await {
                        tracing::debug!("edge apps: a connection ended: {e}");
                    }
                });
            }
            Some(_) = running.join_next() => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn door() -> Option<EdgeDoor> {
        Some(EdgeDoor::new(DoorTarget::Unix("/run/hq/door.sock".into())))
    }

    fn config(yaml: &str) -> HqConfig {
        HqConfig {
            edge_apps: serde_yaml::from_str(yaml).unwrap(),
            ..HqConfig::default()
        }
    }

    #[test]
    fn the_door_is_taken_over_only_when_a_listed_app_can_be_served() {
        let listed = "domain: edge.example.com\napps: { notes: { port: 8088 } }\n";
        for yaml in [
            "{}".to_string(),
            // Terms not agreed to: said, and the connector's door is left as it was.
            listed.to_string(),
            format!("{listed}agree_to_ca_terms: true\n").replace("8088", "5678"),
        ] {
            let mut edge = door();
            assert!(plan(Some(&config(&yaml)), &mut edge).is_none(), "{yaml}");
            assert_eq!(edge.map(|d| d.target), door().map(|d| d.target), "{yaml}");
        }

        let good = config(&format!("{listed}agree_to_ca_terms: true\n"));
        let mut edge = door();
        let planned = plan(Some(&good), &mut edge).unwrap();
        assert!(matches!(edge.unwrap().target, DoorTarget::InProcess(_)));
        assert_eq!(
            planned.connector,
            Some(ConnectorTarget::Unix("/run/hq/door.sock".into()))
        );

        // `--edge-door off` turns the apps off with it.
        assert!(plan(Some(&good), &mut None).is_none());
    }
}
