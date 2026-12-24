//! One device telling a paired one how it is (`docs/plans/host-state-tools.md`, slice S3).
//!
//! A device that lists a peer in `bridge.facts_peers` offers the service [`SERVICE`] to exactly that
//! peer. The peer asks, and the answer is one JSON report in the shape of `hq_core::machine_facts`
//! (battery, storage, memory, heat, network, uptime, the helper programs found). The bridge carries
//! it as bytes and does not read it: the asker parses, bounds and records it with
//! `hq_tools::machines::record_device_facts`, which trusts nothing in it. Nothing else is said: no
//! app list, no network name, no place.
//!
//! The asker is the one that wants the answer, so a device that is switched off or asleep is simply
//! silent, and the asker keeps the last facts it had, labelled with their age.

use crate::{
    Bridge, DoorTarget, Services,
    door::{InProcessDoor, in_process},
    open_service,
};
use anyhow::{Context, Result, bail};
use iroh::EndpointId;
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use tokio::{io::AsyncWriteExt, sync::Semaphore, task::JoinHandle};

/// The name the facts are offered under to the named peers.
pub const SERVICE: &str = "device-facts";
/// The longest answer read. A report is about a kilobyte.
pub const MAX_BYTES: usize = 16 * 1024;
/// Asks answered at once.
const MAX_STREAMS: usize = 4;
/// How long the asker waits for the report.
const ASK_TIMEOUT: Duration = Duration::from_secs(10);

/// Where this device's current report comes from, asked at every request. Empty bytes mean "nothing
/// to say yet".
pub type FactsSource = Arc<dyn Fn() -> Vec<u8> + Send + Sync>;

/// Answers asks from the paired peers it is offered to, in this process and on no port. Dropping it
/// stops the listener.
pub struct FactsListener {
    door: InProcessDoor,
    task: JoinHandle<()>,
}

impl FactsListener {
    pub fn serve(source: FactsSource) -> Self {
        let (door, mut listener) = in_process();
        let slots = Arc::new(Semaphore::new(MAX_STREAMS));
        let task = tokio::spawn(async move {
            while let Some(mut stream) = listener.accept().await {
                let Ok(slot) = slots.clone().try_acquire_owned() else {
                    continue;
                };
                let source = source.clone();
                tokio::spawn(async move {
                    // The source may read files and run short commands: off the async threads.
                    let mut body = tokio::task::spawn_blocking(move || source())
                        .await
                        .unwrap_or_default();
                    body.truncate(MAX_BYTES);
                    let _ = stream.write_all(&body).await;
                    let _ = stream.shutdown().await;
                    drop(slot);
                });
            }
        });
        Self { door, task }
    }

    /// Adds the service to `services` for exactly `peers`. An empty set adds nothing.
    pub fn offer(&self, services: &mut Services, peers: BTreeSet<EndpointId>) {
        if peers.is_empty() {
            return;
        }
        services
            .targets
            .insert(SERVICE.into(), DoorTarget::InProcess(self.door.clone()));
        services.peers.insert(SERVICE.into(), peers);
    }
}

impl Drop for FactsListener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Asks the device `peer` for its report. Fails plainly when it does not list this device or does
/// not answer in time; an empty answer is "it had nothing to say yet" and is an error too, so the
/// caller keeps what it had.
pub async fn fetch_facts(bridge: &Bridge, peer: &str) -> Result<Vec<u8>> {
    let ask = async {
        let conn = bridge.connect_service(peer).await?;
        let (_send, mut recv) = open_service(&conn, SERVICE).await.map_err(|e| {
            if e.to_string().contains("no service called") {
                anyhow::anyhow!("that device has not agreed to share how it is here")
            } else {
                e
            }
        })?;
        let body = recv
            .read_to_end(MAX_BYTES)
            .await
            .context("reading the answer")?;
        if body.is_empty() {
            bail!("that device had nothing to say yet");
        }
        Ok(body)
    };
    tokio::time::timeout(ASK_TIMEOUT, ask)
        .await
        .context("the device did not answer in time")?
}
