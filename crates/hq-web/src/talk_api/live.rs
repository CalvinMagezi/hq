//! `GET /api/talk/live`: a whole talk run by this HQ, for a device that hears and speaks and has no
//! quick model of its own (the phone). The device sends the words it heard and what the person
//! pressed, and gets what to say and what to show. The model is one that a computer of the owner's
//! lends for the length of the talk (`hq_talk::loan`); without one there is no talk.
//!
//! The lines on the socket are those of `hq_talk`: an `event` or an `act` in, a `do` or a `show`
//! out, and `no` when the talk cannot begin. Sound is not among them.

use super::{Told, change_job, end, hand_line, keep, look_for, start, stop_job, wait_for_news};
use crate::WsState;
use crate::sign_out_watch::SignOutWatch;
use anyhow::Result;
use async_trait::async_trait;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::IntoResponse;
use futures::{SinkExt, StreamExt};
use hq_core::config::{HqConfig, TALK_SOCKET_SUFFIX};
use hq_talk::front::Summary;
use hq_talk::loan::{Borrowed, No, NotLent};
use hq_talk::session::{
    self, Act, Desk, FrontModel, Input, Job, Line, News, Setup, Shown, Stopped,
};
use hq_talk::timing::Timing;
use hq_talk::wire::{Command, Event};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

const LONGEST_LINE: usize = 64 * 1024;
/// A microphone nobody speaks into is closed after this long.
const SILENT_FOR: Duration = Duration::from_secs(3 * 60);
/// How long the computers are asked for a model. One that sleeps takes a while to say nothing.
const LEND_WITHIN: Duration = Duration::from_secs(8);

pub(crate) async fn live_handler(
    ws: WebSocketUpgrade,
    State(state): State<Arc<WsState>>,
    sign_out: SignOutWatch,
) -> impl IntoResponse {
    ws.max_message_size(LONGEST_LINE)
        .max_frame_size(LONGEST_LINE)
        .on_upgrade(move |socket| async move {
            let (say, said) = unbounded_channel();
            let (tell, told) = unbounded_channel();
            let bridge = HqConfig::hq_dir().join("bridge");
            let talk = tokio::spawn(serve(state, bridge, said, tell));
            // A sign-out hangs up like a phone that went away: what was said is still saved.
            tokio::select! {
                _ = carry(socket, say, told) => {}
                _ = sign_out.signed_out() => {}
            }
            let _ = talk.await;
        })
}

/// Lines both ways until the device hangs up or the talk has told its end.
async fn carry(
    mut socket: WebSocket,
    say: UnboundedSender<String>,
    mut told: UnboundedReceiver<Value>,
) {
    loop {
        tokio::select! {
            line = told.recv() => match line {
                Some(line) => {
                    if socket.send(Message::Text(line.to_string().into())).await.is_err() {
                        return;
                    }
                }
                None => {
                    let _ = socket.close().await;
                    return;
                }
            },
            line = socket.next() => match line {
                Some(Ok(Message::Text(line))) => {
                    let _ = say.send(line.to_string());
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => return,
                Some(Ok(_)) => {}
            },
        }
    }
}

/// One talk. `said` is what the device sends; when it closes, the device is gone and the talk ends.
async fn serve(
    state: Arc<WsState>,
    bridge: PathBuf,
    mut said: UnboundedReceiver<String>,
    tell: UnboundedSender<Value>,
) {
    let model = match borrow(&bridge).await {
        Ok(model) => Arc::new(model),
        Err(why) => {
            let _ = tell.send(json!({ "no": why }));
            return;
        }
    };
    let (id, known) = match start(&state) {
        Ok(begun) => begun,
        Err(e) => {
            tracing::warn!("a talk did not begin: {e:?}");
            let _ = tell.send(json!({ "no": "no_hq" }));
            return;
        }
    };
    let _ = tell.send(json!({ "on": id }));
    let _ = model.warm(&known).await;

    let (input, inputs) = unbounded_channel();
    let (orders, mut commands) = unbounded_channel();
    let (show, mut shown) = unbounded_channel::<Shown>();
    let setup = Setup {
        known,
        timing: Timing::default(),
        silent_for: SILENT_FOR,
    };
    let desk = Arc::new(LocalDesk {
        state,
        id,
        told: Mutex::default(),
    });
    let talk = tokio::spawn(session::run(setup, model, desk, inputs, orders, show));
    let (mut listening, mut speaking) = (true, true);
    loop {
        tokio::select! {
            line = said.recv(), if listening => match line {
                Some(line) => {
                    if let Some(what) = read(&line) {
                        let _ = input.send(what);
                    }
                }
                None => {
                    listening = false;
                    let _ = input.send(Input::Act(Act::End));
                }
            },
            command = commands.recv(), if speaking => match command {
                Some(command) => {
                    let _ = tell.send(told_to_say(&command));
                }
                None => speaking = false,
            },
            // Its last word is how the talk ended, after which the channel closes.
            what = shown.recv() => match what {
                Some(what) => {
                    let _ = tell.send(json!(what));
                }
                None => break,
            },
        }
    }
    let _ = talk.await;
}

/// A command as the device gets it. A line to say comes with the words as they are read out, so the
/// rules for figures, times and links are in one place.
fn told_to_say(command: &Command) -> Value {
    let mut line = json!(command);
    if let Command::Say { text, .. } = command {
        line["aloud"] = json!(hq_talk::words::spoken(text));
    }
    line
}

fn read(line: &str) -> Option<Input> {
    let line: Value = serde_json::from_str(line).ok()?;
    let what = if line.get("event").is_some() {
        serde_json::from_value::<Event>(line).map(Input::Voice)
    } else {
        serde_json::from_value::<Act>(line).map(Input::Act)
    };
    what.inspect_err(|e| tracing::debug!("a line of a talk was not read: {e}"))
        .ok()
}

/// The quick model of whichever of the owner's computers lends one first.
async fn borrow(bridge: &Path) -> Result<Borrowed, &'static str> {
    let mut asks: futures::stream::FuturesUnordered<_> = sockets(bridge)
        .into_iter()
        .map(|socket| async move {
            let ask = async {
                let stream = connect(&socket)
                    .await
                    .map_err(|e| NotLent::Away(e.into()))?;
                Borrowed::open(stream).await
            };
            tokio::time::timeout(LEND_WITHIN, ask)
                .await
                .unwrap_or_else(|late| Err(NotLent::Away(late.into())))
        })
        .collect();
    // The reason that helps most: a computer that answered says more than one that did not.
    let mut why = "no_lender";
    while let Some(asked) = asks.next().await {
        match asked {
            Ok(model) => return Ok(model),
            Err(NotLent::No(No::Busy)) => why = "busy",
            Err(NotLent::No(No::NoModel)) if why == "no_lender" => why = "no_model",
            Err(NotLent::No(No::Version)) if why == "no_lender" => why = "version",
            Err(NotLent::No(_)) => {}
            Err(NotLent::Away(e)) => tracing::debug!("a computer lends no model: {e:#}"),
        }
    }
    Err(why)
}

/// The bridge keeps one socket for each computer this HQ set up.
fn sockets(bridge: &Path) -> Vec<PathBuf> {
    let Ok(all) = std::fs::read_dir(bridge) else {
        return Vec::new();
    };
    all.flatten()
        .filter(|f| {
            let name = f.file_name();
            name.to_str()
                .is_some_and(|name| name.ends_with(TALK_SOCKET_SUFFIX))
        })
        .map(|f| f.path())
        .collect()
}

#[cfg(unix)]
async fn connect(socket: &Path) -> std::io::Result<tokio::net::UnixStream> {
    tokio::net::UnixStream::connect(socket).await
}

#[cfg(not(unix))]
async fn connect(_socket: &Path) -> std::io::Result<tokio::io::DuplexStream> {
    Err(std::io::Error::other("a lent model needs a unix socket"))
}

/// HQ's side of the talk, in the same process.
struct LocalDesk {
    state: Arc<WsState>,
    id: String,
    /// What the last news brought, told as arrived when the next is asked for.
    told: Mutex<Vec<Told>>,
}

#[async_trait]
impl Desk for LocalDesk {
    async fn keep(&self, lines: Vec<Line>) -> Result<()> {
        Ok(keep(&self.state, &self.id, &lines)?)
    }

    async fn look(&self, words: &str) -> Result<String> {
        Ok(look_for(&self.state, &self.id, words).await?)
    }

    async fn hand(&self, line: u64) -> Result<Job> {
        Ok(hand_line(&self.state, &self.id, line as i64).await?)
    }

    async fn stop(&self, job: &str) -> Result<Stopped> {
        Ok(stop_job(&self.state, &self.id, job).await?)
    }

    async fn change(&self, job: &str, line: u64) -> Result<Job> {
        Ok(change_job(&self.state, &self.id, job, line as i64).await?)
    }

    async fn news(&self) -> Result<Vec<News>> {
        loop {
            let told = std::mem::take(&mut *self.told.lock().unwrap());
            let news = wait_for_news(&self.state, &self.id, &told, super::LONGEST_WAIT).await?;
            if !news.is_empty() {
                *self.told.lock().unwrap() = news
                    .iter()
                    .map(|n| Told {
                        job: n.job.clone(),
                        came: n.came,
                    })
                    .collect();
                return Ok(news);
            }
        }
    }

    async fn close(&self, summary: Summary) -> Result<()> {
        end(&self.state, &self.id, &summary)?;
        Ok(())
    }
}

#[cfg(all(test, unix))]
#[path = "live_tests.rs"]
mod tests;
