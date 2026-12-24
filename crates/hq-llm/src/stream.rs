//! What every streamed reply shares, whichever wire it comes over: reading the bytes, noticing a
//! dead link, and asking again when a reply broke before it said anything.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use futures::StreamExt;
use tokio_stream::wrappers::ReceiverStream;

use crate::provider::{ChunkStream, LlmError, StreamChunk};

/// The shared client's 300 s total timeout would cut a long reply in the middle, so a stream gets
/// its own bound, the same as the chat turn timeout.
const STREAM_TOTAL_TIMEOUT: Duration = Duration::from_secs(6 * 60 * 60);

/// Turns one wire's `data:` payloads into chunks.
pub(crate) trait Decoder: Send + 'static {
    /// Handle one payload. An `Err` ends the stream.
    fn payload(&mut self, data: &str) -> Result<Vec<StreamChunk>>;

    /// The reply is complete and nothing more is worth reading.
    fn finished(&self) -> bool;

    /// The connection closed, or failed with `cause`, before [`Self::finished`]. Returns the last
    /// chunks when what arrived is a whole reply, else the error that says it was cut.
    fn closed(&mut self, cause: Option<LlmError>) -> Result<Vec<StreamChunk>>;
}

/// Send a request whose answer will be streamed. `wait` bounds the time to the response headers:
/// `None` for a server on this machine or network, where a model may read a long prompt for
/// minutes before it answers at all.
pub(crate) async fn send(
    request: reqwest::RequestBuilder,
    wait: Option<Duration>,
) -> Result<reqwest::Response, LlmError> {
    let request = request.timeout(STREAM_TOTAL_TIMEOUT);
    let sent = match wait {
        Some(wait) => crate::http::send_within(request, wait)
            .await
            .map_err(crate::http::Stalled::into_error)?,
        None => request.send().await,
    };
    let response = sent.map_err(|e| LlmError::from_request_error(&e))?;
    crate::warm::replied_from(response.url());
    Ok(response)
}

/// Read an SSE response on a task and hand its chunks over a bounded channel, so a slow reader
/// slows the transport. `idle` is how long the link may be silent before it counts as dead.
///
/// The reader stops as soon as the receiver is dropped (Stop, a timeout, a finished turn), which
/// closes the connection: racing `tx.closed()` against every read is what makes that immediate
/// even when the server sends nothing.
pub(crate) fn pump(
    resp: reqwest::Response,
    idle: Option<Duration>,
    mut decoder: impl Decoder,
) -> ChunkStream {
    let (tx, rx) = tokio::sync::mpsc::channel::<Result<StreamChunk>>(64);
    tokio::spawn(async move {
        let mut bytes = resp.bytes_stream();
        let mut buf: Vec<u8> = Vec::new();
        let cause = loop {
            let next = async {
                match idle {
                    Some(idle) => crate::http::next_within(&mut bytes, idle).await,
                    None => Ok(bytes.next().await),
                }
            };
            let next = tokio::select! {
                biased;
                _ = tx.closed() => return,
                next = next => next,
            };
            match next {
                Ok(Some(Ok(more))) => buf.extend_from_slice(&more),
                Ok(Some(Err(e))) => break Some(LlmError::from_request_error(&e)),
                Ok(None) => break None,
                Err(stalled) => break Some(stalled.into_error()),
            }
            // Whole lines only: a frame, or a character, may be split across reads.
            let mut read = 0;
            while let Some(len) = buf[read..].iter().position(|&b| b == b'\n') {
                let line = String::from_utf8_lossy(&buf[read..read + len]);
                read += len + 1;
                let Some(data) = line.trim().strip_prefix("data:").map(str::trim) else {
                    continue;
                };
                if data.is_empty() {
                    continue;
                }
                if !forward(&tx, decoder.payload(data)).await || decoder.finished() {
                    return;
                }
            }
            buf.drain(..read);
        };
        forward(&tx, decoder.closed(cause)).await;
    });
    Box::pin(ReceiverStream::new(rx))
}

/// Pass chunks on. False when the stream is over: the reader left, or the error was the last item.
async fn forward(
    tx: &tokio::sync::mpsc::Sender<Result<StreamChunk>>,
    chunks: Result<Vec<StreamChunk>>,
) -> bool {
    match chunks {
        Ok(chunks) => {
            for chunk in chunks {
                if tx.send(Ok(chunk)).await.is_err() {
                    return false;
                }
            }
            true
        }
        Err(e) => {
            let _ = tx.send(Err(e)).await;
            false
        }
    }
}

// ─── Asking again ───────────────────────────────────────────────────────────

/// Most times one call is sent again after a failure that another try may fix.
const MAX_RETRIES: u32 = 2;

/// A call that already took this long gets one more try, not two: three stalls in a row would
/// leave the owner looking at nothing for minutes.
const SLOW_FAILURE: Duration = Duration::from_secs(30);

/// The longest wait a provider may ask for that is still worth sitting out. Past it, another
/// backend answers sooner.
const LONGEST_WAIT: Duration = Duration::from_secs(10);

/// How long to wait before sending the same request again, or `None` when another try would not
/// help: a refusal, a bad key, a prompt that is too long.
fn retry_wait(error: &anyhow::Error, retries: u32) -> Option<Duration> {
    let step = |first_ms: u64| Duration::from_millis(first_ms << (2 * retries));
    match error.downcast_ref::<LlmError>()? {
        LlmError::Network(_) | LlmError::ServerError { .. } => Some(step(300)),
        LlmError::Overloaded => Some(step(1_000)),
        LlmError::RateLimit { retry_after } => {
            let wait = retry_after.unwrap_or_else(|| step(1_000));
            (wait <= LONGEST_WAIT).then_some(wait)
        }
        LlmError::Auth { .. }
        | LlmError::Refused { .. }
        | LlmError::ContextOverflow { .. }
        | LlmError::Other(_) => None,
    }
}

/// Counts the tries one call has left.
struct Retries {
    used: u32,
    started: Instant,
}

impl Retries {
    fn new() -> Self {
        Self {
            used: 0,
            started: Instant::now(),
        }
    }

    /// Wait before another try. False when there is none: `error` is then the answer.
    async fn again(&mut self, error: &anyhow::Error) -> bool {
        let slow = self.started.elapsed() > SLOW_FAILURE;
        let allowed = if slow { 1 } else { MAX_RETRIES };
        if self.used >= allowed {
            return false;
        }
        let Some(wait) = retry_wait(error, self.used) else {
            return false;
        };
        tracing::warn!(error = %error, wait_ms = wait.as_millis() as u64, "model call failed before it answered, trying again");
        self.used += 1;
        tokio::time::sleep(wait).await;
        true
    }
}

/// Run a buffered call, sending it again after a failure another try may fix.
pub(crate) async fn retried<T, Fut>(mut call: impl FnMut() -> Fut) -> Result<T>
where
    Fut: Future<Output = Result<T>>,
{
    let mut retries = Retries::new();
    loop {
        match call().await {
            Ok(done) => return Ok(done),
            Err(e) => {
                if !retries.again(&e).await {
                    return Err(e);
                }
            }
        }
    }
}

/// Opens one attempt at a streamed reply.
pub(crate) type Open =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Result<ChunkStream>> + Send>> + Send + Sync>;

/// Whether a chunk is part of the answer. Thinking is not: a reply that broke while the model was
/// still thinking has said nothing yet, so it can be asked for again.
fn is_answer(chunk: &StreamChunk) -> bool {
    match chunk {
        StreamChunk::Text(text) => !text.is_empty(),
        StreamChunk::ToolCallDelta { .. } => true,
        _ => false,
    }
}

/// Open a streamed reply, asking again when it fails to open or breaks before any of the answer
/// came. Once part of the answer is out, an error is the caller's: a second try would say the
/// beginning twice.
pub(crate) async fn open_retried(open: Open) -> Result<ChunkStream> {
    let mut retries = Retries::new();
    let mut stream = loop {
        match open().await {
            Ok(stream) => break stream,
            Err(e) => {
                if !retries.again(&e).await {
                    return Err(e);
                }
            }
        }
    };
    Ok(Box::pin(async_stream::stream! {
        let mut answered = false;
        while let Some(item) = stream.next().await {
            let error = match item {
                Ok(chunk) => {
                    answered |= is_answer(&chunk);
                    yield Ok(chunk);
                    continue;
                }
                Err(e) => e,
            };
            let mut last = error;
            loop {
                if answered || !retries.again(&last).await {
                    yield Err(last);
                    return;
                }
                match open().await {
                    Ok(again) => {
                        stream = again;
                        break;
                    }
                    Err(e) => last = e,
                }
            }
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    type Attempt = Result<Vec<Result<StreamChunk>>>;

    /// Opens the given attempts in order and counts how many were asked for.
    fn scripted(attempts: Vec<Attempt>) -> (Open, Arc<AtomicUsize>) {
        let opened = Arc::new(AtomicUsize::new(0));
        let count = opened.clone();
        let attempts = Arc::new(Mutex::new(std::collections::VecDeque::from(attempts)));
        let open: Open = Arc::new(move || {
            count.fetch_add(1, Ordering::Relaxed);
            let next = attempts.lock().unwrap().pop_front().expect("one more try");
            Box::pin(async move { Ok(Box::pin(tokio_stream::iter(next?)) as ChunkStream) })
        });
        (open, opened)
    }

    fn dropped() -> anyhow::Error {
        LlmError::Network("reset by peer".into()).into()
    }

    fn text(t: &str) -> Result<StreamChunk> {
        Ok(StreamChunk::Text(t.into()))
    }

    /// Counts the text of every payload and ends on `end`.
    #[derive(Default)]
    struct Echo {
        done: bool,
    }

    impl Decoder for Echo {
        fn payload(&mut self, data: &str) -> Result<Vec<StreamChunk>> {
            self.done = data == "end";
            Ok(vec![StreamChunk::Text(data.to_string())])
        }
        fn finished(&self) -> bool {
            self.done
        }
        fn closed(&mut self, cause: Option<LlmError>) -> Result<Vec<StreamChunk>> {
            Err(cause.unwrap_or(LlmError::Network("cut".into())).into())
        }
    }

    /// Serve `parts` one write at a time, then close the connection.
    async fn served(parts: Vec<Vec<u8>>) -> reqwest::Response {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let _ = sock.read(&mut [0u8; 4096]).await;
            let head = b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\n";
            sock.write_all(head).await.unwrap();
            for part in parts {
                sock.write_all(&part).await.unwrap();
                sock.flush().await.unwrap();
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        reqwest::get(format!("http://{addr}")).await.unwrap()
    }

    /// Frames and characters split anywhere across reads come out whole, comments and other
    /// fields are skipped, and nothing is read past the end.
    #[tokio::test]
    async fn frames_split_across_reads_come_out_whole() {
        let body = "event: x\r\ndata: caf\u{e9}\r\n\r\n: keep-alive\n\ndata:\ndata:two\n\ndata: end\n\ndata: late\n";
        let bytes = body.as_bytes();
        let split = bytes.iter().position(|&b| b == 0xc3).unwrap() + 1;
        let resp = served(vec![bytes[..split].to_vec(), bytes[split..].to_vec()]).await;
        let said: Vec<_> = pump(resp, None, Echo::default())
            .map(|c| match c {
                Ok(StreamChunk::Text(t)) => t,
                other => format!("{other:?}"),
            })
            .collect()
            .await;
        assert_eq!(said, ["caf\u{e9}", "two", "end"]);
    }

    #[tokio::test]
    async fn a_connection_that_closes_early_asks_the_decoder_what_that_means() {
        let resp = served(vec![b"data: one\n".to_vec()]).await;
        let items: Vec<_> = pump(resp, None, Echo::default()).collect().await;
        assert_eq!(items.len(), 2);
        assert_eq!(
            items[1].as_ref().unwrap_err().to_string(),
            "network error: cut"
        );
    }

    async fn read(open: Open) -> (String, Option<String>) {
        let mut said = String::new();
        let mut stream = match open_retried(open).await {
            Ok(stream) => stream,
            Err(e) => return (said, Some(e.to_string())),
        };
        while let Some(item) = stream.next().await {
            match item {
                Ok(StreamChunk::Text(t)) => said.push_str(&t),
                Ok(StreamChunk::Reasoning(t)) => said.push_str(&format!("({t})")),
                Ok(_) => {}
                Err(e) => return (said, Some(e.to_string())),
            }
        }
        (said, None)
    }

    #[tokio::test(start_paused = true)]
    async fn a_reply_that_broke_before_it_said_anything_is_asked_for_again() {
        let (open, opened) = scripted(vec![
            Err(dropped()),
            Ok(vec![Err(dropped())]),
            Ok(vec![text("hello"), Ok(StreamChunk::Done)]),
        ]);
        assert_eq!(read(open).await, ("hello".into(), None));
        assert_eq!(opened.load(Ordering::Relaxed), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn thinking_alone_does_not_stop_a_second_try() {
        let think = Ok(StreamChunk::Reasoning("hm".into()));
        let (open, _) = scripted(vec![
            Ok(vec![think, Err(dropped())]),
            Ok(vec![text("hello"), Ok(StreamChunk::Done)]),
        ]);
        assert_eq!(read(open).await, ("(hm)hello".into(), None));
    }

    #[tokio::test(start_paused = true)]
    async fn an_answer_that_has_begun_is_never_started_over() {
        let (open, opened) = scripted(vec![Ok(vec![text("hel"), Err(dropped())])]);
        let (said, error) = read(open).await;
        assert_eq!(said, "hel");
        assert!(error.is_some());
        assert_eq!(opened.load(Ordering::Relaxed), 1);
    }

    #[tokio::test(start_paused = true)]
    async fn it_gives_up_after_two_more_tries() {
        let (open, opened) = scripted((0..5).map(|_| Err(dropped())).collect());
        assert!(read(open).await.1.is_some());
        assert_eq!(opened.load(Ordering::Relaxed), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn a_refusal_is_not_repeated() {
        for error in [
            LlmError::Auth {
                status: 401,
                message: "no".into(),
            },
            LlmError::Refused {
                status: 400,
                message: "no".into(),
            },
            LlmError::ContextOverflow {
                message: "long".into(),
            },
            LlmError::RateLimit {
                retry_after: Some(Duration::from_secs(60)),
            },
        ] {
            let (open, opened) = scripted(vec![Err(error.into())]);
            assert!(read(open).await.1.is_some());
            assert_eq!(opened.load(Ordering::Relaxed), 1);
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_short_wait_the_provider_asked_for_is_kept() {
        let busy = LlmError::RateLimit {
            retry_after: Some(Duration::from_secs(4)),
        };
        let (open, _) = scripted(vec![Err(busy.into()), Ok(vec![text("ok")])]);
        let started = tokio::time::Instant::now();
        assert_eq!(read(open).await.0, "ok");
        assert_eq!(started.elapsed().as_secs(), 4);
    }
}
