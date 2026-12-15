//! Session taint: once a tool returns content an outsider could have
//! written, later privileged calls are held to a stricter policy no matter
//! what the model says.

use regex::Regex;
use std::collections::{HashMap, HashSet};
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
    // The pages of a note, drawn and shown: a picture can carry words as text can.
    "office_check",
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
    // What a web page said, read in a test lane. Starting and finishing a run stay clean (`stays_clean`).
    "e2e",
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

/// The source a local read-only look on the owner's computer (`ls`, `cat`, `git log` inside a
/// project folder) leaves behind. Its text may come from other people, so the chat counts as
/// tainted for every rule, but it can carry nothing out, so a second such look need not ask. Any
/// other source replaces it, and it is stored like any source, so a later turn knows it was soft.
pub const SOFT_SOURCE: &str = "host_run_look";

/// Whether `source` is [`SOFT_SOURCE`].
pub fn is_soft_source(source: &str) -> bool {
    source == SOFT_SOURCE
}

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

/// Called with the source when a tracker first becomes tainted, and again when a hard source
/// replaces a soft one.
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
    /// Something this turn took in (a tool's result, the prompt itself) tainted it, as opposed to
    /// a mark only an earlier turn's stamp left ([`TaintTracker::mark_inherited`]).
    fresh: Arc<AtomicBool>,
    driver_turn: Arc<AtomicBool>,
    resumed_by_answer: Arc<AtomicBool>,
    fetches: Arc<std::sync::atomic::AtomicUsize>,
    /// Spills this session wrote before any hard taint, and whether the chat was softly tainted
    /// then. Memory only, so no tool argument can add one; the files sit in the vault's `_data`,
    /// which file tools and the sandboxed shell cannot write.
    spills: Arc<Mutex<HashMap<String, bool>>>,
    /// This session ran a cloud read or a cloud allow: the push tripwire, for a store that failed.
    cloud_use: Arc<AtomicBool>,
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

    /// Record that `tool_name` returned untrusted content. The first source is kept for the
    /// denial message, except that a soft source ([`SOFT_SOURCE`]) gives way to the first hard one:
    /// the chat is then hard tainted, and the hook hears the hard source too.
    pub fn mark(&self, tool_name: &str) {
        self.fresh.store(true, Ordering::Relaxed);
        self.set_source(tool_name);
    }

    /// Start the turn tainted by what an earlier turn left in the model's view (its reply's
    /// stamp), not by anything this turn read. It counts for every rule exactly as [`Self::mark`]
    /// does, and the reply this turn writes is stamped the same way, so the chat stays tainted for
    /// as long as the view holds the mark. The one difference is [`Self::is_fresh`]: it stays false
    /// until this turn reads something itself. A source nobody could read back counts as read now,
    /// so a store that failed never loosens a rule.
    pub fn mark_inherited(&self, source: &str) {
        if source == hq_db::thread_taint::UNREADABLE_SOURCE {
            self.fresh.store(true, Ordering::Relaxed);
        }
        self.set_source(source);
    }

    /// Whether this turn itself read outside text (a tool result, or a prompt that carries it),
    /// not just inherited a mark from an earlier turn. A rule that is about what this turn's own
    /// words may have been shaped by, such as starting a local coding helper from the owner's
    /// fresh instruction, asks this; a rule about something leaving HQ asks [`Self::is_tainted`].
    pub fn is_fresh(&self) -> bool {
        self.fresh.load(Ordering::Relaxed)
    }

    fn set_source(&self, tool_name: &str) {
        let fire = {
            let mut guard = self.source.lock().expect("TaintTracker lock poisoned");
            let replace = match guard.as_deref() {
                None => true,
                Some(current) => is_soft_source(current) && !is_soft_source(tool_name),
            };
            if replace {
                *guard = Some(tool_name.to_string());
            }
            replace
        };
        if fire
            && let Some(hook) = &*self
                .on_first_mark
                .lock()
                .expect("TaintTracker lock poisoned")
        {
            hook(tool_name);
        }
    }

    /// Record that HQ just spilled `reference`, which can hold no worse than what the chat has
    /// read by now. A spill written after a hard taint is never recorded.
    pub fn note_spill(&self, reference: &str) {
        if !self.is_hard_tainted() {
            let soft = self.is_tainted();
            self.spills
                .lock()
                .expect("TaintTracker lock poisoned")
                .insert(reference.to_string(), soft);
        }
    }

    /// Whether a recorded spill was written while softly tainted (`Some(true)`) or clean
    /// (`Some(false)`). `None` for any other ref.
    pub fn spill_was_soft(&self, reference: &str) -> Option<bool> {
        self.spills
            .lock()
            .expect("TaintTracker lock poisoned")
            .get(reference.trim())
            .copied()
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

    /// Whether anything but a soft read ([`SOFT_SOURCE`]) tainted the session: a web page, mail,
    /// another agent, an outside file, a command the owner approved. A soft taint still holds every
    /// outward-facing rule; it only lets one more local read-only look run with no card.
    pub fn is_hard_tainted(&self) -> bool {
        self.source().is_some_and(|s| !is_soft_source(&s))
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

    /// Remember that this session ran a cloud read or a command covered by a cloud allow.
    pub fn set_cloud_use(&self) {
        self.cloud_use.store(true, Ordering::Relaxed);
    }

    pub fn used_cloud(&self) -> bool {
        self.cloud_use.load(Ordering::Relaxed)
    }

    /// Mark the session as one nobody is there to approve: a watch firing, a
    /// turn the web driver or a follow-up started. Shared with sub-agents.
    pub fn set_unattended(&self) {
        self.unattended.store(true, Ordering::Relaxed);
    }

    pub fn is_unattended(&self) -> bool {
        self.unattended.load(Ordering::Relaxed)
    }

    /// Mark the session as a turn the owner's answer to a parked request started: it has someone to
    /// ask (so it is not unattended) but the owner did not type it. Shared with sub-agents.
    pub fn set_resumed_by_answer(&self) {
        self.resumed_by_answer.store(true, Ordering::Relaxed);
    }

    pub fn is_resumed_by_answer(&self) -> bool {
        self.resumed_by_answer.load(Ordering::Relaxed)
    }

    /// Whether nobody typed this turn: an unattended one, or one an answer started. Every rule
    /// that says "nothing from a turn nobody typed" reads this, never `is_unattended` alone.
    pub fn is_not_typed(&self) -> bool {
        self.is_unattended() || self.is_resumed_by_answer()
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

#[cfg(test)]
mod soft_tests {
    use super::*;

    #[test]
    fn a_soft_source_counts_as_tainted_but_not_hard_tainted() {
        let t = TaintTracker::new();
        assert!(!t.is_tainted() && !t.is_hard_tainted());
        t.mark(SOFT_SOURCE);
        assert!(t.is_tainted());
        assert!(!t.is_hard_tainted());
        assert_eq!(t.source().as_deref(), Some(SOFT_SOURCE));
    }

    #[test]
    fn a_hard_source_replaces_a_soft_one_and_tells_the_hook_again() {
        let t = TaintTracker::new();
        let heard = Arc::new(Mutex::new(Vec::<String>::new()));
        let h = heard.clone();
        t.on_first_mark(Box::new(move |s| h.lock().unwrap().push(s.to_string())));
        t.mark(SOFT_SOURCE);
        t.mark(SOFT_SOURCE);
        t.mark("web_fetch");
        t.mark("vault_read");
        assert!(t.is_hard_tainted());
        assert_eq!(t.source().as_deref(), Some("web_fetch"));
        assert_eq!(*heard.lock().unwrap(), vec![SOFT_SOURCE, "web_fetch"]);
        // A soft mark after a hard one changes nothing.
        t.mark(SOFT_SOURCE);
        assert_eq!(t.source().as_deref(), Some("web_fetch"));
    }

    #[test]
    fn an_approved_command_taints_hard_under_its_own_name() {
        let t = TaintTracker::new();
        t.mark("host_run");
        assert!(t.is_hard_tainted());
    }

    #[test]
    fn an_inherited_mark_taints_for_every_rule_but_is_not_fresh_until_this_turn_reads() {
        let t = TaintTracker::new();
        let heard = Arc::new(Mutex::new(Vec::<String>::new()));
        let h = heard.clone();
        t.on_first_mark(Box::new(move |s| h.lock().unwrap().push(s.to_string())));
        t.mark_inherited("web_fetch");
        assert!(t.is_tainted() && t.is_hard_tainted() && !t.is_fresh());
        // The reply this turn writes is still stamped, so the view keeps holding the mark.
        assert_eq!(*heard.lock().unwrap(), vec!["web_fetch"]);
        t.mark("vault_read");
        assert!(t.is_fresh());
        assert_eq!(t.source().as_deref(), Some("web_fetch"));
    }

    #[test]
    fn an_unreadable_stamp_counts_as_read_this_turn() {
        let t = TaintTracker::new();
        t.mark_inherited(hq_db::thread_taint::UNREADABLE_SOURCE);
        assert!(t.is_tainted() && t.is_fresh());
    }

    #[test]
    fn a_clean_tracker_is_not_fresh() {
        assert!(!TaintTracker::new().is_fresh());
    }
}
