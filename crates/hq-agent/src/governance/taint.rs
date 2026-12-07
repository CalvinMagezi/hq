//! Session taint: once a tool returns content an outsider could have
//! written, later privileged calls are held to a stricter policy no matter
//! what the model says.

use regex::Regex;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

/// Tools whose results carry text from outside the operator's control: the
/// web, email, converted documents, other agents' mailboxes, terminal output
/// of other agents, and vault notes (which hold clipped pages and mail).
const UNTRUSTED_SOURCE_TOOLS: &[&str] = &[
    "web_fetch",
    "web_search",
    "github_read",
    "github_clone",
    "google_workspace",
    "convert_to_markdown",
    "vault_import",
    // A workbook, document or deck someone else made, opened as a note.
    "office_open",
    "ocr_extract_text",
    // A picture can carry words (a screenshot of a page) as text can.
    "look_at_image",
    "agent_read_inbox",
    "harness_session_logs",
    "harness_session_pending",
    "harness_session_events",
    "task_decisions",
    "host_read",
    // What a command printed on the owner's computer: a pull request's text, a file, a log.
    "host_run",
    // What a tool that reads folders printed. One with no folders stays clean (`stays_clean`).
    "my_tool",
    "session_search",
    "history_restore",
    // The summary is clean (`stays_clean`); the topic's own messages are not.
    "topic_read",
    "tool_output_read",
    "vault_read",
    "vault_batch_read",
    "vault_read_section",
    "vault_search",
    "vault_find",
    "vault_find_similar",
    "vault_context",
    "context_packet",
    "subagent_run_status",
    "subagent_run_result",
    "hq",
];

/// Tool category whose every member is an untrusted source.
const UNTRUSTED_SOURCE_CATEGORY: &str = "remote_mcp";

/// Whether a tool's result should taint the session. A device tool of the read risk class
/// is one: calendar titles and message senders come from other people.
pub fn is_untrusted_source(tool_name: &str, category: &str) -> bool {
    category == UNTRUSTED_SOURCE_CATEGORY
        || UNTRUSTED_SOURCE_TOOLS.contains(&tool_name)
        || hq_tools::device_actions::is_untrusted_source(tool_name)
}

/// A host name in the owner's words: in a URL, or bare like `docs.example.com`.
static OWNER_HOST: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b((?:[a-z0-9](?:[a-z0-9-]*[a-z0-9])?\.)+[a-z]{2,63})\b")
        .expect("static host pattern must compile")
});

/// Called once, with the source, the first time a tracker becomes tainted.
pub type MarkHook = Box<dyn Fn(&str) + Send + Sync>;

/// A shareable [`MarkHook`], for a caller that hands one to a builder.
pub type TaintSink = Arc<dyn Fn(&str) + Send + Sync>;

/// Called with the addresses a tracker has just learned, so they outlive the turn.
pub type SeenHook = Box<dyn Fn(&[String]) + Send + Sync>;

/// Session-scoped taint flag, shared by every governed tool in a session and
/// by the sub-agents it spawns, so delegation cannot launder it. It also
/// carries the two facts the tainted-session rules need beside it: which hosts
/// the owner named in their own messages, and whether anyone is there to ask.
#[derive(Clone, Default)]
pub struct TaintTracker {
    source: Arc<Mutex<Option<String>>>,
    on_first_mark: Arc<Mutex<Option<MarkHook>>>,
    owner_hosts: Arc<Mutex<HashSet<String>>>,
    seen_urls: Arc<Mutex<HashSet<String>>>,
    on_new_urls: Arc<Mutex<Option<SeenHook>>>,
    unattended: Arc<AtomicBool>,
    driver_turn: Arc<AtomicBool>,
    fetches: Arc<std::sync::atomic::AtomicUsize>,
}

impl std::fmt::Debug for TaintTracker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaintTracker")
            .field("source", &self.source())
            .field("unattended", &self.is_unattended())
            .finish()
    }
}

impl TaintTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record that `tool_name` returned untrusted content. The first source
    /// is kept for the denial message.
    pub fn mark(&self, tool_name: &str) {
        let first = {
            let mut guard = self.source.lock().expect("TaintTracker lock poisoned");
            let first = guard.is_none();
            if first {
                *guard = Some(tool_name.to_string());
            }
            first
        };
        if first
            && let Some(hook) = &*self
                .on_first_mark
                .lock()
                .expect("TaintTracker lock poisoned")
        {
            hook(tool_name);
        }
    }

    /// Run `hook` when this tracker first becomes tainted, so the mark can outlive the session
    /// even if the turn dies right after the read.
    pub fn on_first_mark(&self, hook: MarkHook) {
        *self
            .on_first_mark
            .lock()
            .expect("TaintTracker lock poisoned") = Some(hook);
    }

    /// The tool that first tainted this session, if any.
    pub fn source(&self) -> Option<String> {
        self.source
            .lock()
            .expect("TaintTracker lock poisoned")
            .clone()
    }

    pub fn is_tainted(&self) -> bool {
        self.source().is_some()
    }

    /// Remember the hosts named in text the owner wrote themselves (their chat
    /// messages, a watch they created). Never text a tool returned or HQ wrote.
    pub fn note_owner_words(&self, text: &str) {
        self.note_seen_text(text);
        let mut hosts = self.owner_hosts.lock().expect("TaintTracker lock poisoned");
        for m in OWNER_HOST.captures_iter(text).filter_map(|c| c.get(1)) {
            hosts.insert(m.as_str().to_ascii_lowercase());
        }
    }

    /// Remember every address in `text` that HQ saw arrive from outside: a search result, a
    /// fetched page, the owner's own message. Never text the model wrote.
    pub fn note_seen_text(&self, text: &str) {
        let fresh: Vec<String> = {
            let mut seen = self.seen_urls.lock().expect("TaintTracker lock poisoned");
            super::seen_urls::extract(text)
                .into_iter()
                .filter(|u| seen.len() < super::seen_urls::MAX_SEEN && seen.insert(u.clone()))
                .collect()
        };
        if fresh.is_empty() {
            return;
        }
        if let Some(hook) = &*self.on_new_urls.lock().expect("TaintTracker lock poisoned") {
            hook(&fresh);
        }
    }

    /// Start with addresses an earlier turn of the thread saw. Not reported to the hook again.
    pub fn load_seen(&self, urls: impl IntoIterator<Item = String>) {
        let mut seen = self.seen_urls.lock().expect("TaintTracker lock poisoned");
        for u in urls {
            if seen.len() < super::seen_urls::MAX_SEEN {
                seen.insert(u);
            }
        }
    }

    pub fn on_new_urls(&self, hook: SeenHook) {
        *self.on_new_urls.lock().expect("TaintTracker lock poisoned") = Some(hook);
    }

    /// Whether `raw` is, after normalizing, exactly an address HQ saw arrive from outside.
    pub fn url_seen(&self, raw: &str) -> bool {
        super::seen_urls::normalize(raw).is_some_and(|n| {
            self.seen_urls
                .lock()
                .expect("TaintTracker lock poisoned")
                .contains(&n)
        })
    }

    /// Whether `host` is one the owner named, or a subdomain of one.
    pub fn owner_named_host(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let hosts = self.owner_hosts.lock().expect("TaintTracker lock poisoned");
        hosts
            .iter()
            .any(|named| host == *named || host.ends_with(&format!(".{named}")))
    }

    /// Counts a `web_fetch` made after the session was tainted and returns how many there have
    /// been, so a run that picks among seen addresses cannot leak more than a few bits.
    pub fn count_fetch(&self) -> usize {
        self.fetches.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Mark the session as one nobody is there to approve: a watch firing, a
    /// turn the web driver or a follow-up started. Shared with sub-agents.
    pub fn set_unattended(&self) {
        self.unattended.store(true, Ordering::Relaxed);
    }

    pub fn is_unattended(&self) -> bool {
        self.unattended.load(Ordering::Relaxed)
    }

    /// Mark the session as one the web session driver started to steer a helper its chat drives.
    /// Shared with sub-agents. It changes nothing by itself: only the one call in
    /// `tainted_calls::driver_send_allowed` reads it.
    pub fn set_driver_turn(&self) {
        self.driver_turn.store(true, Ordering::Relaxed);
    }

    pub fn is_driver_turn(&self) -> bool {
        self.driver_turn.load(Ordering::Relaxed)
    }
}
