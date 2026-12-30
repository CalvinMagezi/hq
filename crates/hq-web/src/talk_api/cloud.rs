//! A talk while no computer lends its quick model: a model HQ's chat already uses answers in its
//! place. Off until the owner turns it on with their own finger (`talk.cloud`): the chat cannot,
//! and no approval card offers it.
//!
//! Words go to the provider, never sound. What HQ looks up for the talk passes the same folder
//! rules as in the chat (`egress.rules`), for the one provider that answers, and notes marked
//! private are left out. A computer that lends always comes first.

use super::steady::{Asks, Patience, Words, steady};
use crate::WsState;
use crate::error::ApiError;
use anyhow::{Result, bail};
use async_trait::async_trait;
use axum::Json;
use axum::extract::State;
use axum::response::IntoResponse;
use futures::StreamExt;
use futures::stream::BoxStream;
use hq_core::config::{
    Audience, BackendEntry, BackendKind, EgressConfig, HqConfig, model_audience, split_egress_rule,
};
use hq_core::types::{ChatMessage, MessageRole};
use hq_llm::backend_chain::{ConfigCredentials, api_provider};
use hq_llm::provider::{ChatRequest, LlmProvider, StreamChunk};
use hq_talk::cards::Card;
use hq_talk::front::{Message, Role};
use hq_talk::session::{FrontModel, News, NoLine};
use hq_tools::config_edit;
use hq_tools::egress_gate::Gate;
use hq_tools::task_lifecycle_settings::edit_config_text;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// The quick model by the name every HQ knows it by, for an HQ with no `backends:` chain.
const QUICK: &str = "fast";
/// An answer is a sentence or two. The rest is for a model that thinks before it writes.
const MOST_TOKENS: u32 = 1_500;
/// A connection that is to be there before the person has finished speaking.
const OPENS_WITHIN: Duration = Duration::from_secs(3);
/// The same with nothing to hurry for. A talk begins without it.
const WARM_WITHIN: Duration = Duration::from_secs(6);
/// The longest wait between two looks for a line that is gone.
const LOOKS_AGAIN: Duration = Duration::from_secs(8);
/// Whatever the chat's own setting is: somebody waits in silence for each answer. Work that needs
/// thinking about goes to HQ. A provider that does not know the word is asked again without it.
const EFFORT: &str = "low";
/// Less than that, for a model whose own list says that it can.
const LEAST: &str = "none";
/// A connection nobody used for this long may be closed by now. Opening one takes several trips to
/// the provider, which over mobile data is a second of silence.
const STILL_OPEN: Duration = Duration::from_secs(20);

/// Asks for the rest of an answer the line cut off.
const GO_ON: &str = "[The connection broke there. Go on with the very next word. Repeat nothing and \
do not mention it. If that was all of it, write nothing.]";

/// Which models on Copilot can answer without thinking first, by name, as Copilot listed them.
static ANSWERS_AT_ONCE: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Mutex::default);

/// A model of a provider's that may answer in a talk.
pub(super) struct Cloud {
    pub model: Arc<dyn FrontModel>,
    pub door: Door,
}

/// What may be told to the provider that answers.
pub(super) struct Door {
    gate: Gate,
    /// The provider, as the ledger names it.
    pub who: String,
    /// No folder rule of the owner's leaves this provider out. Otherwise what HQ wrote in the chat
    /// may repeat a note that must not go there, and it is not told.
    repeats: bool,
}

impl Door {
    fn new(state: &WsState, rules: EgressConfig, audience: Audience) -> Self {
        let repeats = rules.rules.iter().all(|line| {
            rules
                .refusal(split_egress_rule(line).0, &audience)
                .is_none()
        });
        Self {
            who: audience.describe(),
            gate: Gate::new(
                rules,
                audience,
                state.vault_path.clone(),
                Some(Arc::new(state.db.clone())),
            ),
            repeats,
        }
    }

    /// Whether the chat's own words may be told.
    pub fn repeats(&self) -> bool {
        self.repeats
    }

    /// Whether this provider may read a note.
    pub fn allows(&self, path: &str) -> bool {
        self.gate.allows_looked_up(path)
    }

    /// What `find` brought, without the notes this provider may not read.
    pub fn hits(&self, hits: Value) -> Result<Value> {
        let mut text = hits.to_string();
        self.gate.after_read("find", "vault", &mut text);
        Ok(serde_json::from_str(&text)?)
    }

    /// News as it may be told. That the work is done may always be said, and it is in the chat.
    pub fn news(&self, mut news: Vec<News>) -> Vec<News> {
        if !self.repeats {
            for item in &mut news {
                item.text = "The answer is in the chat.".into();
            }
        }
        news
    }

    /// Cards as they may be told. A question that is not told is still there to tap in HQ.
    pub fn cards(&self, mut cards: Vec<Card>) -> Vec<Card> {
        if !self.repeats {
            for card in &mut cards {
                card.question = None;
                card.about = String::new();
            }
        }
        cards
    }
}

/// The model that would answer, when the owner has turned this on and there is one.
pub(super) fn open(state: &WsState) -> Option<Cloud> {
    let config = HqConfig::load_cached().ok()?;
    if !config.talk.cloud {
        return None;
    }
    let found = choose(&config);
    if found.is_none() {
        tracing::warn!("talks may use a provider's model, and none is set up");
    }
    let Choice {
        lines,
        dial,
        model,
        audience,
        ..
    } = found?;
    Some(Cloud {
        model: Arc::new(CloudModel::new(lines, Some(dial), model)),
        door: Door::new(state, config.egress.clone(), audience),
    })
}

struct Choice {
    /// What `talk.cloud_model` says for it.
    id: String,
    lines: Lines,
    dial: Dial,
    model: String,
    audience: Audience,
}

/// The model the owner picked, or the first.
fn choose(config: &HqConfig) -> Option<Choice> {
    let mut all = choices(config);
    let at = all
        .iter()
        .position(|c| c.id == config.talk.cloud_model)
        .unwrap_or(0);
    (at < all.len()).then(|| all.swap_remove(at))
}

/// The provider models HQ has set up, the one its chat asks first in front. Each is used by itself:
/// one that fails is not replaced by another company's in the middle of a talk.
fn choices(config: &HqConfig) -> Vec<Choice> {
    if config.local_only {
        return Vec::new();
    }
    if !config.backends.is_configured() {
        let audience = model_audience(config, None);
        if audience.is_local() || audience.describe() == "unknown provider" {
            return Vec::new();
        }
        let picked = config.talk.cloud_model.trim();
        let model = if picked.is_empty() { QUICK } else { picked };
        let lines = || Lines {
            provider: Arc::new(hq_llm::router::LlmRouter::from_env()),
            at_once: None,
        };
        return vec![Choice {
            id: picked.to_string(),
            lines: lines(),
            dial: Arc::new(move || Some(lines())),
            model: model.to_string(),
            audience,
        }];
    }
    let creds = Arc::new(ConfigCredentials::from_config(config));
    let backends = config.backends_for(false);
    let mut all: Vec<Choice> = backends
        .backends
        .iter()
        .filter(|entry| entry.enabled)
        .filter_map(|entry| {
            let audience = model_audience(config, Some(&entry.name));
            (!audience.is_local()).then_some(())?;
            let model = entry.model.clone().filter(|m| !m.trim().is_empty())?;
            let dial: Dial = {
                let (entry, creds) = (entry.clone(), creds.clone());
                Arc::new(move || lines_to(&entry, &creds))
            };
            Some(Choice {
                id: entry.name.clone(),
                lines: dial()?,
                dial,
                model,
                audience,
            })
        })
        .collect();
    all.sort_by_key(|c| c.id != backends.primary);
    all
}

fn lines_to(entry: &BackendEntry, creds: &ConfigCredentials) -> Option<Lines> {
    let provider = api_provider(&for_talk(entry), creds)
        .inspect_err(|e| tracing::debug!("no model for a talk from {}: {e}", entry.name))
        .ok()??;
    let at_once = on_copilot(entry)
        .then(|| api_provider(&thinking(entry, LEAST), creds).ok().flatten())
        .flatten();
    Some(Lines { provider, at_once })
}

fn for_talk(entry: &BackendEntry) -> BackendEntry {
    // A setting that asks for even less stays.
    let less = entry
        .effort
        .clone()
        .filter(|e| matches!(e.as_str(), "none" | "minimal"));
    thinking(entry, less.as_deref().unwrap_or(EFFORT))
}

fn thinking(entry: &BackendEntry, effort: &str) -> BackendEntry {
    BackendEntry {
        effort: Some(effort.into()),
        ..entry.clone()
    }
}

fn on_copilot(entry: &BackendEntry) -> bool {
    let host = |at: &str| at.contains("githubcopilot.com");
    entry.kind == BackendKind::OpenaiCompatible
        && entry.resolved_endpoint().is_some_and(|at| host(&at))
}

/// A provider as a talk asks it.
#[derive(Clone)]
struct Lines {
    provider: Arc<dyn LlmProvider>,
    /// The same one, asked not to think at all. Only where a list can say whether it may be.
    at_once: Option<Arc<dyn LlmProvider>>,
}

/// Makes them anew, over connections of their own.
type Dial = Arc<dyn Fn() -> Option<Lines> + Send + Sync>;

struct CloudModel {
    line: Arc<Line>,
}

/// The way to the provider for the length of a talk.
struct Line {
    lines: Mutex<Lines>,
    dial: Option<Dial>,
    model: String,
    /// When it last answered or its connection was opened.
    used: Mutex<Option<Instant>>,
    /// How long first words took lately.
    usual: Mutex<Option<Duration>>,
    /// Nothing gets through. Until something does, nobody waits for an answer.
    gone: AtomicBool,
}

impl CloudModel {
    fn new(lines: Lines, dial: Option<Dial>, model: String) -> Self {
        Self {
            line: Arc::new(Line {
                lines: Mutex::new(lines),
                dial,
                model,
                used: Mutex::default(),
                usual: Mutex::default(),
                gone: AtomicBool::new(false),
            }),
        }
    }
}

impl Line {
    fn may_answer_at_once(&self) -> Option<bool> {
        let known = ANSWERS_AT_ONCE.lock().unwrap();
        known.get(&self.model).copied()
    }

    fn provider(&self) -> Arc<dyn LlmProvider> {
        self.lines.lock().unwrap().provider.clone()
    }

    /// The provider as it is to be asked now.
    fn asked(&self) -> Arc<dyn LlmProvider> {
        let lines = self.lines.lock().unwrap();
        match &lines.at_once {
            Some(at_once) if self.may_answer_at_once() == Some(true) => at_once.clone(),
            _ => lines.provider.clone(),
        }
    }

    /// Leaves the connection as it is and goes on over a new one: after a change of network the old
    /// one looks open and is not. What is still under way on it may yet come.
    fn dial_again(&self) {
        let Some(dial) = &self.dial else {
            return;
        };
        hq_llm::http::drop_chat_connections();
        if let Some(lines) = dial() {
            *self.lines.lock().unwrap() = lines;
        }
    }

    /// Opens the connection. False when the provider was not reached within `within`.
    async fn reach(&self, within: Duration) -> bool {
        let reached = tokio::time::timeout(within, self.provider().warm()).await == Ok(true);
        if reached {
            *self.used.lock().unwrap() = Some(Instant::now());
        }
        reached
    }

    /// Reads once whether the model can do without thinking. Asking one that cannot would cost a
    /// refusal each time.
    fn learn(&self) {
        let may_be = self.lines.lock().unwrap().at_once.is_some();
        if !may_be || self.may_answer_at_once().is_some() {
            return;
        }
        let model = self.model.clone();
        tokio::spawn(async move {
            match hq_llm::copilot_catalog::fetch_live_catalog().await {
                Ok((all, _)) => {
                    let can = all
                        .iter()
                        .any(|m| m.id == model && takes(&m.supports, LEAST));
                    ANSWERS_AT_ONCE.lock().unwrap().insert(model, can);
                }
                Err(e) => tracing::debug!("what the talk's model can do is not known: {e}"),
            }
        });
    }
}

/// One question on its way to the provider.
struct Question {
    line: Arc<Line>,
    messages: Vec<ChatMessage>,
}

#[async_trait]
impl Asks for Question {
    async fn ask(&self, so_far: &str, fresh: bool) -> Result<Words> {
        if fresh {
            self.line.dial_again();
        }
        let mut messages = self.messages.clone();
        if !so_far.is_empty() {
            messages.push(as_sent(Message::new(Role::Assistant, so_far.trim_end())));
            messages.push(as_sent(Message::new(Role::User, GO_ON)));
        }
        let request = ChatRequest {
            model: self.line.model.clone(),
            messages,
            max_tokens: Some(MOST_TOKENS),
            ..Default::default()
        };
        let provider = self.line.asked();
        *self.line.used.lock().unwrap() = Some(Instant::now());
        let asked = provider.chat_stream(&request);
        let words = hq_llm::with_origin(hq_llm::origin::CHAT, asked).await?;
        Ok(words
            .filter_map(|part| async move {
                match part {
                    Ok(StreamChunk::Text(text)) => Some(Ok(text)),
                    Ok(_) => None,
                    Err(e) => Some(Err(e)),
                }
            })
            .boxed())
    }

    fn began(&self, after: Duration) {
        let mut usual = self.line.usual.lock().unwrap();
        *usual = Some(usual.map_or(after, |usual| (usual + after) / 2));
    }
}

/// Whether a model's list of what it supports names this much thinking.
fn takes(supports: &serde_json::Map<String, Value>, effort: &str) -> bool {
    supports
        .get("reasoning_effort")
        .and_then(Value::as_array)
        .is_some_and(|levels| levels.iter().any(|level| level == effort))
}

#[async_trait]
impl FrontModel for CloudModel {
    async fn write(&self, messages: Vec<Message>) -> Result<BoxStream<'static, Result<String>>> {
        if self.line.gone.load(Ordering::Relaxed) {
            return Err(NoLine.into());
        }
        let patience = Patience::on(*self.line.usual.lock().unwrap());
        let question = Question {
            line: self.line.clone(),
            messages: messages.into_iter().map(as_sent).collect(),
        };
        let line = self.line.clone();
        Ok(steady(Arc::new(question), patience)
            .inspect(move |word| {
                if word.as_ref().is_err_and(|e| e.is::<NoLine>()) {
                    line.gone.store(true, Ordering::Relaxed);
                }
            })
            .boxed())
    }

    fn does_two_things(&self) -> bool {
        true
    }

    /// Opens the connection and nothing more: no words are sent before the owner speaks.
    async fn warm(&self, _known: &str) -> Result<()> {
        self.line.learn();
        self.line.reach(WARM_WITHIN).await;
        Ok(())
    }

    /// Opens the connection again when it has been quiet, while the person is still speaking.
    async fn soon(&self) {
        let open = |at: &Instant| at.elapsed() < STILL_OPEN;
        let still = self.line.used.lock().unwrap().as_ref().is_some_and(open);
        if !still && !self.line.reach(OPENS_WITHIN).await {
            self.line.dial_again();
            self.line.reach(WARM_WITHIN).await;
        }
    }

    async fn back(&self) {
        let mut wait = Duration::from_secs(1);
        loop {
            self.line.dial_again();
            if self.line.reach(WARM_WITHIN).await {
                self.line.gone.store(false, Ordering::Relaxed);
                return;
            }
            tokio::time::sleep(wait).await;
            wait = (wait * 2).min(LOOKS_AGAIN);
        }
    }
}

fn as_sent(message: Message) -> ChatMessage {
    ChatMessage {
        image_parts: Vec::new(),
        role: match message.role {
            Role::System => MessageRole::System,
            Role::User => MessageRole::User,
            Role::Assistant => MessageRole::Assistant,
        },
        content: message.content,
        tool_calls: Vec::new(),
        tool_call_id: None,
        reasoning_content: None,
    }
}

/// `GET /api/talk/settings`: whether a provider's model may answer in a talk, and which there are.
pub(crate) async fn settings_handler() -> Result<impl IntoResponse, ApiError> {
    Ok(Json(settings(&HqConfig::load_cached()?)))
}

fn settings(config: &HqConfig) -> Value {
    let models: Vec<Value> = choices(config)
        .iter()
        .map(|c| json!({ "id": c.id, "model": c.model, "who": c.audience.describe() }))
        .collect();
    let picked = choose(config).map(|c| c.id);
    json!({ "cloud": config.talk.cloud, "model": picked, "models": models })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Change {
    cloud: Option<bool>,
    /// The `id` of one of the models.
    model: Option<String>,
}

/// `PUT /api/talk/settings`: the owner's own tap on the talk screen.
pub(crate) async fn change_settings_handler(
    State(_state): State<Arc<WsState>>,
    Json(change): Json<Change>,
) -> Result<impl IntoResponse, ApiError> {
    let config = HqConfig::load_cached()?;
    if let Some(model) = &change.model
        && !choices(&config).iter().any(|c| c.id == *model)
    {
        return Err(ApiError::bad_request("that is not a model HQ has"));
    }
    write(&HqConfig::config_file_path(), &change)?;
    Ok(Json(settings(&HqConfig::load_cached()?)))
}

fn write(path: &Path, change: &Change) -> Result<()> {
    let mut edits: Vec<(&[&str], String, serde_yaml::Value)> = Vec::new();
    if let Some(on) = change.cloud {
        edits.push((&["talk", "cloud"], on.to_string(), on.into()));
    }
    if let Some(model) = &change.model {
        let quoted = serde_json::to_string(model)?;
        edits.push((&["talk", "cloud_model"], quoted, model.clone().into()));
    }
    if edits.is_empty() {
        bail!("nothing to change");
    }
    let (content, _held) = hq_core::config::safe_write::open_for_edit(path)?;
    let text = edit_config_text(&content, &edits)?;
    config_edit::commit(path, &text)?;
    Ok(())
}

#[cfg(test)]
#[path = "cloud_tests.rs"]
pub(super) mod tests;
