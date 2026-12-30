//! One answer over a line that comes and goes, as mobile data does.
//!
//! A request that hangs is asked again over a connection of its own while the first one is still
//! given its chance, and whichever begins first is the answer. An answer that stops half way is
//! asked for from where it stopped. When nothing gets through at all, [`NoLine`] says so, and the
//! talk tells the person and keeps the question.

use anyhow::Result;
use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::{BoxStream, FuturesUnordered};
use hq_llm::provider::LlmError;
use hq_talk::session::NoLine;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::task::JoinSet;
use tokio::time::{Instant, sleep_until, timeout};

pub(super) type Words = BoxStream<'static, Result<String>>;

/// Requests for one answer that may be on their way at once. Each may cost the owner something.
const AT_ONCE: usize = 3;
/// How often an answer that broke off is gone on with.
const GOES_ON: usize = 3;
/// Before the next try when the last one failed at once, as it does without any signal.
const PAUSE: Duration = Duration::from_millis(700);

/// Asks the provider.
#[async_trait]
pub(super) trait Asks: Send + Sync + 'static {
    /// Asks for the answer, or for the rest of it when `so_far` was already written. `fresh` asks
    /// over a new connection, since the one in use may be dead without saying so.
    async fn ask(&self, so_far: &str, fresh: bool) -> Result<Words>;

    /// The first word came after this long.
    fn began(&self, _after: Duration) {}
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Patience {
    /// No word by then: ask again beside the first request.
    pub again: Duration,
    /// Nothing more of an answer for this long: the line is gone.
    pub stalled: Duration,
    /// Every try failed at once for this long: there is no signal.
    pub hopeless: Duration,
    /// No word by then, whatever is still on its way.
    pub give_up: Duration,
}

impl Patience {
    /// For a line on which first words usually take `usual`.
    pub(super) fn on(usual: Option<Duration>) -> Self {
        let again = usual.map_or(Duration::from_secs(4), |usual| {
            (usual * 2).clamp(Duration::from_millis(2_500), Duration::from_secs(7))
        });
        Self {
            again,
            stalled: Duration::from_secs(4),
            hopeless: Duration::from_secs(5),
            give_up: Duration::from_secs(18),
        }
    }
}

/// Whether the line failed, and not the provider or the request.
fn line_failed(e: &anyhow::Error) -> bool {
    matches!(e.downcast_ref(), Some(LlmError::Network(_)))
}

/// The answer, in pieces that end between two words, so that a new request can go on from there.
/// Dropping it stops everything that is under way.
pub(super) fn steady(asks: Arc<dyn Asks>, patience: Patience) -> Words {
    let (tell, told) = unbounded_channel();
    let mut work = JoinSet::new();
    work.spawn(async move {
        if let Err(e) = answer(asks, patience, &tell).await {
            let _ = tell.send(Err(e));
        }
    });
    futures::stream::unfold((told, work), |(mut told, work)| async move {
        told.recv().await.map(|word| (word, (told, work)))
    })
    .boxed()
}

async fn answer(
    asks: Arc<dyn Asks>,
    patience: Patience,
    tell: &UnboundedSender<Result<String>>,
) -> Result<()> {
    let mut so_far = String::new();
    for part in 0..=GOES_ON {
        let from = Instant::now();
        let Some((first, mut rest)) = first_word(&asks, &so_far, part > 0, patience).await? else {
            return Ok(());
        };
        let mut open = if part == 0 {
            asks.began(from.elapsed());
            first
        } else {
            first.trim_start().to_string()
        };
        loop {
            // The last word may be half a word, so it waits for what follows it.
            let whole = open.rfind(char::is_whitespace).map_or(0, |at| {
                at + open[at..].chars().next().map_or(1, char::len_utf8)
            });
            if whole > 0 {
                let words: String = open.drain(..whole).collect();
                so_far.push_str(&words);
                let _ = tell.send(Ok(words));
            }
            match timeout(patience.stalled, rest.next()).await {
                Ok(Some(Ok(more))) => open.push_str(&more),
                Ok(None) => {
                    if !open.is_empty() {
                        let _ = tell.send(Ok(open));
                    }
                    return Ok(());
                }
                Ok(Some(Err(e))) if !line_failed(&e) => return Err(e),
                Ok(Some(Err(_))) | Err(_) => break,
            }
        }
        tracing::info!("an answer in a talk broke off, asking for the rest of it");
    }
    Err(NoLine.into())
}

/// The first piece of an answer with the rest of it, from whichever request begins first. Nothing
/// when the answer is empty.
async fn first_word(
    asks: &Arc<dyn Asks>,
    so_far: &str,
    fresh: bool,
    patience: Patience,
) -> Result<Option<(String, Words)>> {
    let attempt = |fresh: bool| async move {
        let mut words = asks.ask(so_far, fresh).await?;
        match words.next().await {
            Some(first) => Ok(Some((first?, words))),
            None => Ok(None),
        }
    };
    let from = Instant::now();
    let mut tries = FuturesUnordered::new();
    tries.push(attempt(fresh));
    let mut again = from + patience.again;
    loop {
        tokio::select! {
            Some(came) = tries.next() => match came {
                Ok(began) => return Ok(began),
                Err(e) if !line_failed(&e) => return Err(e),
                Err(_) if tries.is_empty() => {
                    if from.elapsed() >= patience.hopeless {
                        return Err(NoLine.into());
                    }
                    again = again.min(Instant::now() + PAUSE);
                }
                Err(_) => {}
            },
            () = sleep_until(again), if tries.len() < AT_ONCE => {
                tries.push(attempt(true));
                again = Instant::now() + patience.again;
            }
            () = sleep_until(from + patience.give_up) => return Err(NoLine.into()),
        }
    }
}

#[cfg(test)]
#[path = "steady_tests.rs"]
mod tests;
