//! Carrying a standby machine's copy of the hub's vault (`docs/plans/hub-follow-and-failover.md`,
//! "Live copy").
//!
//! One ask, one answer, both opaque here: what they say is `hq_backup::mirror`'s business. The
//! hub offers the service [`SERVICE`] to exactly the devices the owner named, since an answer can
//! hold anything in the vault. Any other paired device is told there is no such service.

use crate::{
    Bridge, DoorTarget, Services,
    door::{InProcessDoor, in_process},
    open_service,
};
use anyhow::{Context, Result, bail};
use iroh::EndpointId;
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWriteExt},
    sync::Semaphore,
    task::JoinHandle,
};

/// The name the copy is offered under to the named devices.
pub const SERVICE: &str = "hub-replica";
/// The longest ask or answer either side reads.
pub const MAX_MESSAGE_BYTES: usize = 64 * 1024 * 1024;
/// Asks answered at once.
const MAX_STREAMS: usize = 4;
/// How long the hub waits for an ask to arrive whole.
const READ_TIMEOUT: Duration = Duration::from_secs(2 * 60);
/// How long the standby waits for an answer: one round over a slow link.
const ASK_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Answers one ask. Called on a blocking thread.
pub type Responder = Arc<dyn Fn(&[u8]) -> Vec<u8> + Send + Sync>;

/// Answers copy asks from the devices it is offered to, in this process and on no port. Dropping
/// it stops the listener.
pub struct ReplicaListener {
    door: InProcessDoor,
    task: JoinHandle<()>,
}

async fn read_message(stream: &mut (impl AsyncRead + Unpin)) -> Result<Vec<u8>> {
    let len = stream.read_u32().await? as usize;
    if len > MAX_MESSAGE_BYTES {
        bail!("a message of {len} bytes is too long");
    }
    // Grown as it arrives, so a length that lies costs nothing.
    let mut body = Vec::new();
    stream.take(len as u64).read_to_end(&mut body).await?;
    if body.len() != len {
        bail!("a message was cut off");
    }
    Ok(body)
}

impl ReplicaListener {
    pub fn serve(responder: Responder) -> Self {
        let (door, mut listener) = in_process();
        let slots = Arc::new(Semaphore::new(MAX_STREAMS));
        let task = tokio::spawn(async move {
            while let Some(mut stream) = listener.accept().await {
                let Ok(slot) = slots.clone().try_acquire_owned() else {
                    continue;
                };
                let responder = responder.clone();
                tokio::spawn(async move {
                    let ask = tokio::time::timeout(READ_TIMEOUT, read_message(&mut stream)).await;
                    if let Ok(Ok(ask)) = ask
                        && let Ok(answer) =
                            tokio::task::spawn_blocking(move || responder(&ask)).await
                        && let Ok(len) = u32::try_from(answer.len())
                        && stream.write_u32(len).await.is_ok()
                    {
                        let _ = stream.write_all(&answer).await;
                    }
                    let _ = stream.shutdown().await;
                    drop(slot);
                });
            }
        });
        Self { door, task }
    }

    /// Adds the service to `services` for exactly `peers`. An empty set offers it to nobody.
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

impl Drop for ReplicaListener {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Puts one ask to the hub `peer` and returns its answer.
pub async fn ask(bridge: &Bridge, peer: &str, request: &[u8]) -> Result<Vec<u8>> {
    let exchange = async {
        let conn = bridge.connect_service(peer).await?;
        let (mut send, mut recv) = open_service(&conn, SERVICE).await.map_err(|e| {
            if e.to_string().contains("no service called") {
                anyhow::anyhow!("that device has not agreed to this one keeping a copy")
            } else {
                e
            }
        })?;
        send.write_all(&u32::try_from(request.len())?.to_be_bytes())
            .await?;
        send.write_all(request).await?;
        send.finish()?;
        read_message(&mut recv)
            .await
            .context("reading the hub's answer")
    };
    tokio::time::timeout(ASK_TIMEOUT, exchange)
        .await
        .context("the hub did not answer in time")?
}
