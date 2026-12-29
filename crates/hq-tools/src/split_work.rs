//! `split_work`: HQ starts parts of a job as work streams beside its reply
//! (`hq_db::streams`, `docs/WORK_STREAMS.md`), so they run at the same time instead of one after
//! another, or instead of waiting for the owner to send each one.
//!
//! Each part is a chat of its own that starts from the main chat as it was, with its own card,
//! approvals and Stop. With `then`, HQ is given one more turn once every part has ended, to put
//! the results together. The parts' instructions are HQ's words, so their turns are never counted
//! as the owner's, and they start as marked by outside text as the turn that wrote them
//! (`governance` sets [`TAINT_ARG`]).
//!
//! The tool is listed only on a turn the owner typed in the main chat, so a part cannot split
//! again. At most [`hq_db::streams::MAX_SPLIT`] run at once, which leaves a place for the owner's
//! next job. Starting a reply needs hq-web's chat machinery, so it goes through [`JobStarter`],
//! which hq-web installs at startup.

use anyhow::Result;
use async_trait::async_trait;
use hq_db::streams::MAX_SPLIT;
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};
use std::sync::{Arc, OnceLock};

pub const TOOL: &str = "split_work";

/// The outside source the calling turn had read. Set by governance, never by the model.
pub const TAINT_ARG: &str = "_hq_native_split_taint";

/// Longest instruction for one part, and for `then`.
pub const MAX_PROMPT_CHARS: usize = 3_000;
const MAX_TITLE_CHARS: usize = 60;

/// One part to run beside the reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub title: String,
    pub prompt: String,
}

/// What one call asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    pub parts: Vec<Part>,
    pub then: Option<String>,
    pub taint: Option<String>,
}

/// Implemented by hq-web, which owns the chat turns. An error is words for the model.
#[async_trait]
pub trait JobStarter: Send + Sync {
    async fn start(&self, main_thread: &str, split: Split) -> std::result::Result<(), String>;
}

pub type StarterCell = Arc<OnceLock<Arc<dyn JobStarter>>>;

static SHARED_STARTER: OnceLock<StarterCell> = OnceLock::new();

/// The cell the registry's tools read, and [`install_starter`] fills.
pub fn shared_starter_cell() -> StarterCell {
    SHARED_STARTER
        .get_or_init(|| Arc::new(OnceLock::new()))
        .clone()
}

/// Called by the web server once. False when a starter was already installed.
pub fn install_starter(starter: Arc<dyn JobStarter>) -> bool {
    shared_starter_cell().set(starter).is_ok()
}

pub struct SplitWorkTool {
    main_thread: String,
    starter: StarterCell,
}

impl SplitWorkTool {
    /// `main_thread` is the chat this tool was built for; the caller only builds it for the main
    /// chat.
    pub fn new(main_thread: String, starter: StarterCell) -> Self {
        Self {
            main_thread,
            starter,
        }
    }
}

fn error(why: impl Into<String>) -> Value {
    json!({ "error": why.into() })
}

fn text<'a>(of: &'a Value, key: &str) -> &'a str {
    of.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

/// The parts and `then` of a call, or why it cannot be taken.
fn read(args: &Value) -> std::result::Result<Split, String> {
    let listed = args
        .get("parts")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    if listed.is_empty() || listed.len() > MAX_SPLIT as usize {
        return Err(format!(
            "give one to {MAX_SPLIT} parts to run beside you; keep the rest for yourself or group them"
        ));
    }
    let mut parts = Vec::new();
    for part in listed {
        let (title, prompt) = (text(part, "title"), text(part, "prompt"));
        if title.is_empty() || prompt.is_empty() {
            return Err("each part needs a title and a prompt".into());
        }
        if prompt.chars().count() > MAX_PROMPT_CHARS {
            return Err(format!(
                "a part's prompt is longer than {MAX_PROMPT_CHARS} characters"
            ));
        }
        parts.push(Part {
            title: title.chars().take(MAX_TITLE_CHARS).collect(),
            prompt: prompt.to_string(),
        });
    }
    let then = Some(text(args, "then")).filter(|t| !t.is_empty());
    if then.is_some_and(|t| t.chars().count() > MAX_PROMPT_CHARS) {
        return Err(format!("then is longer than {MAX_PROMPT_CHARS} characters"));
    }
    Ok(Split {
        parts,
        then: then.map(str::to_string),
        taint: Some(text(args, TAINT_ARG))
            .filter(|t| !t.is_empty())
            .map(str::to_string),
    })
}

#[async_trait]
impl HqTool for SplitWorkTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "Run parts of the job at the same time: each starts beside this reply as its own job the \
         owner can follow and stop, and sees this chat. Use it when parts each take several steps \
         and do not need each other's results, whether the owner asked for several things or one \
         task falls into such parts. Keep one part and do it yourself. Not for quick steps, for \
         looking things up (spawn_subagents) or for code on a computer (harness_session_spawn). \
         Parts that change the same file or use the same screen or browser are one part. With \
         `then`, HQ is called again when every part has ended, to put the results together."
    }

    fn search_hint(&self) -> Option<&str> {
        Some("split work into parallel jobs, do several things at once, run parts side by side")
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "parts": {
                    "type": "array",
                    "maxItems": MAX_SPLIT,
                    "items": {
                        "type": "object",
                        "properties": {
                            "title": { "type": "string", "description": "A few words." },
                            "prompt": {
                                "type": "string",
                                "description": "What this part does and what it should answer with."
                            }
                        },
                        "required": ["title", "prompt"]
                    }
                },
                "then": {
                    "type": "string",
                    "description": "What to do with all the results, when they belong together."
                }
            },
            "required": ["parts"]
        })
    }

    fn category(&self) -> &str {
        "tasks"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let split = match read(&args) {
            Ok(split) => split,
            Err(why) => return Ok(error(why)),
        };
        let Some(starter) = self.starter.get() else {
            return Ok(error("jobs beside the chat need the running HQ web server"));
        };
        let titles: Vec<String> = split.parts.iter().map(|p| p.title.clone()).collect();
        let joins = split.then.is_some();
        Ok(match starter.start(&self.main_thread, split).await {
            Ok(()) => {
                let after = if joins {
                    " HQ calls you again once they have all ended: do not wait for them."
                } else {
                    " Each answer arrives in the chat by itself: do not wait for them."
                };
                json!({
                    "started": titles,
                    "next": format!(
                        "They run beside this reply. Now do your own part, not theirs, and tell the owner in one line what runs beside it.{after}"
                    ),
                })
            }
            Err(why) => error(why),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake(Mutex<Vec<Split>>);

    #[async_trait]
    impl JobStarter for Fake {
        async fn start(&self, _: &str, split: Split) -> std::result::Result<(), String> {
            self.0.lock().unwrap().push(split);
            Ok(())
        }
    }

    fn tool() -> (SplitWorkTool, Arc<Fake>) {
        let fake = Arc::new(Fake::default());
        let cell: StarterCell = Arc::new(OnceLock::new());
        let _ = cell.set(fake.clone());
        (SplitWorkTool::new("main".into(), cell), fake)
    }

    #[tokio::test]
    async fn parts_are_handed_over_with_what_comes_after_and_what_was_read() {
        let (tool, fake) = tool();
        let out = tool
            .execute(json!({
                "parts": [{"title": " Prices ", "prompt": "compare three"}],
                "then": "pick one",
                TAINT_ARG: "a web page",
            }))
            .await
            .unwrap();
        assert_eq!(out["started"], json!(["Prices"]));
        let split = fake.0.lock().unwrap()[0].clone();
        assert_eq!(split.parts[0].title, "Prices");
        assert_eq!(split.then.as_deref(), Some("pick one"));
        assert_eq!(split.taint.as_deref(), Some("a web page"));
    }

    #[tokio::test]
    async fn too_many_or_empty_parts_start_nothing() {
        let (tool, fake) = tool();
        let part = json!({"title": "a", "prompt": "b"});
        for parts in [
            json!([]),
            json!([part, part, part]),
            json!([{"title": "a", "prompt": " "}]),
            json!([{"title": "a", "prompt": "x".repeat(MAX_PROMPT_CHARS + 1)}]),
        ] {
            let out = tool.execute(json!({ "parts": parts })).await.unwrap();
            assert!(out["error"].is_string(), "{out}");
        }
        assert!(fake.0.lock().unwrap().is_empty());
    }

    /// It rides in the request once loaded, on the phone too.
    #[test]
    fn what_it_adds_to_a_request_stays_small() {
        let (tool, _) = tool();
        let schema =
            tool.name().len() + tool.description().len() + tool.parameters().to_string().len();
        assert!(schema <= 1_300, "{schema}");
    }
}
