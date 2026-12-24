//! Keeps the connection to the model open while the owner is looking at the chat.
//!
//! A pooled connection is dropped after 30 s without a request (see [`crate::http`]), which is less
//! than it takes to read a reply and type the next message. So a message usually opened a new one:
//! a name look-up, a TCP handshake and a TLS handshake before the model saw a byte, about two round
//! trips on a mobile link. While a screen says it is showing the chat (every 20 s), one small
//! request with no key and nothing of the chat keeps the connection in use.

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

/// A screen says it is showing the chat every 20 s. A longer silence than this means it was put
/// away, and the next word from one is the owner coming back.
const LOOKING_ENDED_AFTER: Duration = Duration::from_secs(45);
/// How long after the owner came back, or after the last reply, the connection is kept open. Past
/// it a chat left on screen costs nothing, so the radio is not woken for hours.
const STAY_WARM_FOR: Duration = Duration::from_secs(3 * 60);
/// A connection used this recently needs no help.
const NOT_WITHIN: Duration = Duration::from_secs(5);
/// How long an open connection has to answer before it is taken for dead.
const ANSWER_WITHIN: Duration = Duration::from_secs(8);

#[derive(Default)]
struct Warmth {
    /// The server the last reply came from.
    server: Option<String>,
    replied: Option<Instant>,
    asked: Option<Instant>,
    looked: Option<Instant>,
    came_back: Option<Instant>,
}

impl Warmth {
    const fn new() -> Self {
        Self {
            server: None,
            replied: None,
            asked: None,
            looked: None,
            came_back: None,
        }
    }

    fn replied(&mut self, server: String, now: Instant) {
        self.server = Some(server);
        self.replied = Some(now);
    }

    /// A screen is showing the chat. The server to send the small request to, if one is due.
    fn look(&mut self, now: Instant) -> Option<String> {
        let ago = |at: Option<Instant>| at.map(|at| now.saturating_duration_since(at));
        if ago(self.looked).is_none_or(|d| d > LOOKING_ENDED_AFTER) {
            self.came_back = Some(now);
        }
        self.looked = Some(now);
        let server = self.server.clone()?;
        let recent = |at| ago(at).is_some_and(|d| d <= STAY_WARM_FOR);
        if !recent(self.came_back) && !recent(self.replied) {
            return None;
        }
        let just_used = |at| ago(at).is_some_and(|d| d < NOT_WITHIN);
        if just_used(self.replied) || just_used(self.asked) {
            return None;
        }
        self.asked = Some(now);
        Some(server)
    }
}

static WARMTH: Mutex<Warmth> = Mutex::new(Warmth::new());

/// The server part of `url`, for a server across the internet. A model on this machine or network
/// is reached at once, so it needs no help.
fn server_of(url: &reqwest::Url) -> Option<String> {
    crate::http::is_remote_host(url.as_str()).then(|| url.origin().ascii_serialization())
}

/// A reply started arriving from `url`. Only the replies to what the owner typed count: a
/// background or helper turn may go to another server, and the next message will not.
pub(crate) fn replied_from(url: &reqwest::Url) {
    if crate::current_context().origin != crate::origin::CHAT {
        return;
    }
    if let Some(server) = server_of(url) {
        WARMTH
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replied(server, Instant::now());
    }
}

/// A screen says it is showing the chat: keep the way to the model open for the next message.
pub async fn owner_is_looking() {
    let due = WARMTH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .look(Instant::now());
    if let Some(server) = due {
        keep_open(&server).await;
    }
}

/// One small request over the chat connection. When nothing answers, the connection is dropped and
/// a new one opened, so the next message is not sent down a dead one.
async fn keep_open(server: &str) {
    let touch = || {
        crate::http::chat_client()
            .head(server)
            .timeout(ANSWER_WITHIN)
            .send()
    };
    if touch().await.is_err() {
        crate::http::drop_chat_connections();
        let _ = touch().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SERVER: &str = "https://api.example.com";

    fn after(start: Instant, secs: u64) -> Instant {
        start + Duration::from_secs(secs)
    }

    #[test]
    fn nothing_is_asked_before_a_reply_has_come_from_somewhere() {
        let start = Instant::now();
        assert_eq!(Warmth::new().look(start), None);
    }

    #[test]
    fn a_chat_on_screen_keeps_the_connection_for_three_minutes_then_leaves_it() {
        let start = Instant::now();
        let mut warmth = Warmth::new();
        warmth.look(start);
        warmth.replied(SERVER.to_string(), start);
        let asked: Vec<u64> = (1..=30)
            .map(|n| n * 20)
            .filter(|s| warmth.look(after(start, *s)).is_some())
            .collect();
        assert_eq!(asked, (1..=9).map(|n| n * 20).collect::<Vec<_>>());
    }

    #[test]
    fn coming_back_to_the_chat_opens_it_again() {
        let start = Instant::now();
        let mut warmth = Warmth::new();
        warmth.replied(SERVER.to_string(), start);
        assert_eq!(warmth.look(after(start, 3600)).as_deref(), Some(SERVER));
    }

    #[test]
    fn a_connection_just_used_is_left_alone() {
        let start = Instant::now();
        let mut warmth = Warmth::new();
        warmth.replied(SERVER.to_string(), start);
        assert_eq!(warmth.look(after(start, 2)), None);
        assert!(warmth.look(after(start, 22)).is_some());
        // A second screen saying the same thing a moment later asks for nothing more.
        assert_eq!(warmth.look(after(start, 24)), None);
    }

    #[test]
    fn only_a_server_across_the_internet_is_kept_open() {
        let server = |url: &str| server_of(&reqwest::Url::parse(url).unwrap());
        assert_eq!(
            server("https://api.example.com/v1/chat/completions?key=x").as_deref(),
            Some(SERVER)
        );
        assert_eq!(server("http://127.0.0.1:11434/v1/chat/completions"), None);
        assert_eq!(server("http://localhost/v1/chat/completions"), None);
    }

    #[tokio::test]
    async fn the_small_request_carries_no_key_and_nothing_of_the_chat() {
        use wiremock::{Mock, MockServer, ResponseTemplate, matchers::method};
        let server = MockServer::start().await;
        Mock::given(method("HEAD"))
            .respond_with(ResponseTemplate::new(404))
            .expect(1)
            .mount(&server)
            .await;
        keep_open(&server.uri()).await;
        let seen = server.received_requests().await.unwrap();
        assert!(seen[0].body.is_empty());
        assert!(!seen[0].headers.contains_key("authorization"));
    }
}
