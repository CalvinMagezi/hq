//! One chat at a time at a screen or in the browser. Jobs beside the chat run at once
//! (`docs/WORK_STREAMS.md`), and two of them clicking one screen, or driving one Chrome, would
//! undo each other's steps. Code holds them apart: the first chat to click, type or open a page
//! keeps that screen or browser until its reply ends, and another chat's call is turned back with
//! words. Looking is never held.
//!
//! Files are not held, so no job waits on another. Instead, writing the whole of a note or file
//! that another chat changed while this reply worked is turned back once, so the model reads it
//! again and keeps what was added. What a shell command writes is not seen.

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

/// Who changed which file, in order. Kept only while some reply is running.
#[derive(Default)]
struct Files {
    /// The number of the last change.
    last: u64,
    /// Chat with a reply running, to the number of the last change before its first call.
    since: HashMap<String, u64>,
    /// File, to the number of each chat's last change to it.
    changed: HashMap<String, HashMap<String, u64>>,
    /// Chat and file, to the last change that chat has been told about.
    told: HashMap<(String, String), u64>,
}

static FILES: LazyLock<Mutex<Files>> = LazyLock::new(Default::default);

fn files() -> MutexGuard<'static, Files> {
    FILES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The files this call changes, each with whether it replaces the whole of what is there
/// without checking it first.
fn written(tool: &str, args: &Value) -> Vec<(String, bool)> {
    let file = |place: &str, path: &str, whole: bool| {
        let path = path.trim_start_matches("./").trim_start_matches('/');
        (!path.is_empty()).then(|| (format!("{place}:{path}"), whole))
    };
    // With `if_hash` the note tools refuse a changed note themselves.
    let unchecked = word(args, "if_hash").is_empty();
    match tool {
        "vault_write_note" | "vault_patch_section" => file("vault", word(args, "path"), unchecked)
            .into_iter()
            .collect(),
        "vault_append_note" | "vault_frontmatter_update" => {
            file("vault", word(args, "path"), false)
                .into_iter()
                .collect()
        }
        "office_edit" => file("vault", word(args, "note"), false)
            .into_iter()
            .collect(),
        "write_file" => file("disk", word(args, "file_path"), true)
            .into_iter()
            .collect(),
        "edit_file" => file("disk", word(args, "file_path"), false)
            .into_iter()
            .collect(),
        "file_edit_batch" => args
            .get("edits")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|edit| file("disk", word(edit, "file_path"), false))
            .collect(),
        "host_file" if matches!(word(args, "action"), "put" | "send") => {
            let replaces = args.get("replace").and_then(Value::as_bool) == Some(true);
            file(
                &crate::host_file::dest_host_of(args),
                &crate::host_file::dest_path_of(args),
                replaces,
            )
            .into_iter()
            .collect()
        }
        _ => Vec::new(),
    }
}

impl Files {
    /// Notes what `chat` is about to change. The error is what the model is told.
    fn change(&mut self, tool: &str, args: &Value, chat: &str) -> Result<(), String> {
        let since = *self.since.entry(chat.to_string()).or_insert(self.last);
        let written = written(tool, args);
        for (file, whole) in &written {
            let key = (chat.to_string(), file.clone());
            let seen = self.told.get(&key).copied().unwrap_or(0).max(since);
            let missed = self
                .changed
                .get(file)
                .is_some_and(|by| by.iter().any(|(other, at)| other != chat && *at > seen));
            if *whole && missed {
                self.told.insert(key, self.last);
                let name = file.split_once(':').map_or(file.as_str(), |(_, path)| path);
                return Err(format!(
                    "Not done: another job beside this chat changed {name} while you worked, and writing over it could lose that. Read it again, then write it with what was added kept."
                ));
            }
        }
        for (file, _) in written {
            self.last += 1;
            self.changed
                .entry(file)
                .or_default()
                .insert(chat.to_string(), self.last);
        }
        Ok(())
    }

    fn end(&mut self, chat: &str) {
        self.since.remove(chat);
        self.told.retain(|(holder, _), _| holder != chat);
        if self.since.is_empty() {
            self.changed.clear();
        }
    }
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

/// Takes, or keeps, what this call needs for `chat`. The error is what the model is told.
pub fn take(tool: &str, args: &Value, chat: &str) -> Result<(), String> {
    take_at(tool, args, chat, Instant::now())?;
    files().change(tool, args, chat)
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
    files().end(chat);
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
    fn writing_over_another_jobs_change_is_turned_back_once() {
        let mut files = Files::default();
        let write = json!({"path": "Notebooks/plan.md", "content": "x"});
        let other = json!({"path": "Notebooks/other.md"});
        let whole = "vault_write_note";
        // Both jobs are at work before either writes.
        assert!(files.change("vault_read", &write, "web:one").is_ok());
        assert!(files.change("vault_read", &write, "web:two").is_ok());
        assert!(files.change(whole, &write, "web:one").is_ok());
        assert!(files.change(whole, &write, "web:one").is_ok());
        assert!(files.change(whole, &other, "web:two").is_ok());
        let turned_back = files.change(whole, &write, "web:two").unwrap_err();
        assert!(turned_back.contains("Notebooks/plan.md"), "{turned_back}");
        // Told once: it has read the file again and writes.
        assert!(files.change(whole, &write, "web:two").is_ok());
        // Now the first one holds an old copy.
        assert!(files.change(whole, &write, "web:one").is_err());
    }

    #[test]
    fn adding_to_a_file_is_never_turned_back_but_still_counts() {
        let mut files = Files::default();
        let note = json!({"path": "Notebooks/log.md", "content": "x"});
        let disk = json!({"file_path": "/work/log.md"});
        assert!(files.change("vault_search", &note, "web:one").is_ok());
        assert!(files.change("vault_write_note", &note, "web:two").is_ok());
        assert!(files.change("vault_append_note", &note, "web:one").is_ok());
        // Adding did not let the first job overwrite what the second wrote.
        assert!(files.change("vault_write_note", &note, "web:one").is_err());
        assert!(files.change("edit_file", &disk, "web:two").is_ok());
        assert!(files.change("edit_file", &disk, "web:one").is_ok());
        assert!(files.change("write_file", &disk, "web:one").is_err());
    }

    #[test]
    fn a_reply_that_starts_later_writes_freely_and_a_checked_write_is_left_to_the_tool() {
        let mut files = Files::default();
        let note = json!({"path": "Notebooks/brief.md"});
        let checked = json!({"path": "Notebooks/brief.md", "if_hash": "abc"});
        let whole = "vault_write_note";
        assert!(files.change(whole, &note, "web:main").is_ok());
        assert!(files.change(whole, &note, "web:part").is_ok());
        assert!(files.change(whole, &checked, "web:main").is_ok());
        files.end("web:part");
        // The step that puts results together begins after the parts have written.
        assert!(files.change(whole, &note, "web:join").is_ok());
        files.end("web:main");
        files.end("web:join");
        assert!(files.changed.is_empty());
    }

    #[test]
    fn opening_a_page_holds_the_browser_and_reading_one_does_not() {
        let open = json!({"action": "open", "url": "https://example.com"});
        assert!(wanted(browser::TOOL, &open).is_some());
        assert!(wanted(browser::TOOL, &json!({"action": "look"})).is_none());
        assert!(wanted("vault_search", &open).is_none());
    }
}
