//! One chat at a time at a screen or in the browser. Jobs beside the chat run at once
//! (`docs/WORK_STREAMS.md`), and two of them clicking one screen, or driving one Chrome, would
//! undo each other's steps. Code holds them apart: the first chat to click, type or open a page
//! keeps that screen or browser until its reply ends, and another chat's call is turned back with
//! words. Looking is never held.

use crate::{browser, computer_screen};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// How long a hold lasts with no further step, for a reply that ended without saying so.
const IDLE: Duration = Duration::from_secs(10 * 60);

/// Thing held, to the chat holding it and when that chat last used it.
static HELD: LazyLock<Mutex<HashMap<String, (String, Instant)>>> = LazyLock::new(Default::default);

fn held() -> MutexGuard<'static, HashMap<String, (String, Instant)>> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

fn word<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

/// What this call takes hold of, and what to call it. `None` for a call that only looks and for
/// every other tool.
fn wanted(tool: &str, args: &Value) -> Option<(String, &'static str)> {
    if tool == computer_screen::TOOL && computer_screen::drives(args) {
        let screen = format!("screen:{}/{}", word(args, "host"), word(args, "phone"));
        return Some((screen, "that screen"));
    }
    let drives_page = tool == browser::TOOL
        && matches!(
            word(args, "action"),
            "focus" | "open" | "close" | "act" | "act_batch"
        );
    drives_page.then(|| ("browser".to_string(), "the browser"))
}

/// Takes, or keeps, the hold this call needs for `chat`. The error is what the model is told.
pub fn take(tool: &str, args: &Value, chat: &str) -> Result<(), String> {
    take_at(tool, args, chat, Instant::now())
}

fn take_at(tool: &str, args: &Value, chat: &str, now: Instant) -> Result<(), String> {
    let Some((thing, name)) = wanted(tool, args) else {
        return Ok(());
    };
    let mut held = held();
    if let Some((other, used)) = held.get(&thing)
        && other != chat
        && now.duration_since(*used) < IDLE
    {
        return Err(format!(
            "Not done: another job beside this chat is using {name}, and two at once would undo each other's steps. Carry on with what does not need it. If nothing is left, say so in your reply."
        ));
    }
    held.insert(thing, (chat.to_string(), now));
    Ok(())
}

/// The chat's reply ended: what it held is free.
pub fn release(chat: &str) {
    held().retain(|_, (holder, _)| holder != chat);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_screen_is_one_chat_at_a_time_until_its_reply_ends() {
        let click = json!({"action": "act", "host": "hands-test-desk"});
        let look = json!({"action": "look", "host": "hands-test-desk"});
        let elsewhere = json!({"action": "act", "host": "hands-test-laptop"});
        let now = Instant::now();
        let screen = computer_screen::TOOL;
        assert!(take_at(screen, &click, "web:one", now).is_ok());
        assert!(take_at(screen, &click, "web:one", now).is_ok());
        assert!(take_at(screen, &click, "web:two", now).is_err());
        assert!(take_at(screen, &look, "web:two", now).is_ok());
        assert!(take_at(screen, &elsewhere, "web:two", now).is_ok());
        release("web:one");
        assert!(take_at(screen, &click, "web:two", now).is_ok());
        assert!(take_at(screen, &click, "web:one", now + IDLE).is_ok());
        release("web:one");
        release("web:two");
    }

    #[test]
    fn opening_a_page_holds_the_browser_and_reading_one_does_not() {
        let open = json!({"action": "open", "url": "https://example.com"});
        assert!(wanted(browser::TOOL, &open).is_some());
        assert!(wanted(browser::TOOL, &json!({"action": "look"})).is_none());
        assert!(wanted("vault_search", &open).is_none());
    }
}
