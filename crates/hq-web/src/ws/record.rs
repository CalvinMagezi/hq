//! What a web chat reply did, kept while it streams: its text, reasoning and
//! tool calls. Saved as the reply's `meta` so a reload shows the same thing,
//! and saved exactly once, by whichever of finish or Stop gets there first.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use hq_core::step_words::StepWords;
use hq_core::types::SessionEvent;
use hq_db::topics::cards::{self as topic_cards, TopicCard};
use serde_json::{Map, Value, json};

/// Caps on what one reply stores, so a 50-step turn stays small on a phone.
const MAX_STEPS: usize = 200;
/// Most steps of a running job the Work screen lists.
const WORK_STEPS: usize = 30;
const MAX_STEP_ARGS_CHARS: usize = 2_000;
const MAX_STEP_RESULT_CHARS: usize = 1_000;
const MAX_REASONING_CHARS: usize = 20_000;
/// Most remembered notes one reply records. Recall shows at most five.
const MAX_RECALLED: usize = 10;
/// Most topics one reply shows as "From" chips.
const MAX_FROM_TOPICS: usize = 3;
/// Most finished advisor calls one reply keeps.
const MAX_ADVICE: usize = 4;
/// Note tools whose `path` argument says a turn used that note, and how many notes one reply notes.
const NOTE_TOOLS: &[&str] = &[
    "vault_read",
    "vault_read_section",
    "vault_outline",
    "vault_write_note",
    "vault_append_note",
];
const MAX_NOTES_SEEN: usize = 8;
/// Longest tool result sent live to the browser; the full result stays in the session.
pub(super) const LIVE_RESULT_CHARS: usize = 4_000;
const REDACTED: &str = "[REDACTED]";
/// Argument keys whose values are credentials whatever they look like.
const SECRET_KEY_HINTS: &[&str] = &[
    "token",
    "secret",
    "password",
    "passwd",
    "apikey",
    "api_key",
    "authorization",
    "cookie",
    "credential",
    "private_key",
];

pub(super) type SharedRecord = Arc<Mutex<TurnRecord>>;

/// The line under a reply that HQ stopped in the middle of.
pub(super) const RESTART_NOTE: &str = "_HQ restarted before this reply was finished._";

/// Shown when the model gave the owner nothing at all, after being asked again.
const NOTHING_WRITTEN: &str = "_The AI service sent back an empty reply. Send your message again, or pick another model in \
     Settings._";

/// What was written, with the line that says why there is no more of it.
pub(super) fn cut_text(written: &str) -> String {
    let written = written.trim_end();
    let gap = if written.is_empty() { "" } else { "\n\n" };
    format!("{written}{gap}{RESTART_NOTE}")
}

/// A running reply as the journal keeps it (`journal.rs`).
#[derive(serde::Serialize, serde::Deserialize)]
pub(super) struct ReplySoFar {
    /// The saved message it answers.
    pub question: Option<String>,
    pub content: String,
    pub meta: Option<Value>,
    pub via: Option<String>,
    pub off_record: bool,
    pub topic: Option<String>,
    /// It wrote something or used a tool.
    pub did_work: bool,
    /// HQ started it, not a message of the owner's.
    pub by_hq: bool,
}

#[derive(Default)]
pub(crate) struct TurnRecord {
    content: String,
    reasoning: String,
    steps: Vec<StepRecord>,
    /// Approximate Copilot credits per agent step, in order.
    credits: Vec<Value>,
    /// How many tool steps earlier credit events already covered.
    credited_steps: usize,
    /// Set by the one save that happens; a second caller finds it and backs off.
    saved: bool,
    /// The file this reply is kept in while it runs (`journal`).
    journal: Option<std::path::PathBuf>,
    /// For a reply the session driver started: which session and why.
    driver: Option<Value>,
    /// The one thing HQ offers under this reply, chosen on the device.
    offer: Option<hq_tools::capabilities::offers::TurnOffer>,
    /// The vault, so the files a trusted tool names can be checked against it.
    vault: Option<std::path::PathBuf>,
    /// Files this reply made, as cards: checked entries from trusted tools only.
    files: Vec<Value>,
    /// Finished advisor calls, saved as `meta.advice`.
    advice: Vec<Value>,
    /// Every timed model call, tool call and compaction of this reply.
    timings: Vec<hq_core::types::CallTiming>,
    /// When this reply began, so each span reads as an offset from it.
    began: Began,
    /// The remembered notes shown to the model for this message, by number.
    recalled: Vec<i64>,
    /// The source that first tainted the turn writing this reply. Always saved, as `null` for a
    /// clean turn, so a later turn can tell a clean reply from one saved before stamping.
    taint: Option<String>,
    /// What this turn read itself. A reply with a `taint` and nothing read only carries an earlier
    /// reply's mark (`hq_agent::fold::REPLY_CARRIED_KEY`).
    read: Option<String>,
    /// Where the turn's message was written (`web`, `android`, `desktop`), saved on the reply too.
    via: Option<&'static str>,
    /// The turn's message went off the record, so its reply does too.
    off_record: bool,
    /// The topic the turn's message was filed in, so its reply is filed there too.
    topic: Option<String>,
    /// The turn's question carried text read off the owner's screen, so the turn starts tainted by
    /// it (see `ScreenShare`). Not saved: the reply's own `taint` stamp is what later turns see.
    screen_taint: Option<String>,
    /// The question came from the phone's share sheet or Open with: the label the text of its
    /// attached files carries inside the untrusted block (see `SharedShare`).
    shared_files: Option<String>,
    /// The owner message this reply answers, so the turn can ask the router about it.
    user_message: Option<String>,
    /// The topic the router was sure this turn was about (`topics.route: card`), so the notes it
    /// uses are noted as seen with it.
    focus_topic: Option<String>,
    /// Vault paths the turn's note tools named while `focus_topic` was set, unchecked.
    notes_used: Vec<String>,
    /// Topics this reply read (`topic_read`, `history_restore` with a `#tag`), by id, in order. Each
    /// becomes a "From <topic>" chip and a `topic_links` row when the reply is saved.
    from_topics: Vec<String>,
    /// Settings cards this reply asked for (`settings_show`), by id, in order. Saved as
    /// `meta.settings_cards`; the app asks the server for each card's rows when it draws it.
    settings_cards: Vec<String>,
    /// Cards of `send_to_topic`: work passed to a topic, or offered to one. Saved as
    /// `meta.topic_cards`.
    topic_cards: Vec<TopicCard>,
    /// The arguments of the `send_to_topic` calls still running, by call: the prompt a card shows.
    topic_calls: Vec<(String, Value)>,
    /// HQ wrote this turn's message, passing on what the owner asked for in the main chat.
    dispatched: bool,
    /// Where messages the owner sends while this reply runs are taken in (`steer`).
    steer: Arc<super::steer::SteerPort>,
}

/// Wall-clock start of a reply (milliseconds since the epoch), taken when its record is made.
struct Began(u64);

impl Default for Began {
    fn default() -> Self {
        Self(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
        )
    }
}

/// Most spans one reply keeps; a runaway loop must not grow its saved meta without bound.
const MAX_TIMINGS: usize = 300;

struct StepRecord {
    id: String,
    name: String,
    args: String,
    /// The plain line, decided from the whole arguments (`args` is cut).
    words: StepWords,
    result: Option<String>,
    started: Instant,
    duration_ms: Option<u64>,
}

/// A reply ready to be written: its text and, when it did more than talk, its meta.
pub(super) struct ReplyToSave {
    pub content: String,
    pub meta: Option<Value>,
    /// Where the reply was delivered: the same place its question was written.
    pub via: Option<&'static str>,
    /// Answers an off-the-record message, so it is off the record too.
    pub off_record: bool,
    /// The topic the question was filed in.
    pub topic: Option<String>,
    /// The kind of offer the meta carries, to note it as shown once the reply has an id.
    pub offer_kind: Option<&'static str>,
    /// Topic ids the reply read, to chip and link once it has an id.
    pub from_topics: Vec<String>,
    /// The topic the turn was routed to and the note paths it used there, to note once saved.
    pub focus_topic: Option<String>,
    pub notes_used: Vec<String>,
}

impl TurnRecord {
    pub(super) fn set_journal(&mut self, path: std::path::PathBuf) {
        self.journal = Some(path);
    }

    /// The reply's file, to remove now that it is in its chat.
    pub(super) fn take_journal(&mut self) -> Option<std::path::PathBuf> {
        self.journal.take()
    }

    /// The running reply as it stands. `None` once it was saved.
    pub(super) fn so_far(&self) -> Option<ReplySoFar> {
        (!self.saved).then(|| ReplySoFar {
            question: self.user_message.clone(),
            content: self.content.clone(),
            meta: self.meta(true),
            via: self.via.map(str::to_string),
            off_record: self.off_record,
            topic: self.topic.clone(),
            did_work: !self.content.trim().is_empty() || !self.steps.is_empty(),
            by_hq: self.driver.is_some(),
        })
    }

    /// The latest steps, oldest first, each with whether it has finished: what the Work screen lists for a job.
    pub(super) fn latest_steps(&self) -> Vec<(StepWords, bool)> {
        let from = self.steps.len().saturating_sub(WORK_STEPS);
        self.steps[from..]
            .iter()
            .map(|s| (s.words.clone(), s.result.is_some()))
            .collect()
    }

    /// Grows whenever there is more to keep. `None` once the reply was saved.
    pub(super) fn size_so_far(&self) -> Option<(usize, usize, usize)> {
        let finished = self.steps.iter().filter(|s| s.result.is_some()).count();
        (!self.saved).then_some((self.content.len(), self.steps.len(), finished))
    }

    /// The reply's text so far, for a page that lost its socket mid-reply. Like the stream, it
    /// leaves out a `Quick replies:` line that is still being written.
    pub(super) fn content_so_far(&self) -> &str {
        &self.content[..hq_core::quick_replies::shown_len(&self.content)]
    }

    /// The part of the reply no screen has had yet, given how much of it was sent.
    pub(super) fn unsent(&self, sent: usize) -> &str {
        self.content_so_far().get(sent..).unwrap_or_default()
    }

    /// Who is speaking, for what the reply may offer under it.
    fn writer(&self) -> hq_core::quick_replies::Writer {
        use hq_core::quick_replies::Writer;
        let reason = |d: &Value| d.get("reason").and_then(Value::as_str).map(str::to_string);
        match &self.driver {
            None => Writer::Answer,
            // A continue turn says what it started and proposes nothing.
            Some(d) if self.is_pulse_wrap() && reason(d).as_deref() != Some("pulse_continue") => {
                Writer::Pulse
            }
            Some(_) if self.driver_mode() == Some(crate::session_driver::MODE_DRIVE) => {
                Writer::Steering
            }
            Some(_) => Writer::Driver,
        }
    }

    fn driver_mode(&self) -> Option<&str> {
        self.driver.as_ref()?.get("mode")?.as_str()
    }

    /// Whether a reply the owner did not start wants them: it asks, or it is a turn that was told
    /// to propose what is next and did. Any reply may suggest something to tap, and that alone is
    /// not worth an alert.
    pub(super) fn wants_owner(&self, content: &str) -> bool {
        use hq_core::quick_replies::{asks, split_trailer};
        let (text, options) = split_trailer(content);
        let proposes = matches!(
            self.driver_mode(),
            None | Some(hq_db::pulse::WRAP_MODE | crate::session_driver::MODE_CHAIN)
        );
        crate::reply_notice::asks_owner(content)
            || (!options.is_empty() && (proposes || asks(&text)))
    }

    /// A record for a turn whose message was written at `via`.
    pub(super) fn recorded_via(via: Option<&'static str>) -> Self {
        Self {
            via,
            ..Self::default()
        }
    }

    /// Marks a turn started by a prompt from the main chat (`topic_dispatch`).
    pub(super) fn dispatched() -> Self {
        Self {
            dispatched: true,
            ..Self::default()
        }
    }

    pub(super) fn is_dispatched(&self) -> bool {
        self.dispatched
    }

    /// Marks the reply off the record, as its question was.
    pub(super) fn set_off_record(&mut self, off_record: bool) {
        self.off_record = off_record;
    }

    pub(super) fn is_off_record(&self) -> bool {
        self.off_record
    }

    /// When this reply began, in milliseconds since 1970.
    pub(super) fn began_ms(&self) -> u64 {
        self.began.0
    }

    /// Marks the turn as one that read the owner's screen text.
    pub(super) fn set_screen_taint(&mut self, source: Option<String>) {
        self.screen_taint = source;
    }

    pub(super) fn set_shared_files(&mut self, label: Option<String>) {
        self.shared_files = label;
    }

    /// The untrusted-block label for the text of this turn's attached files, when they were shared
    /// from another app.
    pub(super) fn shared_files(&self) -> Option<String> {
        self.shared_files.clone()
    }

    /// Why the turn starts tainted, when its question carried screen text.
    pub(super) fn screen_taint(&self) -> Option<String> {
        self.screen_taint.clone()
    }

    /// Notes the topic the router chose for this turn, so the notes it uses are seen with it.
    pub(super) fn set_focus_topic(&mut self, topic: Option<String>) {
        self.focus_topic = topic;
    }

    /// Notes which saved message this reply answers.
    pub(super) fn set_user_message(&mut self, id: Option<String>) {
        self.user_message = id;
    }

    pub(super) fn user_message(&self) -> Option<&str> {
        self.user_message.as_deref()
    }

    /// Files the reply where its question was filed.
    pub(super) fn set_topic(&mut self, topic: Option<String>) {
        self.topic = topic;
    }

    pub(crate) fn with_driver(driver: Value) -> Self {
        // A start whose prompt carries outside text (CI output) names its source, and the turn
        // begins tainted: the governance rules for a turn that read outside content apply from
        // step one.
        let screen_taint = driver
            .get("untrusted_source")
            .and_then(Value::as_str)
            .map(str::to_string);
        Self {
            driver: Some(driver),
            screen_taint,
            ..Self::default()
        }
    }

    /// The `parent_turn_id` a sub-agent follow-up turn carries, so children it
    /// starts inherit the follow-up depth.
    pub(super) fn followup_turn_id(&self) -> Option<String> {
        self.driver
            .as_ref()?
            .get("turn_id")?
            .as_str()
            .map(str::to_string)
    }

    /// The runs a sub-agent follow-up turn reviews (`run_ids` in its driver meta).
    pub(super) fn followup_run_ids(&self) -> Vec<String> {
        self.driver
            .as_ref()
            .and_then(|d| d.get("run_ids")?.as_array())
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// A pulse turn whose reply is news for the owner (work is done, or the day's summary), so it
    /// alerts even when it asks nothing.
    pub(super) fn tells_owner(&self) -> bool {
        self.driver
            .as_ref()
            .is_some_and(|d| d.get("tell").and_then(Value::as_bool) == Some(true))
    }

    /// Whether the pulse started this reply to see if anything is left for the owner.
    pub(super) fn is_pulse_wrap(&self) -> bool {
        self.driver_mode() == Some(hq_db::pulse::WRAP_MODE)
    }

    /// Drops everything this reply has so far, so that nothing is saved for it. A wrap turn that
    /// found nothing to say ends this way.
    pub(super) fn silence(&mut self) {
        self.content.clear();
        self.reasoning.clear();
        self.steps.clear();
        self.files.clear();
    }

    /// Whether the session driver (not a sub-agent follow-up) started this reply.
    pub(super) fn is_session_driver_turn(&self) -> bool {
        self.driver
            .as_ref()
            .is_some_and(|d| d.get("session_id").is_some())
    }

    /// Whether this reply carries on something the owner asked for and nobody typed it: their
    /// answer to a parked request (`hq_agent::governance::parked::RESUME_MODE`), or work they
    /// parked until a computer was back (`parked_work_wake::MODE`).
    pub(super) fn is_owner_resume_turn(&self) -> bool {
        self.driver.as_ref().is_some_and(|d| {
            matches!(
                d.get("mode").and_then(Value::as_str),
                Some(hq_agent::governance::parked::RESUME_MODE | crate::parked_work_wake::MODE)
            )
        })
    }

    /// The tools of the calls the owner approved, when their answer started this reply. The runtime
    /// wrote them into the turn's meta (`owner_resume`), never the model. Empty on any other turn.
    pub(super) fn resume_allowed_tools(&self) -> Vec<String> {
        if !self.is_owner_resume_turn() {
            return Vec::new();
        }
        self.driver
            .as_ref()
            .and_then(|d| d.get("allow_tools"))
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The routine run this reply is, as (routine id, planned time), when a routine started it.
    pub(super) fn routine_run(&self) -> Option<(String, i64)> {
        let d = self.driver.as_ref()?;
        if d.get("mode")?.as_str()? != hq_tools::routines::DRIVER_MODE {
            return None;
        }
        Some((
            d.get("routine_id")?.as_str()?.to_string(),
            d.get("planned_at")?.as_i64()?,
        ))
    }

    /// The internal repository event that triggered this automated driver turn (CI failure on an
    /// `hq/*` PR or `report_review` verdict on a tracked task), if any. Set strictly by runtime
    /// callers (`pr_watch_wake`, `session_driver`), never by user or model input.
    pub(crate) fn internal_repo_event(&self) -> Option<hq_agent::governance::InternalRepoEvent> {
        let ev = self.driver.as_ref()?.get("internal_repo_event")?;
        let kind = ev.get("kind").and_then(Value::as_str)?;
        let event = match kind {
            "ci_failure" => hq_agent::governance::InternalRepoEvent::CiFailure {
                repo: ev.get("repo").and_then(Value::as_str)?.trim().to_string(),
                pr: ev.get("pr").and_then(Value::as_str)?.trim().to_string(),
                branch: ev.get("branch").and_then(Value::as_str)?.trim().to_string(),
            },
            "review_verdict" => hq_agent::governance::InternalRepoEvent::ReviewVerdict {
                task_id: ev
                    .get("task_id")
                    .and_then(Value::as_str)?
                    .trim()
                    .to_string(),
                repo: ev
                    .get("repo")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
                branch: ev
                    .get("branch")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string),
            },
            _ => return None,
        };
        event.is_valid().then_some(event)
    }

    /// Tools this reply called, in order.
    pub(super) fn tool_names(&self) -> Vec<String> {
        self.steps.iter().map(|s| s.name.clone()).collect()
    }

    pub(super) fn set_vault(&mut self, vault: std::path::PathBuf) {
        self.vault = Some(vault);
    }

    /// Records something the turn writing this reply read itself. The worst source is kept.
    pub(super) fn set_read(&mut self, source: &str) {
        hq_agent::governance::keep_worst_source(&mut self.read, source);
    }

    /// Records what tainted the turn writing this reply. The first source is kept.
    pub(super) fn set_taint(&mut self, source: &str) {
        // The first source stays, unless it gives way to this one.
        if self
            .taint
            .as_deref()
            .is_none_or(|old| hq_agent::governance::source_gives_way(old, source))
        {
            self.taint = Some(source.to_string());
        }
    }

    /// Adds the files a finished tool call named, when the tool is one that may name files.
    fn collect_files(&mut self, tool: &str, result: &str) {
        let Some(vault) = &self.vault else { return };
        for entry in hq_tools::deliver::files_from_tool_result(vault, tool, result) {
            self.files
                .retain(|f| !hq_tools::deliver::replaces(&entry, f));
            let seen = self.files.iter().any(|f| f["path"] == entry["path"]);
            if !seen && self.files.len() < hq_tools::deliver::MAX_FILES_PER_REPLY {
                self.files.push(entry);
            }
        }
    }

    pub(super) fn set_offer(&mut self, offer: hq_tools::capabilities::offers::TurnOffer) {
        self.offer = Some(offer);
    }

    pub(super) fn is_driver_turn(&self) -> bool {
        self.driver.is_some()
    }

    /// The reply's steer port, shared with whatever hands it messages.
    pub(super) fn steer_port(&self) -> Arc<super::steer::SteerPort> {
        self.steer.clone()
    }

    pub(super) fn observe(&mut self, event: &SessionEvent) {
        match event {
            SessionEvent::TextDelta(s) => self.content.push_str(s),
            SessionEvent::Reasoning(s) if self.reasoning.chars().count() < MAX_REASONING_CHARS => {
                self.reasoning.push_str(s);
            }
            SessionEvent::ToolStart {
                tool_name,
                tool_call_id,
                arguments,
            } if self.steps.len() < MAX_STEPS => {
                if tool_name == hq_tools::send_to_topic::TOOL {
                    self.topic_calls
                        .push((tool_call_id.clone(), arguments.clone()));
                }
                if self.focus_topic.is_some()
                    && self.notes_used.len() < MAX_NOTES_SEEN
                    && NOTE_TOOLS.contains(&tool_name.as_str())
                    && let Some(path) = arguments.get("path").and_then(Value::as_str)
                    && !self.notes_used.iter().any(|p| p == path)
                {
                    self.notes_used.push(path.to_string());
                }
                self.steps.push(StepRecord {
                    id: tool_call_id.clone(),
                    name: tool_name.clone(),
                    args: args_preview(arguments, MAX_STEP_ARGS_CHARS),
                    words: step_words(tool_name, arguments),
                    result: None,
                    started: Instant::now(),
                    duration_ms: None,
                });
            }
            SessionEvent::Timing(t) if self.timings.len() < MAX_TIMINGS => {
                self.timings.push(t.clone());
            }
            SessionEvent::AdvisorEnd {
                call_id,
                advisor,
                family,
                lens,
                verdict,
                headline,
                points,
                blind_spots,
                duration_ms,
            } if self.advice.len() < MAX_ADVICE => {
                self.advice.push(json!({
                    "call_id": call_id, "advisor": advisor, "family": family, "lens": lens,
                    "verdict": verdict, "headline": headline, "points": points,
                    "blind_spots": blind_spots, "duration_ms": duration_ms,
                }));
            }
            SessionEvent::Recalled { ids } => {
                self.recalled = ids.iter().copied().take(MAX_RECALLED).collect();
            }
            SessionEvent::StepCredits { .. } if self.credits.len() < MAX_STEPS => {
                self.record_credits(event)
            }
            SessionEvent::ToolEnd {
                tool_name,
                tool_call_id,
                result,
            } => {
                self.collect_files(tool_name, result);
                for id in hq_tools::topic_read::topic_ids_in_result(tool_name, result) {
                    if !self.from_topics.contains(&id) && self.from_topics.len() < MAX_FROM_TOPICS {
                        self.from_topics.push(id);
                    }
                }
                if let Some(card) = hq_tools::settings_show::cards_in_result(
                    tool_name,
                    result,
                    &self.settings_cards,
                ) {
                    self.settings_cards.push(card);
                }
                if let Some(i) = self
                    .topic_calls
                    .iter()
                    .position(|(id, _)| id == tool_call_id)
                {
                    let (_, args) = self.topic_calls.swap_remove(i);
                    // One card per subject: a second offer of it, or an offer of what was sent, is noise.
                    if let Some(card) =
                        hq_tools::send_to_topic::card_in_result(tool_name, &args, result)
                        && self.topic_cards.len() < topic_cards::MAX_PER_REPLY
                        && !(card.kind == topic_cards::Kind::Offer
                            && self.topic_cards.iter().any(|c| c.name == card.name))
                    {
                        self.topic_cards.push(card);
                    }
                }
                if let Some(step) = self.steps.iter_mut().find(|s| &s.id == tool_call_id) {
                    step.result = Some(result_preview(result, MAX_STEP_RESULT_CHARS));
                    step.duration_ms = Some(step.started.elapsed().as_millis() as u64);
                }
            }
            _ => {}
        }
    }

    /// Keeps a step's credits with the first tool call it started, so a reload shows the badge in place.
    fn record_credits(&mut self, event: &SessionEvent) {
        let SessionEvent::StepCredits {
            turn,
            delta,
            input_tokens,
            output_tokens,
            model,
            ..
        } = event
        else {
            return;
        };
        let mut entry = json!({
            "turn": turn, "delta": delta, "input_tokens": input_tokens, "output_tokens": output_tokens, "model": model,
        });
        if let Some(first) = self.steps.get(self.credited_steps) {
            entry["tool_call_id"] = Value::String(first.id.clone());
        }
        self.credited_steps = self.steps.len();
        self.credits.push(entry);
    }

    /// HQ is stopping mid-reply: says so under what was written. A turn HQ started itself that
    /// wrote nothing yet leaves nothing behind.
    pub(super) fn cut_by_restart(&mut self) {
        let did_work = !self.content.trim().is_empty() || !self.steps.is_empty();
        if !did_work && self.driver.is_some() {
            return;
        }
        self.content = cut_text(&self.content);
    }

    /// How a reply that ended with `last` reads: the text to keep, and the part of it no screen has
    /// shown yet.
    ///
    /// A run that ended on a later step, or from outside (the time limit), gives only the reason.
    /// It goes under what the owner has already read, which used to be replaced by it.
    pub(super) fn closing(&self, last: &str, failed: bool, for_owner: bool) -> (String, String) {
        let written = self.content.trim_end();
        if written.trim().is_empty() {
            let text = if last.trim().is_empty() && !failed && for_owner {
                NOTHING_WRITTEN
            } else {
                last
            };
            return (text.to_string(), text.to_string());
        }
        if !failed || last.trim().is_empty() || last.contains(written.trim()) {
            return (last.to_string(), String::new());
        }
        // A step that broke off after some words gives those words, then the reason, and the
        // screen has had both.
        let (reason, unseen) = match last.rsplit_once("\n\n") {
            Some((_, reason)) => (reason, String::new()),
            None => (last, format!("\n\n{last}")),
        };
        (format!("{written}\n\n{reason}"), unseen)
    }

    /// Takes the reply for saving, once. `final_text` replaces the streamed text
    /// when the run returned its own (it can hold text that never streamed).
    /// None when it was already taken or there is nothing to keep.
    pub(super) fn take(&mut self, final_text: Option<&str>, stopped: bool) -> Option<ReplyToSave> {
        if self.saved {
            return None;
        }
        self.saved = true;
        let content = final_text
            .filter(|t| !t.is_empty())
            .unwrap_or(&self.content)
            .to_string();
        // A stop flag alone is not worth a message: stopped before anything happened saves nothing.
        let did_work =
            !self.steps.is_empty() || !self.reasoning.trim().is_empty() || !self.files.is_empty();
        if content.trim().is_empty() && !did_work {
            return None;
        }
        // A stopped reply was cut short; offering more under it would read oddly.
        let offer = self.offer.take().filter(|_| !stopped);
        let offer_kind = offer.as_ref().map(|o| o.kind);
        // The reply's own `Quick replies:` line becomes buttons and leaves the text; a plain
        // yes/no question gets Yes and No. A stopped reply was cut short and offers nothing.
        let (content, quick) = if stopped {
            let shown = hq_core::quick_replies::shown_len(&content);
            (content[..shown].to_string(), None)
        } else {
            let (text, quick) = hq_core::quick_replies::for_reply(&content, self.writer());
            (text, Some(quick))
        };
        // One thing to tap at a time: when HQ makes an offer, what the owner might say next waits.
        let quick = quick.filter(|q| {
            !q.options.is_empty()
                && !(offer.is_some() && q.kind == hq_core::quick_replies::Kind::Next)
        });
        let mut meta = self.meta(stopped);
        if let Some(quick) = &quick {
            let obj = meta.get_or_insert_with(|| Value::Object(Map::new()));
            obj["quick_replies"] = json!(quick.options);
            obj["quick_kind"] = json!(quick.kind.as_str());
        }
        // The fixed next steps are for a reply that suggested nothing itself.
        if !stopped && quick.is_none() {
            let kinds: Vec<&str> = self
                .files
                .iter()
                .filter_map(|f| f["kind"].as_str())
                .collect();
            let steps = hq_tools::capabilities::follow_ups::follow_ups(&self.tool_names(), &kinds);
            if !steps.is_empty() {
                let obj = meta.get_or_insert_with(|| Value::Object(Map::new()));
                obj["next_steps"] = serde_json::to_value(steps).unwrap_or(Value::Null);
            }
        }
        if let Some(offer) = offer {
            let obj = meta.get_or_insert_with(|| Value::Object(Map::new()));
            obj["offer"] = serde_json::to_value(offer).unwrap_or(Value::Null);
        }
        Some(ReplyToSave {
            content,
            meta,
            via: self.via,
            off_record: self.off_record,
            topic: self.topic.clone(),
            offer_kind,
            // A reply written inside a topic that only read that same topic has nothing to point at.
            from_topics: self
                .from_topics
                .iter()
                .filter(|id| self.topic.as_deref() != Some(id.as_str()))
                .cloned()
                .collect(),
            focus_topic: self.focus_topic.clone(),
            notes_used: self
                .vault
                .as_deref()
                .map(|v| crate::topic_send::vault_notes_for_edges(v, &self.notes_used))
                .unwrap_or_default(),
        })
    }

    fn meta(&self, stopped: bool) -> Option<Value> {
        let mut meta = Map::new();
        let reasoning: String = self.reasoning.chars().take(MAX_REASONING_CHARS).collect();
        if !reasoning.trim().is_empty() {
            meta.insert("reasoning".into(), Value::String(reasoning));
        }
        if !self.steps.is_empty() {
            let steps = self.steps.iter().map(StepRecord::to_json).collect();
            meta.insert("tool_steps".into(), Value::Array(steps));
        }
        if !self.timings.is_empty() {
            meta.insert("timings".into(), self.timings_json());
        }
        if !self.credits.is_empty() {
            meta.insert("step_credits".into(), Value::Array(self.credits.clone()));
        }
        if !self.files.is_empty() {
            meta.insert("files".into(), Value::Array(self.files.clone()));
        }
        if !self.advice.is_empty() {
            meta.insert("advice".into(), Value::Array(self.advice.clone()));
        }
        if !self.recalled.is_empty() {
            meta.insert("recalled".into(), json!(self.recalled));
        }
        // A stopped reply was cut short, so a card under it would answer a question it never
        // finished.
        if !self.settings_cards.is_empty() && !stopped {
            meta.insert("settings_cards".into(), json!(self.settings_cards));
        }
        // Work already passed on keeps its way there even when the reply was stopped; an offer goes.
        let cards: Vec<_> = self
            .topic_cards
            .iter()
            .filter(|c| !stopped || c.kind == topic_cards::Kind::Sent)
            .collect();
        if !cards.is_empty() {
            meta.insert(topic_cards::META_KEY.into(), json!(cards));
        }
        if stopped {
            meta.insert("stopped".into(), Value::Bool(true));
        }
        if let Some(driver) = &self.driver {
            meta.insert("driver".into(), driver.clone());
        }
        hq_agent::fold::stamp_reply(&mut meta, self.read.as_deref(), self.taint.as_deref());
        Some(Value::Object(meta))
    }
}

impl TurnRecord {
    /// Where this reply's time went: each span as an offset from the start, totals per kind, and
    /// the time no span covers (a model or tool call a surface never saw, or plain waiting).
    /// `unaccounted_ms` merges overlapping spans first, so parallel tools are not counted twice.
    fn timings_json(&self) -> Value {
        let origin = self.began.0;
        let spans: Vec<Value> = self
            .timings
            .iter()
            .map(|t| {
                json!({
                    "kind": t.kind.as_str(), "name": t.name, "call_id": t.call_id,
                    "start_ms": t.started_at_ms.saturating_sub(origin), "duration_ms": t.duration_ms,
                    "bytes_in": t.bytes_in, "bytes_out": t.bytes_out,
                })
            })
            .collect();
        let total = |kind: hq_core::types::TimingKind| -> u64 {
            self.timings
                .iter()
                .filter(|t| t.kind == kind)
                .map(|t| t.duration_ms)
                .sum()
        };
        let mut ranges: Vec<(u64, u64)> = self
            .timings
            .iter()
            .map(|t| {
                let start = t.started_at_ms.saturating_sub(origin);
                (start, start + t.duration_ms)
            })
            .collect();
        ranges.sort_unstable();
        let (mut covered, mut end) = (0u64, 0u64);
        for (start, stop) in ranges {
            covered += stop.saturating_sub(start.max(end));
            end = end.max(stop);
        }
        let wall = end.max(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(origin)
                .saturating_sub(origin),
        );
        json!({
            "started_at_ms": origin,
            "wall_ms": wall,
            "model_ms": total(hq_core::types::TimingKind::Model),
            "tool_ms": total(hq_core::types::TimingKind::Tool),
            "compaction_ms": total(hq_core::types::TimingKind::Compaction),
            "unaccounted_ms": wall.saturating_sub(covered),
            "spans": spans,
        })
    }
}

impl StepRecord {
    fn to_json(&self) -> Value {
        let mut v =
            json!({ "id": self.id, "name": self.name, "args": self.args, "step": self.words });
        if let Some(result) = &self.result {
            v["result"] = Value::String(result.clone());
        }
        if let Some(ms) = self.duration_ms {
            v["duration_ms"] = Value::from(ms);
        }
        v
    }
}

/// Tool arguments as JSON text a person may see: credential-named values
/// blanked, known secret shapes redacted, cut to `cap` characters.
pub(super) fn args_preview(arguments: &Value, cap: usize) -> String {
    let text = scrub(arguments).to_string();
    cap_chars(&hq_core::redact::redact_secrets(&text), cap)
}

/// The plain line for one call, under the same rule as [`args_preview`]: no credential in it.
pub(super) fn step_words(tool_name: &str, arguments: &Value) -> StepWords {
    let mut words = hq_core::step_words::words(tool_name, &scrub(arguments));
    for value in words.params.values_mut() {
        *value = hq_core::redact::redact_secrets(value).to_string();
    }
    words
}

/// A tool result a person may see: known secret shapes redacted, cut to `cap` characters.
pub(super) fn result_preview(result: &str, cap: usize) -> String {
    hq_core::redact::redact_secrets(&cap_chars(result, cap))
}

fn cap_chars(text: &str, cap: usize) -> String {
    text.chars().take(cap).collect()
}

fn names_a_secret(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SECRET_KEY_HINTS.iter().any(|hint| name.contains(hint))
}

/// Settings tools pass `{"key": "openrouter_api_key", "value": "..."}`: the
/// secret sits under `value`, and only its sibling says so.
const SETTING_NAME_FIELDS: &[&str] = &["key", "name", "field", "setting"];
const SETTING_VALUE_FIELD: &str = "value";

fn scrub(v: &Value) -> Value {
    match v {
        Value::Object(map) => {
            let secret_setting = SETTING_NAME_FIELDS.iter().any(|f| {
                map.get(*f)
                    .and_then(Value::as_str)
                    .is_some_and(names_a_secret)
            });
            Value::Object(
                map.iter()
                    .map(|(k, v)| {
                        let secret =
                            names_a_secret(k) || (secret_setting && k == SETTING_VALUE_FIELD);
                        (
                            k.clone(),
                            if secret {
                                Value::String(REDACTED.into())
                            } else {
                                scrub(v)
                            },
                        )
                    })
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(scrub).collect()),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrote(text: &str) -> TurnRecord {
        TurnRecord {
            content: text.into(),
            ..Default::default()
        }
    }

    #[test]
    fn a_run_stopped_from_outside_keeps_what_was_written() {
        let (text, unseen) = wrote("Half an answer ").closing("_Too long._", true, true);
        assert_eq!(text, "Half an answer\n\n_Too long._");
        assert_eq!(unseen, "\n\n_Too long._");
    }

    #[test]
    fn a_later_step_that_broke_off_keeps_the_earlier_ones() {
        let record = wrote("Looking. Found it, the ans");
        let (text, unseen) =
            record.closing("Found it, the ans\n\n_The connection dropped._", true, true);
        assert_eq!(
            text,
            "Looking. Found it, the ans\n\n_The connection dropped._"
        );
        assert_eq!(unseen, "", "the screen showed the error already");
    }

    #[test]
    fn a_finished_run_is_kept_as_it_ended() {
        let (text, unseen) = wrote("Looking. The answer.").closing("The answer.", false, true);
        assert_eq!((text.as_str(), unseen.as_str()), ("The answer.", ""));
    }

    #[test]
    fn only_the_owner_is_told_that_nothing_came() {
        assert_eq!(wrote("").closing("", false, true).0, NOTHING_WRITTEN);
        assert_eq!(wrote("").closing("", false, false).0, "");
    }

    fn start(id: &str, args: Value) -> SessionEvent {
        SessionEvent::ToolStart {
            tool_name: "bash".into(),
            tool_call_id: id.into(),
            arguments: args,
        }
    }

    fn end(id: &str, result: &str) -> SessionEvent {
        SessionEvent::ToolEnd {
            tool_name: "bash".into(),
            tool_call_id: id.into(),
            result: result.into(),
        }
    }

    fn end_for(tool: &str, id: &str, result: &str) -> SessionEvent {
        SessionEvent::ToolEnd {
            tool_name: tool.into(),
            tool_call_id: id.into(),
            result: result.into(),
        }
    }

    #[test]
    fn a_job_lists_its_latest_steps_and_which_are_finished() {
        let mut record = TurnRecord::default();
        for i in 0..WORK_STEPS + 2 {
            record.observe(&start(&i.to_string(), json!({ "command": "ls" })));
        }
        record.observe(&end(&(WORK_STEPS + 1).to_string(), "ok"));

        let steps = record.latest_steps();
        assert_eq!(steps.len(), WORK_STEPS);
        assert!(!steps[0].1);
        assert!(steps[WORK_STEPS - 1].1);
    }

    #[test]
    fn only_an_answer_turn_carries_the_tools_the_owner_approved() {
        let resume = TurnRecord::with_driver(json!({
            "mode": hq_agent::governance::parked::RESUME_MODE,
            "allow_tools": ["config_edit", "my_tool"],
        }));
        assert_eq!(resume.resume_allowed_tools(), ["config_edit", "my_tool"]);
        // The same field on any other kind of automated turn is ignored.
        let other =
            TurnRecord::with_driver(json!({"mode": "drive", "allow_tools": ["config_edit"]}));
        assert!(other.resume_allowed_tools().is_empty());
        assert!(TurnRecord::default().resume_allowed_tools().is_empty());
    }

    #[test]
    fn a_question_cards_options_are_saved_as_meta_and_the_trailer_line_is_not_shown() {
        let ask = "Needs you: should I restart the session so it can run `bun install`?";
        // The writer's own options win over the Yes/No a plain question would get.
        let mut rec = TurnRecord::with_driver(json!({"session_id": "hs-1", "mode": "drive"}));
        let saved = rec
            .take(
                Some(&format!(
                    "{ask}\n\nQuick replies: Yes, restart it | No, leave it"
                )),
                false,
            )
            .unwrap();
        assert_eq!(saved.content, ask);
        assert_eq!(
            saved.meta.unwrap()["quick_replies"],
            json!(["Yes, restart it", "No, leave it"])
        );
        // A plain yes/no question with no line gets Yes and No.
        let saved = TurnRecord::default().take(Some(ask), false).unwrap();
        assert_eq!(saved.content, ask);
        assert_eq!(saved.meta.unwrap()["quick_replies"], json!(["Yes", "No"]));
        // An open question, a sensitive one and a stopped reply get none.
        for (text, stopped) in [
            ("Needs you: which repo should it use?", false),
            (
                "Should I delete the old branch?\nQuick replies: Yes | No",
                false,
            ),
            (ask, true),
        ] {
            let saved = TurnRecord::default().take(Some(text), stopped).unwrap();
            let meta = saved.meta.unwrap();
            assert!(meta.get("quick_replies").is_none(), "{text}");
        }
    }

    fn test_offer() -> hq_tools::capabilities::offers::TurnOffer {
        hq_tools::capabilities::offers::TurnOffer {
            kind: "pasted_list",
            line: "I can turn that into tasks.".into(),
            reply: "Turn that list into separate tasks.".into(),
            send: true,
        }
    }

    #[test]
    fn a_reply_says_what_kind_of_thing_it_offers_and_offers_one_thing_at_a_time() {
        let text = "No preview is linked.\nQuick replies: Get me the preview | Send a helper";
        let kind = |mut rec: TurnRecord, text: &str| {
            let meta = rec.take(Some(text), false).unwrap().meta.unwrap();
            meta.get("quick_kind")
                .map(|k| k.as_str().unwrap().to_string())
        };
        let by = |d: Value| TurnRecord::with_driver(d);
        let pulse = json!({"mode": hq_db::pulse::WRAP_MODE, "reason": "pulse"});
        assert_eq!(kind(TurnRecord::default(), text).as_deref(), Some("next"));
        assert_eq!(kind(by(pulse.clone()), text).as_deref(), Some("steps"));
        // The heartbeat left the line out: there is still something to tap, except when it only
        // says what it started.
        let bare = "Best next step: get the preview in front of you.";
        assert_eq!(kind(by(pulse), bare).as_deref(), Some("ask"));
        let going_on = json!({"mode": hq_db::pulse::WRAP_MODE, "reason": "pulse_continue"});
        assert_eq!(kind(by(going_on), bare), None);
        // Steering a helper is history, not something to tap.
        assert_eq!(
            kind(by(json!({"session_id": "s", "mode": "drive"})), text),
            None
        );
        // An offer is already asking, so what the owner might say next is left out.
        let mut rec = TurnRecord::default();
        rec.set_offer(test_offer());
        assert_eq!(kind(rec, text), None);
        let mut rec = TurnRecord::default();
        rec.set_offer(test_offer());
        assert_eq!(
            kind(rec, "Which?\nQuick replies: A | B").as_deref(),
            Some("ask")
        );
        // The fixed next steps step back for the reply's own.
        for (text, fixed) in [(text, false), ("Found it.", true)] {
            let mut rec = TurnRecord::default();
            rec.observe(&SessionEvent::ToolStart {
                tool_name: "web_search".into(),
                tool_call_id: "t1".into(),
                arguments: json!({"query": "rain"}),
            });
            let meta = rec.take(Some(text), false).unwrap().meta.unwrap();
            assert_eq!(meta.get("next_steps").is_some(), fixed, "{text}");
        }
        // Cut short in the middle of the line: the half line is not shown.
        let mut rec = TurnRecord::default();
        let saved = rec
            .take(Some("Half done.\nQuick replies: Get"), true)
            .unwrap();
        assert_eq!(saved.content, "Half done.\n");
    }

    #[test]
    fn only_a_question_or_a_turn_told_to_propose_wants_the_owner() {
        let next = "Sent the note.\nQuick replies: Show me the note | Stop it";
        let asks = "Which repo?\nQuick replies: Site | Portal";
        let by = |mode: &str| TurnRecord::with_driver(json!({"session_id": "s", "mode": mode}));
        for mode in ["drive", "followup", "routine"] {
            assert!(!by(mode).wants_owner(next), "{mode}");
            assert!(by(mode).wants_owner(asks), "{mode}");
            assert!(by(mode).wants_owner("Needs you: it is stuck."), "{mode}");
        }
        for mode in ["chain", hq_db::pulse::WRAP_MODE] {
            assert!(by(mode).wants_owner(next), "{mode}");
            assert!(!by(mode).wants_owner("Done."), "{mode}");
        }
    }

    #[test]
    fn a_trusted_tools_files_become_cards_in_the_saved_meta_and_nothing_else_does() {
        let vault = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vault.path().join("Exports/2026-11")).unwrap();
        std::fs::write(vault.path().join("Exports/2026-11/a.xlsx"), b"x").unwrap();
        std::fs::write(vault.path().join("Exports/2026-11/b.docx"), b"x").unwrap();
        let named = |p: &str| json!({"files": [{"path": p}]}).to_string();

        let mut rec = TurnRecord::default();
        rec.set_vault(vault.path().to_path_buf());
        rec.observe(&end_for(
            "office_export",
            "1",
            &named("Exports/2026-11/a.xlsx"),
        ));
        // A web page that talks about a file, and a forged path from a trusted tool.
        rec.observe(&end_for("web_fetch", "2", &named("Exports/2026-11/b.docx")));
        rec.observe(&end_for("file_deliver", "3", &named("../../etc/passwd")));
        // The same file twice is one card.
        rec.observe(&end_for(
            "vault_export",
            "4",
            &named("Exports/2026-11/a.xlsx"),
        ));
        let saved = rec.take(Some("Done."), false).unwrap();
        let files = saved.meta.unwrap()["files"].clone();
        assert_eq!(files.as_array().unwrap().len(), 1, "{files}");
        assert_eq!(files[0]["path"], "Exports/2026-11/a.xlsx");
        assert_eq!(files[0]["kind"], "sheet");
    }

    /// HQ draws a diagram, then fixes it: the reply shows the fixed one alone.
    #[test]
    fn a_redrawn_canvas_shows_once_in_the_reply() {
        let vault = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vault.path().join("Exports/2026-11")).unwrap();
        std::fs::create_dir_all(vault.path().join("Notebooks/Design")).unwrap();
        std::fs::write(vault.path().join("Notebooks/Design/Order.md"), b"x").unwrap();
        for name in ["Order.png", "Order-2.png"] {
            std::fs::write(vault.path().join("Exports/2026-11").join(name), b"x").unwrap();
        }
        let drawn = |name: &str| {
            json!({"files": [{"path": format!("Exports/2026-11/{name}"),
                "note": "Notebooks/Design/Order.md", "shows": true}]})
            .to_string()
        };

        let mut rec = TurnRecord::default();
        rec.set_vault(vault.path().to_path_buf());
        rec.observe(&end_for("canvas", "1", &drawn("Order.png")));
        rec.observe(&end_for("canvas", "2", &drawn("Order-2.png")));
        let saved = rec.take(Some("Here is the order flow."), false).unwrap();
        let files = saved.meta.unwrap()["files"].clone();
        assert_eq!(files.as_array().unwrap().len(), 1, "{files}");
        assert_eq!(files[0]["path"], "Exports/2026-11/Order-2.png");
    }

    /// The owner asks for a spreadsheet: the agent's two calls leave a note, an xlsx under
    /// `Exports/`, one `files` card in the saved reply, and nothing outside the vault.
    #[cfg(feature = "suite")]
    #[tokio::test]
    async fn a_spreadsheet_request_ends_with_a_note_a_file_in_exports_and_a_card() {
        let vault = tempfile::tempdir().unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let tools = hq_tools_office::author::create_author_tools(vault.path().to_path_buf(), None);
        let tool = |name: &str| tools.iter().find(|t| t.name() == name).unwrap();
        let mut rec = TurnRecord::default();
        rec.set_vault(vault.path().to_path_buf());

        let made = tool("office_create")
            .execute(json!({
                "kind": "sheet", "title": "AI stocks",
                "sheets": [{"name": "Stocks", "columns": [
                    {"name": "ticker"}, {"name": "price", "type": "usd"}, {"name": "source"}, {"name": "as of", "type": "date"}],
                    "rows": [["NVDA", 120.5, "example.com/q", "2026-11-18"], ["AMD", null, "", ""]]}]
            }))
            .await
            .unwrap();
        rec.observe(&end_for("office_create", "1", &made.to_string()));
        let note = made["note"].as_str().unwrap();
        let exported = tool("office_export")
            .execute(json!({"path": note, "format": "xlsx"}))
            .await
            .unwrap();
        rec.observe(&end_for("office_export", "2", &exported.to_string()));

        let saved = rec
            .take(Some("Done: the sheet has two rows."), false)
            .unwrap();
        let files = saved.meta.unwrap()["files"].clone();
        let card = &files[0];
        assert_eq!(files.as_array().unwrap().len(), 1, "{files}");
        assert!(
            card["path"].as_str().unwrap().starts_with("Exports/"),
            "{card}"
        );
        assert_eq!(
            (card["kind"].as_str(), card["note"].as_str()),
            (Some("sheet"), Some(note))
        );
        assert!(vault.path().join(note).is_file());
        assert!(vault.path().join(card["path"].as_str().unwrap()).is_file());
        assert_eq!(
            std::fs::read_dir(scratch.path()).unwrap().count(),
            0,
            "nothing outside the vault"
        );
    }

    #[test]
    fn a_reply_that_only_made_a_file_is_still_saved() {
        let vault = tempfile::tempdir().unwrap();
        std::fs::write(vault.path().join("t.csv"), b"a").unwrap();
        let mut rec = TurnRecord::default();
        rec.set_vault(vault.path().to_path_buf());
        rec.observe(&end_for(
            "file_deliver",
            "1",
            &json!({"files": [{"path": "t.csv"}]}).to_string(),
        ));
        assert!(rec.take(None, true).is_some());
    }

    #[test]
    fn only_the_session_driver_is_a_session_driver_turn() {
        let session = TurnRecord::with_driver(json!({"session_id": "hs-1", "mode": "drive"}));
        let followup = TurnRecord::with_driver(json!({"mode": "followup", "turn_id": "t"}));
        assert!(session.is_driver_turn() && session.is_session_driver_turn());
        assert!(followup.is_driver_turn() && !followup.is_session_driver_turn());
        assert!(!TurnRecord::default().is_session_driver_turn());
    }

    #[test]
    fn credential_arguments_never_reach_the_page_or_the_store() {
        let args = json!({
            "command": "curl -H 'Authorization: Bearer abcdefghijklmnop1234' https://x", // gitleaks:allow
            "config": {"api_key": "plain-looking", "API_TOKEN": "x", "name": "ok"},
            "list": [{"password": "hunter2"}],
        });
        let shown = args_preview(&args, 10_000);
        assert!(
            !shown.contains("plain-looking") && !shown.contains("hunter2"),
            "{shown}"
        );
        assert!(!shown.contains("abcdefghijklmnop1234"), "{shown}");
        assert!(shown.contains("\"name\":\"ok\""), "{shown}");

        let result = result_preview("key sk-abcdefghijklmnopqrstuv done", 1_000); // gitleaks:allow
        assert!(!result.contains("sk-abcdefghijklmnopqrstuv"), "{result}"); // gitleaks:allow
    }

    #[test]
    fn real_provider_keys_and_config_lines_are_redacted() {
        let openrouter = "sk-or-v1-0123456789abcdef0123456789abcdef0123456789abcdef"; // gitleaks:allow
        let anthropic = "sk-ant-api03-AbCdEf0123456789_AbCdEf0123456789-xyz"; // gitleaks:allow
        let args = json!({
            "command": format!("OPENROUTER_API_KEY={openrouter} hq doctor"), // gitleaks:allow
            "settings": {"key": "openrouter_api_key", "value": "plainvalue123"},
            "note": format!("key is {anthropic}"),
        });
        let shown = args_preview(&args, 10_000);
        for secret in [openrouter, anthropic, "plainvalue123"] {
            assert!(!shown.contains(secret), "{secret} leaked in {shown}");
        }

        let file = format!(
            "openrouter_api_key: {openrouter}\nGITHUB_TOKEN=\"ghx_notatypicalshape99\"\nmodel: sonnet"
        ); // gitleaks:allow
        let result = result_preview(&file, 10_000);
        assert!(
            !result.contains(openrouter) && !result.contains("ghx_notatypicalshape99"),
            "{result}"
        );
        assert!(result.contains("model: sonnet"), "{result}");
    }

    #[test]
    fn a_reply_with_tools_keeps_capped_steps_and_reasoning() {
        let mut r = TurnRecord::default();
        r.observe(&SessionEvent::Reasoning("thinking".into()));
        r.observe(&start("c1", json!({"command": "x".repeat(5_000)})));
        r.observe(&end("c1", &"y".repeat(5_000)));

        let saved = r.take(Some(""), false).expect("tools-only reply is kept");
        assert_eq!(saved.content, "");
        let meta = saved.meta.unwrap();
        assert_eq!(meta["reasoning"], "thinking");
        let step = &meta["tool_steps"][0];
        assert_eq!(step["name"], "bash");
        assert_eq!(
            step["args"].as_str().unwrap().chars().count(),
            MAX_STEP_ARGS_CHARS
        );
        assert_eq!(
            step["result"].as_str().unwrap().chars().count(),
            MAX_STEP_RESULT_CHARS
        );
        assert!(step["duration_ms"].is_u64());
        assert!(meta.get("stopped").is_none());
    }

    #[test]
    fn a_reply_is_stamped_with_the_first_source_that_tainted_its_turn() {
        let mut r = TurnRecord::default();
        r.observe(&SessionEvent::TextDelta("partial".into()));
        r.set_taint("vault_search");
        r.set_taint("web_fetch");
        r.set_read("vault_search");
        // Stopped mid-turn: what was saved still says what the turn had read.
        let saved = r.take(None, true).unwrap();
        assert_eq!(saved.meta.unwrap()["taint"], "vault_search");
    }

    #[test]
    fn only_the_first_taker_saves() {
        let mut r = TurnRecord::default();
        r.observe(&SessionEvent::TextDelta("partial".into()));
        let stopped = r.take(None, true).unwrap();
        assert_eq!(stopped.content, "partial");
        assert_eq!(stopped.meta.unwrap()["stopped"], true);
        assert!(r.take(Some("full answer"), false).is_none());
    }

    #[test]
    fn the_run_text_wins_over_what_streamed_and_empty_turns_save_nothing() {
        let mut r = TurnRecord::default();
        r.observe(&SessionEvent::TextDelta("stream".into()));
        let saved = r.take(Some("final"), false).unwrap();
        assert_eq!(saved.content, "final");
        // A plain reply carries only its taint stamp: `null`, a clean turn.
        assert_eq!(saved.meta, Some(json!({"taint": null})));

        assert!(TurnRecord::default().take(Some(""), false).is_none());
        assert!(
            TurnRecord::default().take(None, true).is_none(),
            "a stop before any output saves nothing"
        );
    }

    fn credits(turn: u32, delta: Option<f64>) -> SessionEvent {
        SessionEvent::StepCredits {
            turn,
            credits_used_before: None,
            credits_used_after: None,
            delta,
            input_tokens: 10,
            output_tokens: 5,
            model: "m".into(),
            approximate: true,
        }
    }

    #[test]
    fn step_credits_are_saved_against_the_first_tool_call_of_their_step() {
        let mut r = TurnRecord::default();
        r.observe(&start("a", json!({})));
        r.observe(&start("b", json!({})));
        r.observe(&credits(1, Some(3.0)));
        r.observe(&start("c", json!({})));
        r.observe(&credits(2, None));
        r.observe(&credits(3, Some(1.5)));
        let meta = r.take(Some("done"), false).unwrap().meta.unwrap();
        let saved = meta["step_credits"].as_array().unwrap();
        assert_eq!(saved.len(), 3);
        assert_eq!(
            (
                saved[0]["tool_call_id"].as_str(),
                saved[0]["delta"].as_f64()
            ),
            (Some("a"), Some(3.0))
        );
        assert_eq!(
            (
                saved[1]["tool_call_id"].as_str(),
                saved[1]["delta"].is_null()
            ),
            (Some("c"), true)
        );
        assert!(
            saved[2].get("tool_call_id").is_none(),
            "the answering step used no tool"
        );
    }

    #[test]
    fn a_runaway_turn_stores_a_bounded_number_of_steps() {
        let mut r = TurnRecord::default();
        for i in 0..MAX_STEPS + 20 {
            r.observe(&start(&format!("c{i}"), json!({})));
        }
        let meta = r.take(None, false).unwrap().meta.unwrap();
        assert_eq!(meta["tool_steps"].as_array().unwrap().len(), MAX_STEPS);
    }

    #[test]
    fn a_reply_saves_where_its_time_went_without_double_counting_parallel_tools() {
        use hq_core::types::{CallTiming, TimingKind};
        let mut rec = TurnRecord::default();
        let origin = rec.began.0;
        let span = |kind, start: u64, ms: u64, name: &str| {
            SessionEvent::Timing(CallTiming {
                kind,
                name: name.into(),
                call_id: None,
                started_at_ms: origin + start,
                duration_ms: ms,
                bytes_in: 10,
                bytes_out: 20,
            })
        };
        rec.observe(&span(TimingKind::Model, 0, 1_000, "m"));
        rec.observe(&span(TimingKind::Tool, 1_000, 500, "a"));
        rec.observe(&span(TimingKind::Tool, 1_100, 500, "b")); // overlaps a
        rec.observe(&span(TimingKind::Model, 3_000, 1_000, "m")); // a gap of 1.4 s before it
        let t = rec.timings_json();
        assert_eq!(t["model_ms"], 2_000);
        assert_eq!(t["tool_ms"], 1_000);
        // covered: 0-1000, 1000-1600, 3000-4000 = 2600; wall is at least 4000.
        assert!(t["wall_ms"].as_u64().unwrap() >= 4_000);
        assert_eq!(
            t["unaccounted_ms"].as_u64().unwrap(),
            t["wall_ms"].as_u64().unwrap() - 2_600
        );
        assert_eq!(t["spans"][1]["start_ms"], 1_000);
        assert_eq!(t["spans"][1]["bytes_out"], 20);
        rec.observe(&SessionEvent::TextDelta("hi".into()));
        let saved = rec.take(None, false).unwrap();
        assert!(saved.meta.unwrap()["timings"]["spans"].is_array());
    }

    #[test]
    fn a_reply_remembers_which_notes_it_was_shown_and_no_more_than_the_cap() {
        let mut rec = TurnRecord::default();
        rec.observe(&SessionEvent::Recalled {
            ids: (1..=30).collect(),
        });
        rec.observe(&SessionEvent::TextDelta("hi".into()));
        let meta = rec.take(None, false).unwrap().meta.unwrap();
        assert_eq!(meta["recalled"].as_array().unwrap().len(), MAX_RECALLED);
        assert_eq!(meta["recalled"][0], 1);
    }

    #[test]
    fn a_reply_with_nothing_recalled_carries_no_recalled_key() {
        let mut rec = TurnRecord::default();
        rec.observe(&SessionEvent::TextDelta("hi".into()));
        let saved = rec.take(None, false).unwrap();
        assert!(saved.meta.is_none_or(|m| m.get("recalled").is_none()));
    }
    fn settings_start(id: &str, tool: &str) -> SessionEvent {
        SessionEvent::ToolStart {
            tool_name: tool.into(),
            tool_call_id: id.into(),
            arguments: json!({"setting": "model"}),
        }
    }

    #[test]
    fn a_reply_that_showed_a_settings_card_carries_its_id_and_no_values() {
        let mut rec = TurnRecord::default();
        rec.observe(&settings_start("c1", "settings_show"));
        rec.observe(&end_for(
            "settings_show",
            "c1",
            &json!({"settings_card": "model", "note": "x"}).to_string(),
        ));
        rec.observe(&SessionEvent::TextDelta("Here it is.".into()));
        let meta = rec.take(None, false).unwrap().meta.unwrap();
        assert_eq!(meta["settings_cards"], json!(["model"]));
    }

    #[test]
    fn a_reply_that_passed_or_offered_work_to_a_topic_carries_its_cards() {
        let record = || {
            let mut rec = TurnRecord::default();
            let calls = [("c1", "offer"), ("c2", "offer"), ("c3", "sent")];
            for (id, kind) in calls {
                rec.observe(&SessionEvent::ToolStart {
                    tool_name: "send_to_topic".into(),
                    tool_call_id: id.into(),
                    arguments: json!({"new_topic": "Laptop", "prompt": "Compare three"}),
                });
                let result = json!({"topic_card": {"kind": kind, "name": "Laptop"}});
                rec.observe(&end_for("send_to_topic", id, &result.to_string()));
            }
            rec.observe(&SessionEvent::TextDelta("Done.".into()));
            rec
        };
        let meta = record().take(None, false).unwrap().meta.unwrap();
        assert_eq!(
            meta["topic_cards"],
            json!([
                {"kind": "offer", "name": "Laptop", "prompt": "Compare three"},
                {"kind": "sent", "name": "Laptop", "prompt": "Compare three"},
            ])
        );
        let meta = record().take(None, true).unwrap().meta.unwrap();
        assert_eq!(meta["topic_cards"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn another_tool_naming_a_card_makes_none_and_a_stopped_reply_shows_none() {
        let mut rec = TurnRecord::default();
        rec.observe(&settings_start("c1", "web_fetch"));
        rec.observe(&end_for(
            "web_fetch",
            "c1",
            &json!({"settings_card": "model"}).to_string(),
        ));
        rec.observe(&SessionEvent::TextDelta("hi".into()));
        let meta = rec.take(None, false).unwrap().meta.unwrap();
        assert!(meta.get("settings_cards").is_none());

        let mut rec = TurnRecord::default();
        rec.observe(&settings_start("c2", "settings_show"));
        rec.observe(&end_for(
            "settings_show",
            "c2",
            &json!({"settings_card": "model"}).to_string(),
        ));
        rec.observe(&SessionEvent::TextDelta("hi".into()));
        let meta = rec.take(None, true).unwrap().meta.unwrap();
        assert!(meta.get("settings_cards").is_none());
    }

    fn advised(id: &str) -> SessionEvent {
        SessionEvent::AdvisorEnd {
            call_id: id.into(),
            advisor: "gpt-6.1-terra".into(),
            family: "openai".into(),
            lens: "risk".into(),
            verdict: "concerns".into(),
            headline: "h".into(),
            points: vec!["p".into()],
            blind_spots: vec![],
            duration_ms: 7,
        }
    }

    #[test]
    fn finished_advice_is_saved_capped_and_left_out_when_there_is_none() {
        let meta = TurnRecord::default()
            .take(Some("done"), false)
            .unwrap()
            .meta
            .unwrap();
        assert!(meta.get("advice").is_none());

        let mut rec = TurnRecord::default();
        for n in 0..MAX_ADVICE + 2 {
            rec.observe(&advised(&format!("c{n}")));
        }
        let meta = rec.take(Some("done"), false).unwrap().meta.unwrap();
        let advice = meta["advice"].as_array().unwrap();
        assert_eq!(advice.len(), MAX_ADVICE);
        assert_eq!(advice[0]["call_id"], "c0");
        assert_eq!(advice[0]["verdict"], "concerns");
        assert_eq!(advice[0]["points"], json!(["p"]));
    }
}
