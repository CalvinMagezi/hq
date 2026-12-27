//! One word asked of a paired device, one answer back: the shape `device-apps` and `hotspot` share.
//!
//! The device being asked offers the service only to the peers its config lists. The asker sends
//! one line holding a known word, and the answer is the bytes the device's own app wrote. The
//! bridge carries them and does not read them: the asker parses and bounds them.

use crate::{
    Bridge, DoorTarget, Services,
    door::{InProcessDoor, in_process},
    open_service,
};
use anyhow::{Context, Result, bail};
use iroh::EndpointId;
use std::{collections::BTreeSet, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt, DuplexStream},
    sync::Semaphore,
    task::JoinHandle,
};

/// Asks answered at once.
const MAX_STREAMS: usize = 2;
/// How long the listener waits for the asker's line.
const LINE_TIMEOUT: Duration = Duration::from_secs(3);
/// The longest line read.
const MAX_LINE: usize = 16;

/// Where the device's answer comes from, asked with the word received. Empty bytes mean "could not
/// say".
pub type Source = Arc<dyn Fn(&str) -> Vec<u8> + Send + Sync>;

/// Answers asks in this process and on no port. Dropping it stops the listener.
pub(crate) struct WordDoor {
    door: InProcessDoor,
    task: JoinHandle<()>,
}

async fn read_word(
    stream: &mut DuplexStream,
    words: &'static [&'static str],
) -> Option<&'static str> {
    let mut line = Vec::new();
    let read = async {
        let mut byte = [0u8; 1];
        while line.len() < MAX_LINE {
            if stream.read(&mut byte).await.ok()? == 0 || byte[0] == b'\n' {
                break;
            }
            line.push(byte[0]);
        }
        Some(())
    };
    tokio::time::timeout(LINE_TIMEOUT, read).await.ok()??;
    let want = String::from_utf8(line).ok()?;
    words.iter().find(|w| **w == want.trim()).copied()
}

impl WordDoor {
    pub(crate) fn serve(words: &'static [&'static str], max_bytes: usize, source: Source) -> Self {
        let (door, mut listener) = in_process();
        let slots = Arc::new(Semaphore::new(MAX_STREAMS));
        let task = tokio::spawn(async move {
            while let Some(mut stream) = listener.accept().await {
                let Ok(slot) = slots.clone().try_acquire_owned() else {
                    continue;
                };
                let source = source.clone();
                tokio::spawn(async move {
                    if let Some(word) = read_word(&mut stream, words).await {
                        let mut body = tokio::task::spawn_blocking(move || source(word))
                            .await
                            .unwrap_or_default();
                        body.truncate(max_bytes);
                        let _ = stream.write_all(&body).await;
                    }
                    let _ = stream.shutdown().await;
                    drop(slot);
                });
            }
        });
        Self { door, task }
    }

    /// Adds the service `name` to `services` for exactly `peers`. An empty set adds nothing.
    pub(crate) fn offer(&self, name: &str, services: &mut Services, peers: BTreeSet<EndpointId>) {
        if peers.is_empty() {
            return;
        }
        services
            .targets
            .insert(name.into(), DoorTarget::InProcess(self.door.clone()));
        services.peers.insert(name.into(), peers);
    }
}

impl Drop for WordDoor {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// One ask of a paired device: which service, what to send, and how long to wait for how much.
pub(crate) struct Ask<'a> {
    pub service: &'static str,
    pub word: &'a str,
    pub max_bytes: usize,
    pub timeout: Duration,
    /// What to say when the device does not offer the service to this one.
    pub not_agreed: &'static str,
}

/// Fails plainly when the device does not offer the service here or does not answer in time; an
/// empty answer is an error too.
pub(crate) async fn ask(bridge: &Bridge, peer: &str, ask: Ask<'_>) -> Result<Vec<u8>> {
    let run = async {
        let conn = bridge.connect_service(peer).await?;
        let (mut send, mut recv) = open_service(&conn, ask.service).await.map_err(|e| {
            if e.to_string().contains("no service called") {
                anyhow::anyhow!(ask.not_agreed)
            } else {
                e
            }
        })?;
        send.write_all(format!("{}\n", ask.word).as_bytes())
            .await
            .context("sending the ask")?;
        let body = recv
            .read_to_end(ask.max_bytes)
            .await
            .context("reading the answer")?;
        if body.is_empty() {
            bail!("that device could not say");
        }
        Ok(body)
    };
    tokio::time::timeout(ask.timeout, run)
        .await
        .context("the device did not answer in time")?
}
