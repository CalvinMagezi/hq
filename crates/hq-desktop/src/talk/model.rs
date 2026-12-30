//! The quick model that talks: one that Ollama runs on this computer. A model Ollama only passes on
//! to somebody else's computer is never used, whatever its name.

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use futures::StreamExt;
use futures::stream::BoxStream;
use hq_talk::front::{self, Message};
use hq_talk::session::FrontModel;
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::SocketAddr;
use std::time::Duration;

/// Tried in this order. They answer fast enough to talk with and follow the rules of `front.rs`.
const PREFERRED: [&str; 7] = [
    "gemma4:e4b",
    "gemma4:latest",
    "gemma4:e2b",
    "gemma4:12b",
    "gemma4",
    "qwen3.5",
    "qwen3",
];
/// The one to get when there is none.
pub const TO_GET: &str = "gemma4:e4b";
/// A model with less than this on the disk is a name for one that runs somewhere else.
const SMALLEST: u64 = 50_000_000;
/// It stays in memory between two talks for this long.
const KEPT: &str = "15m";
const CONTEXT: u32 = 8_192;
/// More than anyone listens to, so a model that does not stop still does.
const MOST_TOKENS: u32 = 400;
const ASK_WITHIN: Duration = Duration::from_secs(4);

#[derive(Debug, Clone, Default, Deserialize)]
struct Listed {
    name: String,
    #[serde(default)]
    size: u64,
    #[serde(default)]
    remote_host: String,
    #[serde(default)]
    remote_model: String,
}

#[derive(Deserialize)]
struct Tags {
    #[serde(default)]
    models: Vec<Listed>,
}

fn runs_here(model: &Listed) -> bool {
    model.remote_host.is_empty()
        && model.remote_model.is_empty()
        && model.size >= SMALLEST
        && !model.name.ends_with("cloud")
}

fn pick(models: &[Listed], chosen: Option<&str>) -> Option<String> {
    let here: Vec<&str> = models
        .iter()
        .filter(|m| runs_here(m))
        .map(|m| m.name.as_str())
        .collect();
    let of_family = |name: &str| {
        here.iter()
            .find(|have| **have == name || have.split(':').next() == Some(name))
    };
    chosen
        .and_then(|c| here.iter().find(|have| **have == c))
        .or_else(|| PREFERRED.iter().find_map(|name| of_family(name)))
        .map(|name| name.to_string())
}

/// What there is to think with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    Model(String),
    /// The model server answers and has none that will do.
    None,
    NoServer,
}

fn client() -> Result<reqwest::Client> {
    // Never through a proxy: what is said goes to this computer only.
    Ok(reqwest::Client::builder()
        .connect_timeout(ASK_WITHIN)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()?)
}

/// The model server's address, if it is this computer itself.
fn on_this_computer(server: &str) -> Result<SocketAddr> {
    let at: SocketAddr = server.parse().context("not an address")?;
    if !at.ip().is_loopback() {
        bail!("the model server is not on this computer");
    }
    Ok(at)
}

pub async fn find(server: &str, chosen: Option<&str>) -> Found {
    let ask = async {
        let at = on_this_computer(server)?;
        let answer = client()?
            .get(format!("http://{at}/api/tags"))
            .timeout(ASK_WITHIN)
            .send()
            .await?
            .error_for_status()?;
        anyhow::Ok(serde_json::from_slice::<Tags>(&answer.bytes().await?)?)
    };
    match ask.await {
        Ok(tags) => pick(&tags.models, chosen).map_or(Found::None, Found::Model),
        Err(e) => {
            tracing::debug!("no model server for a talk: {e:#}");
            Found::NoServer
        }
    }
}

pub struct Ollama {
    client: reqwest::Client,
    at: SocketAddr,
    model: String,
}

impl Ollama {
    pub fn new(server: &str, model: String) -> Result<Self> {
        Ok(Self {
            client: client()?,
            at: on_this_computer(server)?,
            model,
        })
    }

    fn body(&self, messages: &[Message], tokens: u32) -> Value {
        json!({
            "model": self.model,
            "messages": messages,
            "stream": true,
            "think": false,
            "keep_alive": KEPT,
            "options": { "temperature": 0.5, "num_ctx": CONTEXT, "num_predict": tokens },
        })
    }

    async fn ask(&self, body: &Value) -> Result<reqwest::Response> {
        let answer = self
            .client
            .post(format!("http://{}/api/chat", self.at))
            .json(body)
            .send()
            .await
            .context("the model server did not answer")?;
        if !answer.status().is_success() {
            bail!("the model server answered {}", answer.status());
        }
        Ok(answer)
    }
}

#[derive(Deserialize)]
struct Written {
    #[serde(default)]
    message: Option<Said>,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Deserialize)]
struct Said {
    #[serde(default)]
    content: String,
}

/// The words in one line of the answer; `None` for its last line.
fn words(line: &[u8]) -> Result<Option<String>> {
    let line: Written = serde_json::from_slice(line).context("a line that is not an answer")?;
    if let Some(error) = line.error {
        bail!("the model gave up: {error}");
    }
    let said = line.message.map(|m| m.content).unwrap_or_default();
    Ok((!line.done || !said.is_empty()).then_some(said))
}

struct Reading {
    answer: reqwest::Response,
    rest: Vec<u8>,
    over: bool,
}

impl Reading {
    /// The next words; dropping the reading closes the connection, which stops the model.
    async fn next(&mut self) -> Result<Option<String>> {
        loop {
            if let Some(end) = self.rest.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.rest.drain(..=end).collect();
                if line.trim_ascii().is_empty() {
                    continue;
                }
                return words(&line);
            }
            match self.answer.chunk().await.context("the answer broke off")? {
                Some(more) => self.rest.extend_from_slice(&more),
                None if self.rest.trim_ascii().is_empty() => return Ok(None),
                None => return words(&std::mem::take(&mut self.rest)),
            }
        }
    }
}

#[async_trait]
impl FrontModel for Ollama {
    async fn write(&self, messages: Vec<Message>) -> Result<BoxStream<'static, Result<String>>> {
        let answer = self.ask(&self.body(&messages, MOST_TOKENS)).await?;
        let reading = Reading {
            answer,
            rest: Vec::new(),
            over: false,
        };
        Ok(futures::stream::unfold(reading, |mut r| async move {
            if r.over {
                return None;
            }
            match r.next().await {
                Ok(None) => None,
                Ok(Some(said)) => Some((Ok(said), r)),
                Err(e) => {
                    r.over = true;
                    Some((Err(e), r))
                }
            }
        })
        .boxed())
    }

    /// Loads the model and has it read the rules, so the first answer of a talk is not a slow one.
    async fn warm(&self, known: &str) -> Result<()> {
        let messages = [
            front::told(known, &[], &[], &[], None, false),
            Message::new(front::Role::User, "Hello."),
        ];
        let answer = self.ask(&self.body(&messages, 1)).await?;
        answer.bytes().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn listed(name: &str, size: u64) -> Listed {
        Listed {
            name: name.into(),
            size,
            ..Listed::default()
        }
    }

    #[test]
    fn the_better_one_is_picked_and_a_borrowed_one_never() {
        let big = 4_000_000_000;
        let mut models = vec![
            listed("nomic-embed-text:latest", big),
            listed("qwen3:8b", big),
            listed("gemma4:e2b", big),
        ];
        assert_eq!(pick(&models, None).as_deref(), Some("gemma4:e2b"));
        assert_eq!(pick(&models, Some("qwen3:8b")).as_deref(), Some("qwen3:8b"));
        assert_eq!(pick(&models, Some("gone")).as_deref(), Some("gemma4:e2b"));
        models.push(listed("gemma4:e4b", 384));
        models.push(listed("gemma4:12b-cloud", big));
        models.push(Listed {
            remote_host: "https://example.com".into(),
            ..listed("gemma4:latest", big)
        });
        assert_eq!(pick(&models, None).as_deref(), Some("gemma4:e2b"));
        assert_eq!(
            pick(&models, Some("gemma4:latest")).as_deref(),
            Some("gemma4:e2b")
        );
        assert_eq!(pick(&models[..1], None), None);
    }

    #[test]
    fn only_this_computer_is_asked() {
        assert!(on_this_computer("127.0.0.1:11434").is_ok());
        assert!(on_this_computer("[::1]:11434").is_ok());
        assert!(on_this_computer("192.0.2.1:11434").is_err());
        assert!(on_this_computer("example.com:11434").is_err());
    }

    #[tokio::test]
    async fn an_answer_comes_a_little_at_a_time() {
        let lines = concat!(
            "{\"message\":{\"role\":\"assistant\",\"content\":\"It \"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"rains.\"},\"done\":false}\n",
            "{\"message\":{\"role\":\"assistant\",\"content\":\"\"},\"done\":true}\n"
        );
        let app = axum::Router::new().route(
            "/api/chat",
            axum::routing::post(move |axum::Json(asked): axum::Json<Value>| async move {
                assert_eq!(asked["think"], false);
                assert_eq!(asked["messages"][0]["role"], "system");
                lines
            }),
        );
        let at = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let server = at.local_addr().unwrap().to_string();
        tokio::spawn(async move { axum::serve(at, app).await });
        let model = Ollama::new(&server, "gemma4:e4b".into()).unwrap();
        model.warm("").await.unwrap();
        let said: Vec<_> = model
            .write(vec![front::told("", &[], &[], &[], None, false)])
            .await
            .unwrap()
            .map(|p| p.unwrap())
            .collect()
            .await;
        assert_eq!(said, ["It ", "rains."]);
    }

    #[test]
    fn a_model_that_gives_up_says_so() {
        assert!(words(br#"{"error":"out of memory"}"#).is_err());
        assert_eq!(words(br#"{"done":true}"#).unwrap(), None);
    }
}
