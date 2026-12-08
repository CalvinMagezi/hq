//! Pictures that come back from a tool.
//!
//! A tool result can carry pictures (`ChatMessage::image_parts` on a `Tool` message). The chat
//! completions and Responses wires take images in a user turn only, so [`lift`] moves them there:
//! after the run of tool results they belong to, one user message holds the pictures. A model that
//! cannot see pictures gets one line of words on the tool result instead, and the pictures are
//! dropped. The Anthropic wire puts them inside the `tool_result` block and does not use this.

use std::borrow::Cow;

use hq_core::types::{ChatMessage, MessageRole};

/// Heads the user message that carries the pictures of the tool results above it.
pub const LIFTED_HEADER: &str = "[Pictures returned by the tool call(s) above, in call order.]";

/// Added to a tool result whose picture the model cannot be shown.
pub const NOT_SHOWN_NOTE: &str = "[A picture came with this result, but this model cannot see pictures. ocr_extract_text reads the words in the image file.]";

/// Added to a tool result whose picture file is gone.
pub const GONE_NOTE: &str = "[A picture came with this result, but its file is no longer there.]";

/// Whether `m` is the user message [`lift`] made for a run of tool results.
pub fn is_lifted(m: &ChatMessage) -> bool {
    m.role == MessageRole::User && m.content == LIFTED_HEADER
}

fn has_tool_images(messages: &[ChatMessage]) -> bool {
    messages
        .iter()
        .any(|m| m.role == MessageRole::Tool && !m.image_parts.is_empty())
}

/// `messages` with every tool result's pictures moved into a user message after its run of tool
/// results (when `vision`) or replaced by a note (when not). With no pictures on any tool result
/// the messages come back untouched, so a plain request is byte for byte what it was.
pub fn lift(messages: &[ChatMessage], vision: bool) -> Cow<'_, [ChatMessage]> {
    if !has_tool_images(messages) {
        return Cow::Borrowed(messages);
    }
    let mut out: Vec<ChatMessage> = Vec::with_capacity(messages.len() + 2);
    let mut pending = Vec::new();
    for (i, m) in messages.iter().enumerate() {
        if m.role == MessageRole::Tool && !m.image_parts.is_empty() {
            let mut kept = m.clone();
            let images = std::mem::take(&mut kept.image_parts);
            let (here, gone): (Vec<_>, Vec<_>) = if vision {
                images.into_iter().partition(|img| img.path.is_file())
            } else {
                (Vec::new(), images)
            };
            if !gone.is_empty() {
                let note = if vision { GONE_NOTE } else { NOT_SHOWN_NOTE };
                if !kept.content.is_empty() {
                    kept.content.push('\n');
                }
                kept.content.push_str(note);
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
