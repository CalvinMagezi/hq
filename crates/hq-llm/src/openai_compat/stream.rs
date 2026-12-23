//! Chat Completions stream decoding into normalized chunks.
//!
//! Frames are read field by field instead of into a typed struct, because the services HQ talks to
//! each leave something out or add something: GitHub Copilot sends no `object`, OpenRouter adds
//! `usage.cost`, DeepSeek has its own cache counters, and reasoning goes by two names.

use anyhow::Result;
use serde_json::Value;

use crate::provider::{LlmError, StreamChunk};
use crate::stream::Decoder;

/// Reads one chat-completions stream.
///
/// `Done` is sent once, after any trailing usage frame, and only when a real `finish_reason` was
/// seen. A connection that closes before that was cut: the caller gets a network error, never a
/// `Done`, so half a reply is not taken for a whole one.
pub(super) struct ChatDecoder {
    /// The model the caller asked for. It wins over the name in the frames: some local servers
    /// echo a stale alias there, and the reply would then be labelled with the wrong model.
    model: String,
    /// Pass the model's thinking on.
    keep_reasoning: bool,
    /// `usage.cost` is dollars. Only OpenRouter's is.
    billed: bool,
    finish_seen: bool,
    done: bool,
}

impl ChatDecoder {
    pub(super) fn new(model: &str, keep_reasoning: bool, billed: bool) -> Self {
        Self {
            model: model.to_string(),
            keep_reasoning,
            billed,
            finish_seen: false,
            done: false,
        }
    }

    fn frame(&mut self, frame: &Value, out: &mut Vec<StreamChunk>) {
        if self.model.is_empty()
            && let Some(model) = frame["model"].as_str()
        {
            self.model = model.to_string();
        }
        if let Some(choice) = frame["choices"].get(0) {
            let delta = &choice["delta"];
            if self.keep_reasoning
                && let Some(thought) =
                    words(&delta["reasoning_content"]).or_else(|| words(&delta["reasoning"]))
            {
                out.push(StreamChunk::Reasoning(thought));
            }
            // One frame can carry several parallel tool calls.
            for call in delta["tool_calls"].as_array().into_iter().flatten() {
                let function = &call["function"];
                out.push(StreamChunk::ToolCallDelta {
                    index: call["index"].as_u64().unwrap_or(0) as usize,
                    id: words(&call["id"]),
                    name: words(&function["name"]),
                    arguments_delta: words(&function["arguments"]).unwrap_or_default(),
                });
            }
            if let Some(text) = words(&delta["content"]) {
                out.push(StreamChunk::Text(text));
            }
            if !choice["finish_reason"].is_null() {
                self.finish_seen = true;
                if choice["finish_reason"] == "length" {
                    out.push(StreamChunk::CutShort);
                }
                if !self.model.is_empty() {
                    out.push(StreamChunk::ModelInfo(self.model.clone()));
                }
            }
        }
        // Usage rides on the finish frame or on one of its own with no choices.
        if frame["usage"].is_object() {
            let usage = Usage::read(&frame["usage"], self.billed);
            out.push(StreamChunk::Usage {
                input_tokens: usage.input,
                output_tokens: usage.output,
                cache_read_tokens: usage.cache_read,
                cache_write_tokens: 0,
            });
            if usage.reasoning > 0 || usage.cost_usd.is_some() {
                out.push(StreamChunk::Billing {
                    cost_usd: usage.cost_usd,
                    reasoning_tokens: usage.reasoning,
                });
            }
        }
    }
}

impl Decoder for ChatDecoder {
    fn payload(&mut self, data: &str) -> Result<Vec<StreamChunk>> {
        if data == "[DONE]" {
            return self.closed(None);
        }
        let frame: Value = serde_json::from_str(data)
            .map_err(|e| LlmError::Network(format!("unreadable stream frame: {e}")))?;
        // A provider that fails after the headers went out says so inside the stream.
        if frame.get("error").is_some_and(|e| !e.is_null()) && !self.finish_seen {
            return Err(crate::provider_error::classify(None, None, data).into());
        }
        if frame["choices"][0]["finish_reason"] == "content_filter" {
            return Err(crate::provider_error::filtered().into());
        }
        let mut out = Vec::new();
        self.frame(&frame, &mut out);
        Ok(out)
    }

    fn finished(&self) -> bool {
        self.done
    }

    fn closed(&mut self, cause: Option<LlmError>) -> Result<Vec<StreamChunk>> {
        self.done = true;
        // After a finish, a failure on the tail costs nothing: the reply is whole.
        if self.finish_seen {
            return Ok(vec![StreamChunk::Done]);
        }
        Err(cause
            .unwrap_or_else(|| {
                LlmError::Network("the stream ended before a finish_reason (truncated)".into())
            })
            .into())
    }
}

/// A non-empty string field.
fn words(v: &Value) -> Option<String> {
    v.as_str().filter(|s| !s.is_empty()).map(str::to_string)
}

/// The token counts of a chat-completions answer, streamed or not.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Usage {
    /// Prompt tokens, the cached ones included.
    pub(super) input: u32,
    pub(super) output: u32,
    pub(super) cache_read: u32,
    /// Already counted in `output`.
    pub(super) reasoning: u32,
    pub(super) cost_usd: Option<f64>,
}

impl Usage {
    pub(super) fn read(usage: &Value, billed: bool) -> Self {
        let n = |path: &str| usage.pointer(path).and_then(Value::as_u64).unwrap_or(0) as u32;
        // DeepSeek counts cache hits beside the totals, everyone else inside the details.
        let cache_read = match n("/prompt_cache_hit_tokens") {
            0 => n("/prompt_tokens_details/cached_tokens"),
            hits => hits,
        };
        Self {
            input: n("/prompt_tokens"),
            output: n("/completion_tokens"),
            cache_read,
            reasoning: n("/completion_tokens_details/reasoning_tokens"),
            cost_usd: billed.then(|| usage["cost"].as_f64()).flatten(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn decoder() -> ChatDecoder {
        ChatDecoder::new("gpt-x", true, true)
    }

    /// Feed payloads, then close the connection. Returns the chunks and the error, if any.
    fn run(mut d: ChatDecoder, frames: &[Value]) -> (Vec<StreamChunk>, Option<LlmError>) {
        let mut chunks = Vec::new();
        for frame in frames {
            match d.payload(&frame.to_string()) {
                Ok(more) => chunks.extend(more),
                Err(e) => return (chunks, Some(e.downcast().unwrap())),
            }
        }
        match d.closed(None) {
            Ok(more) => chunks.extend(more),
            Err(e) => return (chunks, Some(e.downcast().unwrap())),
        }
        (chunks, None)
    }

    fn kinds(chunks: &[StreamChunk]) -> Vec<&'static str> {
        chunks
            .iter()
            .map(|c| match c {
                StreamChunk::Text(_) => "text",
                StreamChunk::Reasoning(_) => "reasoning",
                StreamChunk::ToolCallDelta { .. } => "tool",
                StreamChunk::ModelInfo(_) => "model",
                StreamChunk::Usage { .. } => "usage",
                StreamChunk::Billing { .. } => "billing",
                StreamChunk::CutShort => "cut",
                StreamChunk::Done => "done",
            })
            .collect()
    }

    fn finish() -> Value {
        json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}]})
    }

    fn say(text: &str) -> Value {
        json!({"choices": [{"index": 0, "delta": {"content": text}, "finish_reason": null}]})
    }

    #[test]
    fn a_reply_that_reached_the_output_limit_says_so() {
        let cut = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "length"}]});
        let (chunks, error) = run(decoder(), &[say("half an ans"), cut]);
        assert!(error.is_none());
        assert_eq!(kinds(&chunks), ["text", "cut", "model", "done"]);
    }

    #[test]
    fn a_reply_the_filter_stopped_is_a_refusal_not_an_answer() {
        let stop =
            json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "content_filter"}]});
        let (_, error) = run(decoder(), &[stop]);
        assert!(matches!(error, Some(LlmError::Refused { .. })), "{error:?}");
    }

    /// Two parallel calls in one frame are two calls, not one.
    #[test]
    fn parallel_tool_calls_in_one_frame_all_come_through() {
        let (chunks, _) = run(
            decoder(),
            &[
                json!({"choices": [{"index": 0, "delta": {"tool_calls": [
                    {"index": 0, "id": "call_a", "function": {"name": "search", "arguments": "{\"q\":1}"}},
                    {"index": 1, "id": "call_b", "function": {"name": "fetch", "arguments": "{}"}},
                ]}}]}),
                finish(),
            ],
        );
        let calls: Vec<_> = chunks
            .iter()
            .filter_map(|c| match c {
                StreamChunk::ToolCallDelta {
                    index,
                    id,
                    name,
                    arguments_delta,
                } => Some((
                    *index,
                    id.as_deref(),
                    name.as_deref(),
                    arguments_delta.as_str(),
                )),
                _ => None,
            })
            .collect();
        assert_eq!(
            calls,
            [
                (0, Some("call_a"), Some("search"), "{\"q\":1}"),
                (1, Some("call_b"), Some("fetch"), "{}"),
            ]
        );
    }

    #[test]
    fn a_whole_reply_ends_with_one_done_after_the_usage() {
        let usage = json!({"choices": [], "usage": {
            "prompt_tokens": 100, "completion_tokens": 20, "cost": 0.5,
            "prompt_tokens_details": {"cached_tokens": 40},
            "completion_tokens_details": {"reasoning_tokens": 7}
        }});
        let (chunks, error) = run(decoder(), &[say("hi"), finish(), usage]);
        assert!(error.is_none());
        assert_eq!(
            kinds(&chunks),
            ["text", "model", "usage", "billing", "done"]
        );
        assert!(matches!(
            chunks[2],
            StreamChunk::Usage {
                input_tokens: 100,
                output_tokens: 20,
                cache_read_tokens: 40,
                cache_write_tokens: 0,
            }
        ));
        assert!(matches!(
            chunks[3],
            StreamChunk::Billing { cost_usd: Some(c), reasoning_tokens: 7 } if c == 0.5
        ));
    }

    #[test]
    fn usage_without_a_cost_or_thinking_adds_no_billing() {
        let last = json!({"choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
            "usage": {"prompt_tokens": 10, "completion_tokens": 5}});
        assert_eq!(
            kinds(&run(decoder(), &[last]).0),
            ["model", "usage", "done"]
        );
    }

    #[test]
    fn a_connection_that_closes_early_is_an_error_and_never_done() {
        let (chunks, error) = run(decoder(), &[say("partial")]);
        assert_eq!(kinds(&chunks), ["text"]);
        assert!(matches!(error, Some(LlmError::Network(_))));
    }

    #[test]
    fn a_failure_after_the_finish_does_not_spoil_the_reply() {
        let mut d = decoder();
        d.payload(&finish().to_string()).unwrap();
        let end = d.closed(Some(LlmError::Network("reset".into()))).unwrap();
        assert_eq!(kinds(&end), ["done"]);
    }

    #[test]
    fn an_error_frame_is_the_error_it_names() {
        let frame = json!({"error": {"code": 429, "message": "slow down"},
            "choices": [{"index": 0, "delta": {"content": ""}, "finish_reason": "error"}]});
        let (_, error) = run(decoder(), &[frame]);
        assert!(matches!(error, Some(LlmError::RateLimit { .. })));
    }

    /// Copilot sends no `object`, and an unknown `finish_reason` still ends the reply.
    #[test]
    fn a_frame_with_missing_or_unknown_fields_is_still_read() {
        let (chunks, error) = run(
            decoder(),
            &[
                json!({"choices": [{"delta": {"content": "hi", "role": "assistant"},
                "finish_reason": "malformed_function_call"}]}),
            ],
        );
        assert!(error.is_none());
        assert_eq!(kinds(&chunks), ["text", "model", "done"]);
    }

    #[test]
    fn a_keep_alive_frame_says_nothing() {
        let mut d = decoder();
        let out = d.payload(r#"{"choices":[{"index":0,"delta":{}}]}"#);
        assert!(out.unwrap().is_empty());
    }

    #[test]
    fn thinking_goes_by_two_names_and_is_passed_on_only_when_asked() {
        let frames = [
            json!({"choices": [{"delta": {"reasoning_content": "a"}}]}),
            json!({"choices": [{"delta": {"reasoning": "b"}}]}),
            finish(),
        ];
        let (kept, _) = run(decoder(), &frames);
        assert_eq!(kinds(&kept), ["reasoning", "reasoning", "model", "done"]);
        let (dropped, _) = run(ChatDecoder::new("m", false, false), &frames);
        assert_eq!(kinds(&dropped), ["model", "done"]);
    }

    #[test]
    fn the_model_asked_for_wins_over_the_one_a_server_echoes() {
        let echoed =
            json!({"model": "stale-alias", "choices": [{"delta": {}, "finish_reason": "stop"}]});
        let name = |d| match &run(d, std::slice::from_ref(&echoed)).0[0] {
            StreamChunk::ModelInfo(m) => m.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(name(decoder()), "gpt-x");
        assert_eq!(name(ChatDecoder::new("", false, false)), "stale-alias");
    }

    #[test]
    fn deepseek_cache_hits_are_counted_and_only_a_billed_cost_is_dollars() {
        let raw = json!({"prompt_tokens": 9, "completion_tokens": 1, "prompt_cache_hit_tokens": 6, "cost": 99});
        let usage = Usage::read(&raw, false);
        assert_eq!((usage.cache_read, usage.cost_usd), (6, None));
        assert_eq!(Usage::read(&raw, true).cost_usd, Some(99.0));
        assert_eq!(Usage::read(&json!({}), true), Usage::default());
    }
}
