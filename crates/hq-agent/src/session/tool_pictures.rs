//! Pictures a tool returned (`look_at_image`), from the tool's result to the model's request.
//!
//! The result's picture files wait here by call id until `process_tool_results` puts them on the
//! call's tool message. A picture is dear (about a thousand tokens each, on every request that
//! carries it), so what goes to the model is limited when a request is built, not when the
//! message is stored: the history keeps them, the request holds the newest few and none from
//! before the model last answered in words, since that answer is what it made of them.

use hq_core::types::{ChatMessage, ImageAttachment, MessageRole, ToolResult};

use super::AgentSession;

/// The most pictures one request carries. Older ones are left out, newest kept.
pub const MAX_PICTURES_PER_REQUEST: usize = 4;

/// Said on a tool result whose picture was left out of the request.
const LEFT_OUT: &str = "[The picture that came with this result is no longer shown. Look at the file again if you need to.]";

impl AgentSession {
    /// Remember the pictures `result` carries until the call's tool message is made.
    pub(super) fn stash_tool_pictures(&self, call_id: &str, result: &ToolResult) {
        let pictures = result.images();
        if pictures.is_empty() {
            return;
        }
        self.tool_pictures
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(call_id.to_string(), pictures);
    }

    /// The pictures of call `call_id`, once.
    pub(super) fn take_tool_pictures(&self, call_id: &str) -> Vec<ImageAttachment> {
        self.tool_pictures
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(call_id)
            .unwrap_or_default()
    }
}

/// Leave pictures out of `messages` (a request, not the stored history) until it carries at most
/// [`MAX_PICTURES_PER_REQUEST`], and none from before the last time the model answered in words.
pub fn limit_for_request(messages: &mut [ChatMessage]) {
    if !messages
        .iter()
        .any(|m| m.role == MessageRole::Tool && !m.image_parts.is_empty())
    {
        return;
    }
    // The model has said what it saw: pictures from before that are not shown again.
    let answered = messages
        .iter()
        .rposition(|m| m.role == MessageRole::Assistant && m.tool_calls.is_empty())
        .map_or(0, |i| i + 1);
    for m in &mut messages[..answered] {
        leave_out(m, usize::MAX);
    }
    let mut over = messages[answered..]
        .iter()
        .filter(|m| m.role == MessageRole::Tool)
        .map(|m| m.image_parts.len())
        .sum::<usize>()
        .saturating_sub(MAX_PICTURES_PER_REQUEST);
    for m in &mut messages[answered..] {
        if over == 0 {
            break;
        }
        over -= leave_out(m, over);
    }
}

/// Drop up to `n` of the oldest pictures of a tool message and say so. How many went.
fn leave_out(m: &mut ChatMessage, n: usize) -> usize {
    if m.role != MessageRole::Tool || m.image_parts.is_empty() {
        return 0;
    }
    let drop = n.min(m.image_parts.len());
    m.image_parts.drain(..drop);
    if !m.content.is_empty() {
        m.content.push('\n');
    }
    m.content.push_str(LEFT_OUT);
    drop
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pic() -> ImageAttachment {
        ImageAttachment::from_path(std::path::Path::new("/tmp/x.png")).unwrap()
    }

    fn tool(n: usize) -> ChatMessage {
        msg(MessageRole::Tool, "result", vec![pic(); n])
    }

    fn msg(role: MessageRole, content: &str, image_parts: Vec<ImageAttachment>) -> ChatMessage {
        ChatMessage {
            role,
            content: content.into(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            reasoning_content: None,
            image_parts,
        }
    }

    fn shown(messages: &[ChatMessage]) -> usize {
        messages.iter().map(|m| m.image_parts.len()).sum()
    }

    #[test]
    fn a_request_within_the_cap_is_left_alone() {
        let mut m = vec![tool(1), tool(2)];
        limit_for_request(&mut m);
        assert_eq!(shown(&m), 3);
        assert_eq!(m[0].content, "result");
    }

    #[test]
    fn past_the_cap_the_oldest_pictures_go_and_the_newest_stay() {
        let mut m = vec![tool(2), tool(2), tool(2)];
        limit_for_request(&mut m);
        assert_eq!(shown(&m), MAX_PICTURES_PER_REQUEST);
        assert!(m[0].image_parts.is_empty());
        assert!(m[0].content.contains("no longer shown"));
        assert_eq!(m[1].image_parts.len(), 2);
        assert_eq!(m[2].image_parts.len(), 2);
        assert_eq!(m[1].content, "result");
    }

    #[test]
    fn one_message_can_lose_some_of_its_pictures() {
        let mut m = vec![tool(3), tool(3)];
        limit_for_request(&mut m);
        assert_eq!(m[0].image_parts.len(), 1);
        assert_eq!(m[1].image_parts.len(), 3);
    }

    #[test]
    fn pictures_from_before_the_models_last_answer_in_words_are_not_shown_again() {
        let mut m = vec![
            msg(MessageRole::Assistant, "", Vec::new()),
            tool(1),
            msg(MessageRole::Assistant, "The title is cut off.", Vec::new()),
            msg(MessageRole::User, "fix it", Vec::new()),
            tool(1),
        ];
        limit_for_request(&mut m);
        assert!(m[1].image_parts.is_empty());
        assert_eq!(m[4].image_parts.len(), 1);
    }

    #[test]
    fn an_assistant_turn_that_calls_tools_is_not_an_answer() {
        let mut call = msg(MessageRole::Assistant, "checking", Vec::new());
        call.tool_calls.push(hq_core::types::ToolCall {
            id: "1".into(),
            name: "look_at_image".into(),
            arguments: serde_json::json!({}),
        });
        let mut m = vec![tool(1), call, tool(1)];
        limit_for_request(&mut m);
        assert_eq!(shown(&m), 2);
    }

    #[test]
    fn a_users_own_pictures_are_never_touched() {
        let mut m = vec![
            msg(MessageRole::User, "look", vec![pic(); 6]),
            msg(MessageRole::Assistant, "ok", Vec::new()),
            tool(1),
        ];
        limit_for_request(&mut m);
        assert_eq!(m[0].image_parts.len(), 6);
        assert_eq!(m[2].image_parts.len(), 1);
    }
}
