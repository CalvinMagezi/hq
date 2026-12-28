//! Session taint: once a tool returns content an outsider could have
//! written, later privileged calls are held to a stricter policy no matter
//! what the model says.

use hq_tool_api::traits::{self, Trait};
use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

/// The source a local read-only look on the owner's computer (`ls`, `cat`, `git log` inside a
/// project folder) leaves behind. Its text may come from other people, so the chat counts as
/// tainted for every rule, but it can carry nothing out, so a second such look need not ask. Any
/// other source replaces it, and it is stored like any source, so a later turn knows it was soft.
pub const SOFT_SOURCE: &str = "host_run_look";

/// Source label for a CI failure wake on an internal repository.
pub const INTERNAL_CI_FAILURE_SOURCE: &str = "CI failure output";

/// Source label for a `report_review` verdict on a tracked task.
pub const INTERNAL_REVIEW_VERDICT_SOURCE: &str = "report_review";

/// Provenance class of the untrusted content a session has read.
///
/// Ordered from cleanest to most untrusted: `Clean < Soft < Internal < External`.
/// A higher-risk read always escalates provenance; a lower-risk read never weakens it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum TaintProvenance {
    /// No untrusted content has been read.
    #[default]
    Clean,
    /// Local read-only look on the owner's computer (`host_run_look`).
    Soft,
    /// Internal repo/CI/review reads (`github_read` on allowlisted repos,
    /// `harness_session_logs`, `host_run`, `vault_read`, or internal repo events).
    Internal,
    /// External untrusted reads (`web_fetch`, `web_search`, `github_read` on
    /// non-allowlisted repos, email, remote MCP, device reads, or unknown sources).
    External,
}

/// Runtime-set internal repo event sources whose default provenance is `TaintProvenance::Internal`.
///
/// Tool outputs (`github_read`, `vault_read`, `host_run`, `harness_session_logs`) fail closed to
/// `External` here and are only classified as `Internal` in `GovernedTool::taint_source_of_run`
/// after verifying their repository, note provenance, or session scope.
const INTERNAL_SOURCE_NAMES: &[&str] =
    &[INTERNAL_CI_FAILURE_SOURCE, INTERNAL_REVIEW_VERDICT_SOURCE];

/// Classify a source string into its default [`TaintProvenance`].
pub fn classify_source_provenance(source: &str) -> TaintProvenance {
    if is_soft_source(source) {
        TaintProvenance::Soft
    } else if INTERNAL_SOURCE_NAMES.contains(&source) {
        TaintProvenance::Internal
    } else {
        TaintProvenance::External
    }
}

/// Whether `branch` is a valid `hq/*` branch name (validated with the same rules as `github_write`
/// and host publish).
pub fn is_hq_branch(branch: &str) -> bool {
    let trimmed = branch.trim();
    let Some(rest) = trimmed.strip_prefix("hq/") else {
        return false;
    };
    hq_core::publish_check::check_branch(rest).is_ok()
}

/// An internal repository event that triggered an automated turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InternalRepoEvent {
    /// CI failure on an `hq/*` pull request (e.g. from `pr_watch_wake`).
    CiFailure {
        /// Repository slug (`owner/name`).
        repo: String,
        /// Pull request identifier (e.g. `"42"` or `"owner/repo#42"`).
        pr: String,
        /// Branch name (must be `hq/*`).
        branch: String,
    },
    /// A `report_review` verdict on a tracked HQ task.
    ReviewVerdict {
        /// Tracked HQ task id.
        task_id: String,
        /// Repository slug (`owner/name`), if known.
        repo: Option<String>,
        /// Existing `hq/*` branch, if known.
        branch: Option<String>,
    },
}

impl InternalRepoEvent {
    /// Stable key for bounding automated fix rounds per task or PR.
    pub fn round_key(&self) -> String {
        match self {
            Self::CiFailure { repo, pr, .. } => format!("pr:{repo}#{pr}"),
            Self::ReviewVerdict { task_id, .. } => format!("task:{task_id}"),
        }
    }

    /// Human-readable label for escalation messages.
    pub fn label(&self) -> String {
        match self {
            Self::CiFailure { repo, pr, .. } => format!("PR {repo}#{pr}"),
            Self::ReviewVerdict { task_id, .. } => format!("task {task_id}"),
        }
    }

    /// Repository slug carried by the event, if any.
    pub fn repo(&self) -> Option<&str> {
        match self {
            Self::CiFailure { repo, .. } => Some(repo.as_str()).filter(|s| !s.trim().is_empty()),
            Self::ReviewVerdict { repo, .. } => repo.as_deref().filter(|s| !s.trim().is_empty()),
        }
    }

    /// Existing `hq/*` branch carried by the event, if any.
    pub fn branch(&self) -> Option<&str> {
        match self {
            Self::CiFailure { branch, .. } => Some(branch.as_str()),
            Self::ReviewVerdict { branch, .. } => branch.as_deref(),
        }
    }

    /// Whether the event's metadata is well-formed (valid `hq/*` branch for CI failures, non-empty
    /// task/PR ids).
    pub fn is_valid(&self) -> bool {
        match self {
            Self::CiFailure { repo, pr, branch } => {
                !repo.trim().is_empty() && !pr.trim().is_empty() && is_hq_branch(branch)
            }
            Self::ReviewVerdict {
                task_id, branch, ..
            } => !task_id.trim().is_empty() && branch.as_deref().is_none_or(is_hq_branch),
        }
    }
}

/// Maximum number of automated helper fix rounds per task or PR before escalating to the owner.
pub const MAX_AUTO_FIX_ROUNDS: u32 = 2;

/// Tracks how many automated fix helper spawns have been launched per task/PR.
/// Shared across turns so round 3 is refused with a clear escalation.
#[derive(Clone, Default, Debug)]
pub struct AutoFixRoundTracker {
    counts: Arc<Mutex<HashMap<String, u32>>>,
}

impl AutoFixRoundTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Current round count for `key`.
    pub fn count(&self, key: &str) -> u32 {
        self.counts
            .lock()
            .expect("AutoFixRoundTracker lock poisoned")
            .get(key)
            .copied()
            .unwrap_or(0)
    }

    /// Attempt to claim the next automated fix round for `key`.
    /// Returns `Ok(round_number)` (1-based) if within [`MAX_AUTO_FIX_ROUNDS`],
    /// or `Err(attempted_round)` when the cap is exhausted.
    pub fn try_claim_round(&self, key: &str) -> Result<u32, u32> {
        let mut guard = self
            .counts
            .lock()
            .expect("AutoFixRoundTracker lock poisoned");
        let current = guard.get(key).copied().unwrap_or(0);
        if current >= MAX_AUTO_FIX_ROUNDS {
            return Err(current + 1);
        }
        let next = current + 1;
        guard.insert(key.to_string(), next);
        Ok(next)
    }
}

/// Whether `source` is [`SOFT_SOURCE`].
pub fn is_soft_source(source: &str) -> bool {
    source == SOFT_SOURCE
}

/// Tools whose output comes from the owner's own computers and what is plugged into them. It counts
/// as outside text for every rule but these: an allow to type in a terminal would end at the first
/// line the terminal printed if that alone paused it, a new file would ask after any look around, and
/// a look at a screen would end HQ's control of it at the first picture.
const OWN_COMPUTER_SOURCES: &[&str] = &[
    hq_tools::host_run::TOOL,
    hq_tools::host_terminal::TOOL,
    hq_tools::host_file::TOOL,
    hq_tools::computer_screen::TOOL,
];

/// Whether `source` is only the owner's own computer speaking.
pub fn is_own_computer_source(source: &str) -> bool {
    is_soft_source(source) || OWN_COMPUTER_SOURCES.contains(&source)
}

/// Whether the recorded source `old` gives way to `new`, where otherwise the first one stays: a soft
/// one to any hard one, and the owner's own computer to anybody else's text, so that a web page read
/// after a command is not hidden behind the command.
pub fn source_gives_way(old: &str, new: &str) -> bool {
    (is_soft_source(old) && !is_soft_source(new))
        || (is_own_computer_source(old) && !is_own_computer_source(new))
}

/// Keeps in `slot` the source that counts for most of those offered: a hard one over a soft one,
/// anybody else's text over the owner's own computer, then the worse provenance.
pub fn keep_worst_source(slot: &mut Option<String>, new: &str) {
    if slot.as_deref().is_none_or(|old| {
        source_gives_way(old, new)
            || classify_source_provenance(new) > classify_source_provenance(old)
    }) {
        *slot = Some(new.to_string());
    }
}

/// Tool category whose every member is an untrusted source.
const UNTRUSTED_SOURCE_CATEGORY: &str = "remote_mcp";

/// Whether a tool's result should taint the session. A device tool of the read risk class
/// is one: calendar titles and message senders come from other people.
pub fn is_untrusted_source(tool_name: &str, category: &str) -> bool {
    category == UNTRUSTED_SOURCE_CATEGORY
        || traits::has(tool_name, Trait::UntrustedSource)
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

/// Called with the addresses a tracker has just seen, so they outlive the turn.
pub type SeenHook = Box<dyn Fn(&[String]) + Send + Sync>;

/// Session-scoped taint flag, shared by every governed tool in a session and
/// by the sub-agents it spawns, so delegation cannot launder it. It also
/// carries the two facts the tainted-session rules need beside it: which hosts
/// the owner named in their own messages, and whether anyone is there to ask.
#[derive(Clone, Default)]
pub struct TaintTracker {
    state: Arc<Mutex<(Option<String>, TaintProvenance)>>,
    on_first_mark: Arc<Mutex<Option<MarkHook>>>,
    on_read: Arc<Mutex<Option<MarkHook>>>,
    owner_hosts: Arc<Mutex<HashSet<String>>>,
    seen_urls: Arc<Mutex<super::seen_urls::SeenUrls>>,
    /// Words the web showed this turn and the owner typed, to weigh an address the model wrote.
    words: Arc<Mutex<super::composed::Words>>,
    on_new_urls: Arc<Mutex<Option<SeenHook>>>,
    unattended: Arc<AtomicBool>,
    /// Something this turn took in (a tool's result, the prompt itself) tainted it, as opposed to
    /// a mark only an earlier turn's stamp left ([`TaintTracker::mark_inherited`]).
    fresh: Arc<AtomicBool>,
    driver_turn: Arc<AtomicBool>,
    resumed_by_answer: Arc<AtomicBool>,
    hq_prompted: Arc<AtomicBool>,
    fetches: Arc<std::sync::atomic::AtomicUsize>,
    /// A session offered `web_search` without `web_fetch` may not have search open pages for it.
    pages_closed: Arc<AtomicBool>,
    composed: Arc<std::sync::atomic::AtomicUsize>,
    /// Spills this session wrote before any hard taint, and whether the chat was softly tainted
    /// then. Memory only, so no tool argument can add one; the files sit in the vault's `_data`,
    /// which file tools and the sandboxed shell cannot write.
    spills: Arc<Mutex<HashMap<String, bool>>>,
    /// This session ran a cloud read or a cloud allow: the push tripwire, for a store that failed.
    cloud_use: Arc<AtomicBool>,
    /// Internal repo event that triggered an automated turn (CI failure on `hq/*` PR or
    /// `report_review` verdict on a tracked task), set by the runtime only.
    internal_repo_event: Arc<Mutex<Option<InternalRepoEvent>>>,
}

impl std::fmt::Debug for TaintTracker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TaintTracker")
            .field("source", &self.source())
            .field("provenance", &self.provenance())
            .field("unattended", &self.is_unattended())
            .finish()
    }
}

impl TaintTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Record that `tool_name` returned untrusted content, classifying its provenance via
    /// [`classify_source_provenance`]. A higher-risk provenance (`Soft < Internal < External`)
    /// replaces a lower-risk one and notifies the mark hook again.
    pub fn mark(&self, tool_name: &str) {
        self.mark_with_provenance(tool_name, classify_source_provenance(tool_name));
    }

    /// Record that `source` returned untrusted content with explicit [`TaintProvenance`].
    /// Used by `GovernedTool` when provenance depends on arguments (e.g. `github_read` on an
    /// allowlisted repo vs an arbitrary repo).
    pub fn mark_with_provenance(&self, source: &str, provenance: TaintProvenance) {
        if provenance == TaintProvenance::Clean {
            return;
        }
        self.fresh.store(true, Ordering::Relaxed);
        self.set_source(source, provenance);
        self.note_read(source);
    }

    /// Start the turn tainted by what an earlier turn left in the model's view (its reply's
    /// stamp), not by anything this turn read. It counts for every rule exactly as [`Self::mark`]
    /// does. Two things differ: [`Self::is_fresh`] stays false until this turn reads something
    /// itself, and the mark is not reported to [`Self::on_read`], so this turn's reply does not
    /// carry it on and it ends when the reply that did the reading leaves the view. Where the
    /// outside text itself is still in view ([`crate::fold::is_text_in_view_source`]) the reply is
    /// written with it, so that counts as read. A source nobody could read back counts as read
    /// now, so a store that failed never loosens a rule.
    pub fn mark_inherited(&self, source: &str) {
        if source == hq_db::thread_taint::UNREADABLE_SOURCE {
            self.fresh.store(true, Ordering::Relaxed);
        }
        self.set_source(source, classify_source_provenance(source));
        if crate::fold::is_text_in_view_source(source) {
            self.note_read(source);
        }
    }

    /// A tool's answer quoted a task written after outside text: this turn's reply may repeat it,
    /// though the turn read nothing from outside, so [`Self::is_fresh`] is left as it was.
    pub fn mark_quoted(&self, source: &str) {
        self.set_source(source, classify_source_provenance(source));
        self.note_read(source);
    }

    fn note_read(&self, source: &str) {
        if let Some(hook) = &*self.on_read.lock().expect("TaintTracker lock poisoned") {
            hook(source);
        }
    }

    /// Run `hook` each time this turn takes in outside text itself, as opposed to starting with the
    /// mark an earlier turn's reply left. A chat surface uses it to decide whether the reply this
    /// turn writes keeps the chat careful.
    pub fn on_read(&self, hook: MarkHook) {
        *self.on_read.lock().expect("TaintTracker lock poisoned") = Some(hook);
    }

    /// Whether this turn itself read outside text (a tool result, or a prompt that carries it),
    /// not just inherited a mark from an earlier turn. A rule that is about what this turn's own
    /// words may have been shaped by, such as starting a local coding helper from the owner's
    /// fresh instruction, asks this; a rule about something leaving HQ asks [`Self::is_tainted`].
    pub fn is_fresh(&self) -> bool {
        self.fresh.load(Ordering::Relaxed)
    }

    fn set_source(&self, tool_name: &str, provenance: TaintProvenance) {
        if provenance == TaintProvenance::Clean {
            return;
        }
        let fire = {
            let mut guard = self.state.lock().expect("TaintTracker lock poisoned");
            let replace = provenance > guard.1
                || (provenance == guard.1
                    && guard
                        .0
                        .as_deref()
                        .is_some_and(|old| source_gives_way(old, tool_name)));
            if replace {
                *guard = (Some(tool_name.to_string()), provenance);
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

    /// The highest-provenance tool that first tainted this session, if any.
    pub fn source(&self) -> Option<String> {
        self.state
            .lock()
            .expect("TaintTracker lock poisoned")
            .0
            .clone()
    }

    /// The highest [`TaintProvenance`] recorded on this session so far.
    pub fn provenance(&self) -> TaintProvenance {
        self.state.lock().expect("TaintTracker lock poisoned").1
    }

    pub fn is_tainted(&self) -> bool {
        self.provenance() != TaintProvenance::Clean
    }

    /// Whether anything but a soft read ([`SOFT_SOURCE`]) tainted the session: a web page, mail,
    /// another agent, an outside file, a command the owner approved. A soft taint still holds every
    /// outward-facing rule; it only lets one more local read-only look run with no card.
    pub fn is_hard_tainted(&self) -> bool {
        self.provenance() > TaintProvenance::Soft
    }

    /// Whether the session has read text from beyond the owner's own computers (a web page, a mail,
    /// another agent), which pauses an allow to type in a terminal and makes a file put on a
    /// computer ask.
    pub fn read_beyond_own_computers(&self) -> bool {
        self.is_external_tainted()
            && self
                .source()
                .is_none_or(|source| !is_own_computer_source(&source))
    }

    /// Whether this session has read external untrusted content (e.g. `web_fetch`, `web_search`,
    /// non-allowlisted `github_read`, email, remote MCP, or an unreadable taint record).
    pub fn is_external_tainted(&self) -> bool {
        self.provenance() == TaintProvenance::External
    }

    /// Whether this session is clean or tainted only by internal/soft repo, CI, review, or local
    /// reads (never external untrusted web reads).
    pub fn is_internal_only(&self) -> bool {
        self.provenance() <= TaintProvenance::Internal
    }

    /// Mark an automated turn as triggered by an internal repository event (CI failure on an
    /// `hq/*` PR or `report_review` verdict on a tracked task). Shared with sub-agents.
    pub fn set_internal_repo_event(&self, event: InternalRepoEvent) {
        *self
            .internal_repo_event
            .lock()
            .expect("TaintTracker lock poisoned") = Some(event);
    }

    /// The internal repository event that triggered this turn, if any.
    pub fn internal_repo_event(&self) -> Option<InternalRepoEvent> {
        self.internal_repo_event
            .lock()
            .expect("TaintTracker lock poisoned")
            .clone()
    }

    /// Whether this is an unattended automated turn triggered by a valid internal repo event.
    pub fn is_internal_repo_event_turn(&self) -> bool {
        self.is_unattended() && self.internal_repo_event().is_some_and(|e| e.is_valid())
    }

    /// Remember the hosts named in text the owner wrote themselves (their chat
    /// messages, a watch they created). Never text a tool returned or HQ wrote.
    pub fn note_owner_words(&self, text: &str) {
        self.note_seen_text(text);
        self.words
            .lock()
            .expect("TaintTracker lock poisoned")
            .typed(text);
        let mut hosts = self.owner_hosts.lock().expect("TaintTracker lock poisoned");
        for m in OWNER_HOST.captures_iter(text).filter_map(|c| c.get(1)) {
            hosts.insert(m.as_str().to_ascii_lowercase());
        }
    }

    /// Remember every address in `text` that HQ saw arrive from outside: a search result, a
    /// fetched page, the owner's own message. Never text the model wrote.
    pub fn note_seen_text(&self, text: &str) {
        self.note_seen_urls(super::seen_urls::extract(text));
    }

    /// Remember a search result or a fetched page: its addresses, and its words. `asked` is what
    /// the model sent to get it, which the result repeats.
    pub fn note_web_text(&self, text: &str, asked: &str) {
        let mut urls = super::seen_urls::extract(text);
        // What the model sent is its own, unless a page came back from that address.
        if !text.contains("\"final_url\"") {
            let own = super::seen_urls::extract(asked);
            urls.retain(|u| !own.contains(u));
        }
        self.note_seen_urls(urls);
        self.words
            .lock()
            .expect("TaintTracker lock poisoned")
            .read(text, asked);
    }

    fn note_seen_urls(&self, urls: Vec<String>) {
        if urls.is_empty() {
            return;
        }
        {
            let mut seen = self.seen_urls.lock().expect("TaintTracker lock poisoned");
            urls.iter().for_each(|u| seen.insert(u.clone()));
        }
        if let Some(hook) = &*self.on_new_urls.lock().expect("TaintTracker lock poisoned") {
            hook(&urls);
        }
    }

    /// Start with addresses an earlier turn of the thread saw, oldest first. Not reported to the
    /// hook again.
    pub fn load_seen(&self, urls: impl IntoIterator<Item = String>) {
        let mut seen = self.seen_urls.lock().expect("TaintTracker lock poisoned");
        urls.into_iter().for_each(|u| seen.insert(u));
    }

    /// What an address the model wrote would tell the site it opens.
    pub(super) fn weigh(&self, url: &url::Url) -> super::composed::Carries {
        let seen = self.seen_urls.lock().expect("TaintTracker lock poisoned");
        let words = self.words.lock().expect("TaintTracker lock poisoned");
        super::composed::weigh(url, &words, seen.iter())
    }

    /// Whether `url` is an address HQ saw with something left off, so it holds nothing the model
    /// added.
    pub(super) fn shortens_seen(&self, url: &url::Url) -> bool {
        self.seen_urls
            .lock()
            .expect("TaintTracker lock poisoned")
            .iter()
            .filter_map(|s| url::Url::parse(s).ok())
            .any(|s| super::composed::shortens(url, &s))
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

    /// Bytes in front of the named site that `host` adds to it (`a.b.` in `a.b.example.com` when the
    /// owner named `example.com`): the caller chose them, and whoever runs the site sees them.
    pub fn bytes_before_named_host(&self, host: &str) -> usize {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let hosts = self.owner_hosts.lock().expect("TaintTracker lock poisoned");
        hosts
            .iter()
            .filter(|named| host == **named || host.ends_with(&format!(".{named}")))
            .map(|named| host.len() - named.len())
            .min()
            .unwrap_or(0)
    }

    /// Whether `host` is exactly one the owner named (`www.` aside): not a subdomain of it, which
    /// anyone who runs a name under that site can point anywhere.
    pub fn owner_named_host_exact(&self, host: &str) -> bool {
        fn bare(h: &str) -> String {
            let h = h.trim_end_matches('.').to_ascii_lowercase();
            h.strip_prefix("www.").map(str::to_string).unwrap_or(h)
        }
        let host = bare(host);
        let hosts = self.owner_hosts.lock().expect("TaintTracker lock poisoned");
        hosts.iter().any(|named| bare(named) == host)
    }

    /// For a session that may search but not open pages.
    pub fn close_pages(&self) {
        self.pages_closed.store(true, Ordering::Relaxed);
    }

    pub fn pages_closed(&self) -> bool {
        self.pages_closed.load(Ordering::Relaxed)
    }

    /// Counts a `web_fetch` made after the session was tainted and returns how many there have
    /// been, so a run that picks among seen addresses cannot leak more than a few bits.
    pub fn count_fetch(&self) -> usize {
        self.fetches.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Bytes this turn has already put into addresses it composed on sites the owner named, after
    /// the session was tainted.
    pub fn composed_bytes(&self) -> usize {
        self.composed.load(Ordering::Relaxed)
    }

    /// Counts one more such address, unless the turn would then have carried more than `most`.
    /// One step, so calls made side by side cannot each pass on the same remainder.
    pub fn spend_composed(&self, bytes: usize, most: usize) -> bool {
        self.composed
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |spent| {
                Some(spent + bytes).filter(|total| *total <= most)
            })
            .is_ok()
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

    /// Mark a turn whose prompt HQ wrote (a follow-up, a passed-on request, a wake). It changes
    /// nothing about approvals: only [`Self::owner_started`] reads it.
    pub fn set_hq_prompted(&self) {
        self.hq_prompted.store(true, Ordering::Relaxed);
    }

    /// Whether the owner started this turn themselves. A turn they did not start claims a task
    /// before working on it, like any agent. Shared with sub-agents.
    pub fn owner_started(&self) -> bool {
        !(self.is_not_typed() || self.is_driver_turn() || self.hq_prompted.load(Ordering::Relaxed))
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
    fn only_a_turn_the_owner_typed_counts_as_started_by_the_owner() {
        assert!(TaintTracker::new().owner_started());
        for mark in [
            TaintTracker::set_hq_prompted,
            TaintTracker::set_driver_turn,
            TaintTracker::set_resumed_by_answer,
        ] {
            let t = TaintTracker::new();
            mark(&t);
            assert!(!t.owner_started());
            // A sub-agent's handle is the same turn.
            assert!(!t.clone().owner_started());
        }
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
