//! One computer's quick model, lent to a talk that happens somewhere else: the Mac thinks while the
//! phone hears and speaks. One connection is one talk. While it is open the model answers what the
//! talk asks, and when it closes the loan is over, so nothing is lent between talks.
//!
//! Each side sends one JSON object per line. The borrower can ask for words and nothing else: it
//! does not choose the model, list others, or reach the model server.
//!
//! ```text
//! talk      {"ask":"hello","v":1}          model   {"say":"hello","v":1,"model":"..."}
//!           {"ask":"warm","known":"..."}           {"say":"no","why":"busy"}
//!           {"ask":"write","n":4,"messages":[..]}  {"say":"more","n":4,"text":"Hi"}
//!           {"ask":"stop","n":4}                   {"say":"done","n":4} or {"say":"failed","n":4}
//! ```

use crate::front::Message;
use crate::session::FrontModel;
use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use futures::stream::{self, BoxStream, StreamExt};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::task::JoinHandle;
use tokio::time::timeout;

pub const VERSION: u16 = 1;
/// The longest line either side reads. A talk's messages are far shorter.
const LONGEST_LINE: u64 = 256 * 1024;
const MOST_MESSAGES: usize = 64;
/// How long either side waits for the other's first line.
const HELLO_WITHIN: Duration = Duration::from_secs(5);

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "ask", rename_all = "snake_case")]
enum Ask {
    Hello { v: u16 },
    Warm { known: String },
    Write { n: u64, messages: Vec<Message> },
    Stop { n: u64 },
}

/// Why a model is not lent now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum No {
    /// It is in a talk already.
    Busy,
    /// There is no quick model on that computer.
    NoModel,
    /// The two builds do not speak the same version.
    Version,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "say", rename_all = "snake_case")]
enum Say {
    Hello { v: u16, model: String },
    No { why: No },
    More { n: u64, text: String },
    Done { n: u64 },
    Failed { n: u64 },
}

struct Lines<R> {
    from: BufReader<R>,
    rest: Vec<u8>,
}

impl<R: AsyncRead + Unpin> Lines<R> {
    fn new(from: R) -> Self {
        Self {
            from: BufReader::new(from),
            rest: Vec::new(),
        }
    }

    /// The next line, or `None` once the other side is gone. Dropped halfway, it goes on where it
    /// was.
    async fn next<T: for<'a> Deserialize<'a>>(&mut self) -> Result<Option<T>> {
        let room = (LONGEST_LINE + 1).saturating_sub(self.rest.len() as u64);
        (&mut self.from)
            .take(room)
            .read_until(b'\n', &mut self.rest)
            .await?;
        if self.rest.last() != Some(&b'\n') {
            if self.rest.len() as u64 > LONGEST_LINE {
                bail!("a line longer than a talk needs");
            }
            return Ok(None);
        }
        let line = std::mem::take(&mut self.rest);
        Ok(Some(
            serde_json::from_slice(&line).context("not a line of a loan")?,
        ))
    }
}

async fn send<W: AsyncWrite + Unpin>(to: &mut W, what: &impl Serialize) -> Result<()> {
    let mut line = serde_json::to_vec(what)?;
    line.push(b'\n');
    to.write_all(&line).await?;
    to.flush().await?;
    Ok(())
}

/// The lending side: answers one talk with `model` (its name and itself) until the talk is over.
pub async fn lend<S>(stream: S, model: Result<(String, Arc<dyn FrontModel>), No>) -> Result<()>
where
    S: AsyncRead + AsyncWrite + Send,
{
    let (from, mut to) = tokio::io::split(stream);
    let mut asks = Lines::new(from);
    let hello = timeout(HELLO_WITHIN, asks.next()).await??;
    let model = match hello {
        Some(Ask::Hello { v: VERSION }) => model,
        Some(Ask::Hello { .. }) => Err(No::Version),
        _ => bail!("a loan begins with a hello"),
    };
    let (name, model) = match model {
        Ok(model) => model,
        Err(why) => return send(&mut to, &Say::No { why }).await,
    };
    let hello = Say::Hello {
        v: VERSION,
        model: name,
    };
    send(&mut to, &hello).await?;

    let (say, mut said) = unbounded_channel::<Say>();
    let mut writing = Writing(None);
    loop {
        tokio::select! {
            Some(what) = said.recv() => send(&mut to, &what).await?,
            ask = asks.next::<Ask>() => match ask? {
                None => return Ok(()),
                Some(Ask::Hello { .. }) => bail!("a second hello"),
                Some(Ask::Warm { known }) => {
                    let model = model.clone();
                    tokio::spawn(async move {
                        if let Err(e) = model.warm(&known).await {
                            tracing::debug!("the lent model was not loaded early: {e:#}");
                        }
                    });
                }
                Some(Ask::Write { n, messages }) => {
                    if messages.len() > MOST_MESSAGES {
                        bail!("more messages than a talk has");
                    }
                    writing.now(n, tokio::spawn(write(model.clone(), n, messages, say.clone())));
                }
                Some(Ask::Stop { n }) => writing.stop(n),
            },
        }
    }
}

/// The answer being written. There is one at a time, and it ends with the loan.
struct Writing(Option<(u64, JoinHandle<()>)>);

impl Writing {
    fn now(&mut self, n: u64, task: JoinHandle<()>) {
        if let Some((_, old)) = self.0.replace((n, task)) {
            old.abort();
        }
    }

    fn stop(&mut self, n: u64) {
        if self.0.as_ref().is_some_and(|(now, _)| *now == n)
            && let Some((_, task)) = self.0.take()
        {
            task.abort();
        }
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        if let Some((_, task)) = self.0.take() {
            task.abort();
        }
    }
}

async fn write(
    model: Arc<dyn FrontModel>,
    n: u64,
    messages: Vec<Message>,
    say: UnboundedSender<Say>,
) {
    let all = async {
        let mut words = model.write(messages).await?;
        while let Some(text) = words.next().await {
            let _ = say.send(Say::More { n, text: text? });
        }
        anyhow::Ok(())
    };
    let end = match all.await {
        Ok(()) => Say::Done { n },
        Err(e) => {
            tracing::debug!("the lent model gave no answer: {e:#}");
            Say::Failed { n }
        }
    };
    let _ = say.send(end);
}

type Words = UnboundedSender<Result<String>>;

enum Order {
    Ask(Ask),
    /// Ask for an answer and pass its words on.
    Write(u64, Vec<Message>, Words),
}

/// A model on another computer, for the length of one talk. Dropping it gives it back.
pub struct Borrowed {
    model: String,
    orders: UnboundedSender<Order>,
    count: AtomicU64,
}

#[derive(Debug)]
pub enum NotLent {
    No(No),
    /// Nobody answered: the computer is away, or it does not lend.
    Away(anyhow::Error),
}

impl Borrowed {
    pub async fn open<S>(stream: S) -> Result<Self, NotLent>
    where
        S: AsyncRead + AsyncWrite + Send + 'static,
    {
        let (from, mut to) = tokio::io::split(stream);
        let mut says = Lines::new(from);
        let greet = async {
            send(&mut to, &Ask::Hello { v: VERSION }).await?;
            says.next().await?.context("it hung up")
        };
        let answer = match timeout(HELLO_WITHIN, greet).await {
            Ok(answer) => answer.map_err(NotLent::Away)?,
            Err(late) => return Err(NotLent::Away(late.into())),
        };
        let model = match answer {
            Say::Hello { model, .. } => model,
            Say::No { why } => return Err(NotLent::No(why)),
            _ => return Err(NotLent::Away(anyhow::anyhow!("not a loan"))),
        };
        let (orders, asked) = unbounded_channel();
        tokio::spawn(async move {
            if let Err(e) = carry(says, to, asked).await {
                tracing::debug!("a lent model went away: {e:#}");
            }
        });
        Ok(Self {
            model,
            orders,
            count: AtomicU64::new(1),
        })
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    /// Whether the other computer is still there.
    pub fn is_here(&self) -> bool {
        !self.orders.is_closed()
    }
}

/// Carries lines both ways until either side is gone. The talk's words end with an error then.
async fn carry<R, W>(
    mut says: Lines<R>,
    mut to: W,
    mut asked: UnboundedReceiver<Order>,
) -> Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut now: Option<(u64, Words)> = None;
    loop {
        tokio::select! {
            order = asked.recv() => match order {
                None => return Ok(()),
                Some(Order::Ask(ask)) => send(&mut to, &ask).await?,
                Some(Order::Write(n, messages, words)) => {
                    now = Some((n, words));
                    send(&mut to, &Ask::Write { n, messages }).await?;
                }
            },
            say = says.next::<Say>() => {
                let say = match say {
                    Ok(Some(say)) => say,
                    gone => {
                        if let Some((_, words)) = now {
                            let _ = words.send(Err(anyhow::anyhow!("the lent model went away")));
                        }
                        return gone.map(|_| ());
                    }
                };
                let for_now = |n: u64| now.as_ref().filter(|(at, _)| *at == n);
                match say {
                    Say::More { n, text } => {
                        // Nobody reads this answer any more, so the model can stop.
                        if for_now(n).is_some_and(|(_, words)| words.send(Ok(text)).is_err()) {
                            now = None;
                            send(&mut to, &Ask::Stop { n }).await?;
                        }
                    }
                    Say::Done { n } if for_now(n).is_some() => now = None,
                    Say::Failed { n } => {
                        if let Some((_, words)) = for_now(n) {
                            let _ = words.send(Err(anyhow::anyhow!("the lent model gave up")));
                            now = None;
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

#[async_trait]
impl FrontModel for Borrowed {
    async fn write(&self, messages: Vec<Message>) -> Result<BoxStream<'static, Result<String>>> {
        let (words, read) = unbounded_channel();
        let n = self.count.fetch_add(1, Ordering::Relaxed);
        self.orders
            .send(Order::Write(n, messages, words))
            .ok()
            .context("the lent model went away")?;
        let read = stream::unfold(read, |mut read| async move {
            read.recv().await.map(|words| (words, read))
        });
        Ok(read.boxed())
    }

    async fn warm(&self, known: &str) -> Result<()> {
        let known = known.to_string();
        self.orders
            .send(Order::Ask(Ask::Warm { known }))
            .ok()
            .context("the lent model went away")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::front::Role;
    use std::sync::Mutex;
    use tokio::io::{DuplexStream, duplex};

    /// Says each word of the last message, then waits for ever when that ends with "...".
    #[derive(Default)]
    struct Echo {
        warmed: Mutex<Vec<String>>,
        /// Alive as long as the answer it is part of.
        writing: Arc<()>,
    }

    #[async_trait]
    impl FrontModel for Echo {
        async fn write(
            &self,
            messages: Vec<Message>,
        ) -> Result<BoxStream<'static, Result<String>>> {
            let text = messages.last().unwrap().content.clone();
            if text == "fail" {
                bail!("no");
            }
            let alive = self.writing.clone();
            let goes_on = text.ends_with("...");
            let words: Vec<_> = text.split(' ').map(|w| Ok(w.to_string())).collect();
            let words = match goes_on {
                true => stream::iter(words).chain(stream::pending()).boxed(),
                false => stream::iter(words).boxed(),
            };
            let words = words.map(move |w| {
                let _alive = &alive;
                w
            });
            Ok(words.boxed())
        }

        async fn warm(&self, known: &str) -> Result<()> {
            self.warmed.lock().unwrap().push(known.into());
            Ok(())
        }
    }

    fn lent(model: &Arc<Echo>) -> (DuplexStream, JoinHandle<Result<()>>) {
        let (here, there) = duplex(4096);
        let model: Arc<dyn FrontModel> = model.clone();
        let task = tokio::spawn(lend(there, Ok(("small".into(), model))));
        (here, task)
    }

    fn ask(text: &str) -> Vec<Message> {
        vec![Message::new(Role::User, text)]
    }

    async fn all(model: &Borrowed, text: &str) -> Result<Vec<String>> {
        let words = model.write(ask(text)).await?;
        words.collect::<Vec<_>>().await.into_iter().collect()
    }

    async fn soon(is: impl Fn() -> bool) {
        for _ in 0..200 {
            if is() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("it never came");
    }

    #[tokio::test]
    async fn a_lent_model_answers_as_if_it_were_here() {
        let echo = Arc::new(Echo::default());
        let (here, lending) = lent(&echo);
        let model = Borrowed::open(here).await.unwrap();
        assert_eq!(model.model(), "small");
        model.warm("Monday").await.unwrap();
        assert_eq!(all(&model, "one two").await.unwrap(), ["one", "two"]);
        assert!(all(&model, "fail").await.is_err());
        assert_eq!(all(&model, "three").await.unwrap(), ["three"]);
        assert_eq!(*echo.warmed.lock().unwrap(), ["Monday"]);
        drop(model);
        lending.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn an_answer_nobody_waits_for_is_stopped() {
        let echo = Arc::new(Echo::default());
        let (here, _lending) = lent(&echo);
        let model = Borrowed::open(here).await.unwrap();
        let mut words = model.write(ask("on and on...")).await.unwrap();
        assert_eq!(words.next().await.unwrap().unwrap(), "on");
        assert_eq!(Arc::strong_count(&echo.writing), 2);
        // The next question ends the answer before it.
        assert_eq!(all(&model, "new").await.unwrap(), ["new"]);
        soon(|| Arc::strong_count(&echo.writing) == 1).await;
    }

    #[tokio::test]
    async fn the_end_of_the_talk_ends_the_loan_and_what_was_being_written() {
        let echo = Arc::new(Echo::default());
        let (here, lending) = lent(&echo);
        let model = Borrowed::open(here).await.unwrap();
        let mut words = model.write(ask("on...")).await.unwrap();
        words.next().await.unwrap().unwrap();
        drop(model);
        lending.await.unwrap().unwrap();
        soon(|| Arc::strong_count(&echo.writing) == 1).await;
    }

    #[tokio::test]
    async fn a_computer_that_goes_away_ends_the_answer_with_an_error() {
        let echo = Arc::new(Echo::default());
        let (here, lending) = lent(&echo);
        let model = Borrowed::open(here).await.unwrap();
        let mut words = model.write(ask("on...")).await.unwrap();
        words.next().await.unwrap().unwrap();
        lending.abort();
        assert!(words.next().await.unwrap().is_err());
        soon(|| !model.is_here()).await;
        assert!(model.write(ask("more")).await.is_err());
    }

    #[tokio::test]
    async fn a_busy_computer_says_so_and_lends_nothing() {
        let (here, there) = duplex(4096);
        tokio::spawn(lend(there, Err(No::Busy)));
        let refused = Borrowed::open(here).await.err();
        assert!(matches!(refused, Some(NotLent::No(No::Busy))));
    }

    #[tokio::test]
    async fn only_words_can_be_asked_for() {
        let echo = Arc::new(Echo::default());
        for bad in [
            "{\"ask\":\"hello\",\"v\":1}\n{\"ask\":\"pull\",\"model\":\"x\"}\n",
            "{\"ask\":\"warm\",\"known\":\"\"}\n",
            "GET /api/tags HTTP/1.1\r\n",
        ] {
            let (mut here, lending) = lent(&echo);
            here.write_all(bad.as_bytes()).await.unwrap();
            assert!(lending.await.unwrap().is_err(), "{bad}");
        }
        let (mut here, lending) = lent(&echo);
        let long = vec![b'a'; LONGEST_LINE as usize + 10];
        let _ = here.write_all(&long).await;
        assert!(lending.await.unwrap().is_err());
    }
}
