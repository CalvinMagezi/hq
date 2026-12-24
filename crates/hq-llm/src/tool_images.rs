//! Pictures on their way to a model: the photos the owner attached and the ones a tool returned.
//!
//! A photo sits on the owner's own message and goes with it. A tool result can carry pictures too (`ChatMessage::image_parts` on a `Tool` message). The chat
//! completions and Responses wires take images in a user turn only, so [`lift`] moves them there:
//! after the run of tool results they belong to, one user message holds the pictures. A model that
//! cannot see pictures gets one line of words on the message instead, and the pictures are dropped.
//! The Anthropic wire puts them inside the `tool_result` block and uses only the words.

use std::borrow::Cow;

use hq_core::types::{ChatMessage, MessageRole};
use serde_json::Value;

/// Heads the user message that carries the pictures of the tool results above it.
pub const LIFTED_HEADER: &str = "[Pictures returned by the tool call(s) above, in call order.]";

/// Added to a tool result whose picture the model cannot be shown.
pub const NOT_SHOWN_NOTE: &str = "[A picture came with this result, but this model cannot see pictures. ocr_extract_text reads the words in the image file.]";

/// Added to the owner's message when the model cannot be shown the photo on it.
pub const PHOTO_NOT_SHOWN_NOTE: &str = "[This model cannot see pictures, so it was not shown the photo attached here. Any words read from it are above. If the answer needs the photo itself, say so.]";

/// Added to a tool result whose picture file is gone.
pub const GONE_NOTE: &str = "[A picture came with this result, but its file is no longer there.]";

fn has_tool_images(messages: &[ChatMessage]) -> bool {
    messages
        .iter()
        .any(|m| m.role == MessageRole::Tool && !m.image_parts.is_empty())
}

/// `messages` for a model that cannot see: every picture replaced by a line of words. With no
/// pictures at all they come back untouched.
pub fn in_words(messages: &[ChatMessage]) -> Cow<'_, [ChatMessage]> {
    if messages.iter().all(|m| m.image_parts.is_empty()) {
        return Cow::Borrowed(messages);
    }
    let mut out = messages.to_vec();
    for m in out.iter_mut().filter(|m| !m.image_parts.is_empty()) {
        m.image_parts.clear();
        add_line(
            &mut m.content,
            if m.role == MessageRole::Tool {
                NOT_SHOWN_NOTE
            } else {
                PHOTO_NOT_SHOWN_NOTE
            },
        );
    }
    Cow::Owned(out)
}

fn add_line(content: &mut String, line: &str) {
    if !content.is_empty() {
        content.push('\n');
    }
    content.push_str(line);
}

/// Whether a request body in any of the three wire formats carries a picture. Copilot wants to be
/// told so in a header.
pub fn body_has_pictures(body: &Value) -> bool {
    let is_picture = |part: &Value| {
        matches!(
            part["type"].as_str(),
            Some("image_url" | "input_image" | "image")
        )
    };
    ["messages", "input"]
        .iter()
        .filter_map(|key| body[*key].as_array())
        .flatten()
        .filter_map(|message| message["content"].as_array())
        .flatten()
        .any(|part| {
            is_picture(part)
                || part["content"]
                    .as_array()
                    .is_some_and(|inner| inner.iter().any(is_picture))
        })
}

/// `messages` with every tool result's pictures moved into a user message after its run of tool
/// results when the model sees pictures, else every picture replaced by a note ([`in_words`]). With
/// no pictures the messages come back untouched, so a plain request is byte for byte what it was.
pub fn lift(messages: &[ChatMessage], vision: bool) -> Cow<'_, [ChatMessage]> {
    if !vision {
        return in_words(messages);
    }
    if !has_tool_images(messages) {
        return Cow::Borrowed(messages);
    }
    let mut out: Vec<ChatMessage> = Vec::with_capacity(messages.len() + 2);
    let mut pending = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        if m.role == MessageRole::Tool && !m.image_parts.is_empty() {
            let mut kept = m.clone();
            let images = std::mem::take(&mut kept.image_parts);
            let (here, gone): (Vec<_>, Vec<_>) =
                images.into_iter().partition(|img| img.path.is_file());
            if !gone.is_empty() {
                add_line(&mut kept.content, GONE_NOTE);
            }
            pending.extend(here);
            out.push(kept);
        } else {
            out.push(m.clone());
        }
        let batch_ends = messages
            .get(i + 1)
            .is_none_or(|next| next.role != MessageRole::Tool);
        if batch_ends && !pending.is_empty() {
            out.push(ChatMessage {
                role: MessageRole::User,
                content: LIFTED_HEADER.to_string(),
                tool_calls: Vec::new(),
                tool_call_id: None,
                reasoning_content: None,
                image_parts: std::mem::take(&mut pending),
            });
        }
    }
    Cow::Owned(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::types::ImageAttachment;

    fn png(dir: &std::path::Path, name: &str) -> ImageAttachment {
        let path = dir.join(name);
        std::fs::write(&path, [0x89, b'P', b'N', b'G']).unwrap();
        ImageAttachment::from_path(&path).unwrap()
    }

    fn msg(role: MessageRole, content: &str, images: Vec<ImageAttachment>) -> ChatMessage {
        ChatMessage {
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            reasoning_content: None,
            image_parts: images,
        }
    }

    #[test]
    fn a_request_with_no_tool_pictures_is_returned_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let messages = vec![
            msg(MessageRole::User, "hi", vec![png(dir.path(), "a.png")]),
            msg(MessageRole::Tool, "ok", Vec::new()),
        ];
        assert!(matches!(lift(&messages, true), Cow::Borrowed(_)));
    }

    #[test]
    fn a_blind_model_is_told_about_the_photo_it_is_not_shown() {
        let dir = tempfile::tempdir().unwrap();
        let messages = vec![
            msg(
                MessageRole::User,
                "what is this?",
                vec![png(dir.path(), "a.png")],
            ),
            msg(MessageRole::Assistant, "a goat", Vec::new()),
        ];
        let out = lift(&messages, false);
        assert!(out[0].image_parts.is_empty());
        assert_eq!(
            out[0].content,
            format!("what is this?\n{PHOTO_NOT_SHOWN_NOTE}")
        );
        assert_eq!(out[1].content, "a goat");
        assert!(matches!(lift(&messages[1..], false), Cow::Borrowed(_)));
    }

    #[test]
    fn a_picture_is_found_in_every_wire_format() {
        use serde_json::json;
        let picture = json!({"type": "image"});
        for body in [
            json!({"messages": [{"content": "hi"}, {"content": [{"type": "text"}, {"type": "image_url"}]}]}),
            json!({"input": [{"type": "function_call"}, {"content": [{"type": "input_image"}]}]}),
            json!({"messages": [{"content": [picture]}]}),
            json!({"messages": [{"content": [{"type": "tool_result", "content": [picture]}]}]}),
        ] {
            assert!(body_has_pictures(&body), "{body}");
        }
        for body in [
            json!({"messages": [{"content": "an image_url"}, {"content": [{"type": "text"}]}]}),
            json!({"messages": [{"content": [{"type": "tool_result", "content": "image"}]}]}),
            json!({}),
        ] {
            assert!(!body_has_pictures(&body), "{body}");
        }
    }

    #[test]
    fn pictures_follow_the_whole_run_of_tool_results_in_one_user_message() {
        let dir = tempfile::tempdir().unwrap();
        let messages = vec![
            msg(MessageRole::Assistant, "", Vec::new()),
            msg(MessageRole::Tool, "one", vec![png(dir.path(), "a.png")]),
            msg(MessageRole::Tool, "two", vec![png(dir.path(), "b.png")]),
            msg(MessageRole::Assistant, "done", Vec::new()),
        ];
        let out = lift(&messages, true);
        assert_eq!(out.len(), 5);
        assert!(out[1].image_parts.is_empty() && out[2].image_parts.is_empty());
        assert_eq!(out[3].role, MessageRole::User);
        assert_eq!(out[3].content, LIFTED_HEADER);
        assert_eq!(out[3].image_parts.len(), 2);
        assert_eq!(out[4].content, "done");
    }

    #[test]
    fn a_trailing_run_of_tool_results_still_gets_its_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let messages = vec![msg(
            MessageRole::Tool,
            "one",
            vec![png(dir.path(), "a.png")],
        )];
        let out = lift(&messages, true);
        assert_eq!(out.len(), 2);
        assert_eq!(out[1].image_parts.len(), 1);
    }

    #[test]
    fn a_model_that_cannot_see_gets_words_and_no_pictures() {
        let dir = tempfile::tempdir().unwrap();
        let messages = vec![msg(
            MessageRole::Tool,
            "slide 1",
            vec![png(dir.path(), "a.png")],
        )];
        let out = lift(&messages, false);
        assert_eq!(out.len(), 1);
        assert!(out[0].image_parts.is_empty());
        assert!(out[0].content.starts_with("slide 1\n"));
        assert!(out[0].content.contains("cannot see pictures"));
    }

    #[test]
    fn a_picture_whose_file_is_gone_is_said_so() {
        let dir = tempfile::tempdir().unwrap();
        let img = png(dir.path(), "a.png");
        std::fs::remove_file(&img.path).unwrap();
        let messages = [msg(MessageRole::Tool, "x", vec![img])];
        let out = lift(&messages, true);
        assert_eq!(out.len(), 1);
        assert!(out[0].content.contains("no longer there"));
    }
}
