//! The quick model lent to a talk on the owner's phone: this Mac thinks while the phone hears and
//! speaks. Off until the owner turns it on in the talk window. Then a socket only this user can
//! open is there, the bridge leads this Mac's hubs to it and nobody else, and each connection is
//! one talk (`hq_talk::loan`). It answers with words: it cannot be asked for anything else, and
//! nothing is lent while no talk is going on.

use super::Talks;
use super::model::{self, Found, Ollama};
use hq_core::config::TALK_MODEL_SOCKET;
use hq_talk::loan::{self, No};
use hq_talk::session::FrontModel;
use std::path::Path;
use std::sync::Arc;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

/// The open door. Dropping it ends the talks that use it and takes the socket away.
pub(super) struct Lending(tokio::task::AbortHandle, std::path::PathBuf);

impl Drop for Lending {
    fn drop(&mut self) {
        self.0.abort();
        let _ = std::fs::remove_file(&self.1);
    }
}

/// Opens the door in `bridge_dir`, for the models of `server`.
#[cfg(unix)]
pub(super) fn open(
    talks: Arc<Talks>,
    bridge_dir: &Path,
    server: String,
) -> std::io::Result<Lending> {
    let socket = bridge_dir.join(TALK_MODEL_SOCKET);
    let listener = hq_core::fs_private::bind_private_socket(&socket, true)?;
    let task = tokio::spawn(async move {
        // One talk at a time. The talks end with this task.
        let free = Arc::new(Semaphore::new(1));
        let mut going = JoinSet::new();
        loop {
            tokio::select! {
                stream = listener.accept() => {
                    let Ok((stream, _)) = stream else {
                        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                        continue;
                    };
                    let (talks, server, free) = (talks.clone(), server.clone(), free.clone());
                    going.spawn(async move {
                        let turn = free.try_acquire();
                        let model = match turn {
                            Ok(_) if !talks.going() => pick(&talks, &server).await,
                            _ => Err(No::Busy),
                        };
                        if let Err(e) = loan::lend(stream, model).await {
                            tracing::debug!("a talk with this computer's model ended: {e:#}");
                        }
                    });
                }
                Some(_) = going.join_next() => {}
            }
        }
    });
    Ok(Lending(task.abort_handle(), socket))
}

#[cfg(not(unix))]
pub(super) fn open(_: Arc<Talks>, _: &Path, _: String) -> std::io::Result<Lending> {
    Err(std::io::Error::other("lending needs a unix socket"))
}

/// The model the talks of this Mac use.
async fn pick(talks: &Talks, server: &str) -> Result<(String, Arc<dyn FrontModel>), No> {
    match model::find(server, talks.choices().model.as_deref()).await {
        Found::Model(name) => match Ollama::new(server, name.clone()) {
            Ok(model) => Ok((name, Arc::new(model))),
            Err(_) => Err(No::NoModel),
        },
        Found::None | Found::NoServer => Err(No::NoModel),
    }
}
