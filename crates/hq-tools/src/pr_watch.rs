//! `pr_watch`: watch the CI of pull requests without holding the chat. The owner says "watch CI and
//! ping me when green"; HQ registers the watch and the turn ends in one line. From then on the
//! daemon ([`sweep`], every minute tick, one read per watch every two minutes) reads the pull
//! requests through the owner's computer and its own `gh` login, and when they settle it posts one
//! line in the chat that asked (a topic's, else main) and one inbox item (which pushes): all green, a failure, or the time
//! limit. No model call is involved while it waits, so a watch costs nothing but the `gh` reads.
//!
//! Before this existed a "watch" in the phone or web chat had nothing to run on (`watch_create`
//! is for Telegram and Discord), so the model polled inside its own turn: the stop button stayed
//! on and nothing else could be asked. Several watches run at once (at most [`MAX_OPEN`]), they
//! live in `pr_watches` so a restart loses none, each ends by itself at its time limit, and
//! `cancel` stops one or all of them from chat.
//!
//! What the owner is told is built from the repository, the pull request numbers and the check
//! states alone: no pull request title and no text a check printed reaches the chat line.

use std::collections::HashSet;
use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::config::PublishConfig;
use hq_core::merge_check::{CheckState, PrChecks, parse_pr_ref};
use hq_core::types::{PR_WATCH_SOURCE, ValueItem, ValueKind};
use hq_db::Database;
use hq_db::pr_watch_wakes as wakes;
use hq_db::pr_watches::{self, PrWatch, WatchedPr};
use serde_json::{Value, json};

use crate::agent_host::{AgentHostError, Host, PrChecksAsk, blocking};
use crate::host_run::jobs::took;
use hq_tool_api::registry::{HqTool, ToolPolicy};
use hq_tool_api::util::arg_str;

pub const TOOL: &str = "pr_watch";
/// The kind of the chat line about a watch.
pub const NOTICE_KIND: &str = "pr_watch";
/// Seconds between two reads of one watch.
pub const POLL_SECS: i64 = 120;
/// Watches running at once.
pub const MAX_OPEN: usize = 10;
/// Pull requests one watch may follow.
const MAX_PRS: usize = 10;
/// How long a watch runs when no `minutes` is given, and the most it may be given.
const DEFAULT_MINUTES: i64 = 180;
const MAX_MINUTES: i64 = 24 * 60;
/// Reads that fail for this long end the watch, with a line saying so.
const UNREADABLE_AFTER_SECS: i64 = 30 * 60;
/// A pipeline watch (one HQ opened for its own pull request) that cannot be read is not given up
/// on: it is asked again this often until its own time limit, so a computer that slept through a
/// night still has its pull request noticed when it wakes.
const PIPELINE_RETRY_SECS: i64 = 10 * 60;
/// Ended watches are kept this long for `list`, then deleted.
const KEEP_ENDED_SECS: i64 = 7 * 24 * 60 * 60;
/// Most names in a title before it says "and N more".
const NAMES_SHOWN: usize = 4;
/// Check names shown for one pull request in the inbox body.
const CHECKS_SHOWN: usize = 3;

// ----- what a read means -----

/// The watch's word for one pull request, from what `gh` reported.
fn state_of(c: &PrChecks) -> &'static str {
    match c.state.as_str() {
        "MERGED" => "merged",
        "CLOSED" => "closed",
        _ => match c.overall.as_str() {
            "passed" => "passed",
            "failed" => "failed",
            // `none` is a push whose checks have not reported yet.
            _ => "pending",
        },
    }
}

fn is_ok(state: &str) -> bool {
    matches!(state, "passed" | "merged")
}

fn is_settled(state: &str) -> bool {
    matches!(state, "passed" | "failed" | "merged" | "closed")
}

/// What to do about the states just read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Nothing to say yet.
    Keep,
    /// A pull request failed while others still run: say so once, keep watching.
    EarlyRed,
    /// Every pull request settled: `GREEN` if all passed or merged, else `RED`.
    Finish(&'static str),
}

pub fn decide(prs: &[WatchedPr], early_red_sent: bool) -> Decision {
    if !prs.is_empty() && prs.iter().all(|p| is_settled(&p.state)) {
        let all_ok = prs.iter().all(|p| is_ok(&p.state));
        return Decision::Finish(if all_ok {
            pr_watches::GREEN
        } else {
            pr_watches::RED
        });
    }
    if !early_red_sent && prs.iter().any(|p| p.state == "failed") {
        return Decision::EarlyRed;
    }
    Decision::Keep
}

// ----- what the owner is told -----

fn short_repo(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or(repo)
}

fn name(p: &WatchedPr) -> String {
    format!("{}#{}", short_repo(&p.repo), p.number)
}

/// `hq#1187, hq#1188 and 2 more`.
fn names<'a>(prs: impl IntoIterator<Item = &'a WatchedPr>) -> String {
    let all: Vec<String> = prs.into_iter().map(name).collect();
    if all.len() <= NAMES_SHOWN {
        return all.join(", ");
    }
    format!(
        "{} and {} more",
        all[..NAMES_SHOWN].join(", "),
        all.len() - NAMES_SHOWN
    )
}

fn with_state(prs: &[WatchedPr], pick: impl Fn(&str) -> bool) -> Vec<&WatchedPr> {
    prs.iter().filter(|p| pick(&p.state)).collect()
}

/// A check name for the inbox body: one line, short.
fn shown_check(name: &str) -> String {
    let one_line: String = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = one_line.chars().take(60).collect();
    if one_line.chars().count() > 60 {
        format!("{cut}…")
    } else {
        cut
    }
}

fn pr_line(p: &WatchedPr, read: Option<&PrChecks>) -> String {
    let who = name(p);
    let Some(c) = read else {
        return format!("{who}: {}", p.state);
    };
    match p.state.as_str() {
        "passed" => format!("{who}: all {} checks passed", c.checks.len()),
        "merged" => format!("{who}: merged"),
        "closed" => format!("{who}: closed without merging"),
        "failed" => {
            let failed: Vec<String> = c
                .checks
                .iter()
                .filter(|k| k.state == CheckState::Failed)
                .map(|k| shown_check(&k.name))
                .collect();
            let more = failed.len().saturating_sub(CHECKS_SHOWN);
            let mut text = failed
                .into_iter()
                .take(CHECKS_SHOWN)
                .collect::<Vec<_>>()
                .join(", ");
            if more > 0 {
                text.push_str(&format!(" and {more} more"));
            }
            format!("{who}: failed: {text}")
        }
        _ => {
            let running = c
                .checks
                .iter()
                .filter(|k| k.state == CheckState::Pending)
                .count();
            if c.checks.is_empty() {
                format!("{who}: no checks have reported yet")
            } else {
                format!(
                    "{who}: {running} of {} checks still running",
                    c.checks.len()
                )
            }
        }
    }
}

/// How a watch ended or what it has to say, for [`build_ping`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Green,
    Red,
    EarlyRed,
    Expired,
    Unreadable,
    /// A pipeline watch that cannot be read for a long time but keeps trying.
    Unreachable,
}

impl Event {
    fn key(self) -> &'static str {
        match self {
            Event::Green => "green",
            Event::Red => "red",
            Event::EarlyRed => "early-red",
            Event::Expired => "expired",
            Event::Unreadable => "unreadable",
            Event::Unreachable => "unreachable",
        }
    }
}

/// What the owner is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ping {
    /// The inbox title, which is also the push headline.
    pub title: String,
    /// The inbox body: one line per pull request.
    pub body: String,
    /// The one line in the chat. Never carries a check name or a title.
    pub chat_line: String,
}

/// The words for `event`. `reads` lines up with `watch.prs`; a pull request not read this pass has
/// `None` and is described by its last state alone.
pub fn build_ping(
    event: Event,
    watch: &PrWatch,
    prs: &[WatchedPr],
    reads: &[Option<PrChecks>],
    now: i64,
) -> Ping {
    let after = took(now - watch.created_at);
    let body = prs
        .iter()
        .enumerate()
        .map(|(i, p)| pr_line(p, reads.get(i).and_then(Option::as_ref)))
        .collect::<Vec<_>>()
        .join("\n");
    let all = names(prs);
    let failed = names(with_state(prs, |s| s == "failed" || s == "closed"));
    let running = with_state(prs, |s| !is_settled(s));
    let (title, chat_line) = match event {
        Event::Green => (
            format!("CI green on {all}"),
            format!("CI is green on {all}, {after} after I started watching."),
        ),
        Event::Red => (
            format!("CI failed on {failed}"),
            format!(
                "CI finished on {all} and did not go green: {failed} did not pass. Ask me and I will read which checks failed."
            ),
        ),
        Event::EarlyRed => (
            format!("CI failed on {failed}"),
            format!(
                "CI failed on {failed} while {} {} still running. I keep watching the rest. Ask me and I will read which checks failed.",
                names(running.iter().copied()),
                if running.len() == 1 { "is" } else { "are" }
            ),
        ),
        Event::Expired => (
            format!("Still waiting on CI for {}", names(running.iter().copied())),
            format!(
                "I stopped watching {all} after {after}: {} had not finished. Ask me to watch again if you still want it.",
                names(running.iter().copied())
            ),
        ),
        Event::Unreachable => (
            format!("Cannot read CI for {all} yet"),
            format!(
                "I cannot read CI for {all}: {} has not answered for {}. I keep trying every {} until it does.",
                host_name(watch),
                took(UNREADABLE_AFTER_SECS),
                took(PIPELINE_RETRY_SECS)
            ),
        ),
        Event::Unreadable => (
            format!("Cannot read CI for {all}"),
            format!(
                "I could not read CI for {all} for {} and stopped watching. Ask me to watch again once {} answers.",
                took(UNREADABLE_AFTER_SECS),
                host_name(watch)
            ),
        ),
    };
    Ping {
        title,
        body,
        chat_line,
    }
}

/// The host a watch reads through, in words.
fn host_name(watch: &PrWatch) -> String {
    watch
        .host
        .as_deref()
        .map_or("your computer".to_string(), |h| h.to_string())
}

/// Says it once: one inbox item (pushed) and one line in the chat that asked. Both are keyed by the
/// watch and the event, so saying it again after a crash adds nothing.
fn announce(db: &Database, watch: &PrWatch, event: Event, ping: &Ping) -> Result<bool> {
    let key = format!("pr-watch-{}-{}", watch.id, event.key());
    let item = ValueItem::new(
        PR_WATCH_SOURCE,
        ValueKind::Fyi,
        ping.title.clone(),
        ping.body.clone(),
    )
    .with_dedup_key(key.clone());
    hq_db::value_items::emit(db, &item)?;
    db.with_conn(|c| {
        let thread = hq_db::topics::chat::report_thread(c, watch.owner_thread.as_deref())?;
        if hq_db::chat::notice_exists(c, &thread, NOTICE_KIND, &key)? {
            return Ok(false);
        }
        let notice = json!({ "kind": NOTICE_KIND, "subject": key, "watch": watch.short_ref() });
        hq_db::chat::add_notice(c, &thread, &ping.chat_line, &notice)?;
        Ok(true)
    })
}

// ----- reading -----

/// The result of reading every pull request of a watch, in order.
struct Read {
    prs: Vec<WatchedPr>,
    checks: Vec<Option<PrChecks>>,
}

/// Reads each pull request through `host`. Stops at the first failure, so a host that is asleep
/// costs one wait, not one per pull request.
fn read_all(host: &Host, prs: &[WatchedPr]) -> std::result::Result<Read, AgentHostError> {
    let mut out = Vec::with_capacity(prs.len());
    let mut checks = Vec::with_capacity(prs.len());
    for p in prs {
        let c = host.pr_checks(&PrChecksAsk {
            repo: p.repo.clone(),
            number: p.number,
        })?;
        // The host answers for the pull request asked about; anything else is not trusted.
        if !c.repo.eq_ignore_ascii_case(&p.repo) || c.number != p.number {
            return Err(AgentHostError::Api {
                code: "mismatch".into(),
                message: "the host answered for a different pull request".into(),
            });
        }
        out.push(WatchedPr {
            repo: p.repo.clone(),
            number: p.number,
            state: state_of(&c).to_string(),
        });
        checks.push(Some(c));
    }
    Ok(Read { prs: out, checks })
}

// ----- the daemon's pass -----

/// What one pass did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub read: usize,
    pub finished: usize,
    pub pinged: usize,
}

/// Opens a host by name (`None` is the default host).
pub type Resolve<'a> = &'a dyn Fn(Option<&str>) -> Result<Host>;

/// Reads every watch that is due, tells the owner what settled, ends what is over. Costs one small
/// query when no watch is running. Blocking: call it from a blocking thread.
pub fn sweep(db: &Database, resolve: Resolve<'_>, now: i64) -> Result<Swept> {
    let mut swept = Swept::default();
    // A computer that did not answer this pass is not asked again by the next watch.
    let mut down: HashSet<Option<String>> = HashSet::new();
    for w in pr_watches::watching(db)? {
        if w.next_check_at > now {
            continue;
        }
        if down.contains(&w.host) {
            fail(db, &w, now, "the computer did not answer", &mut swept)?;
            continue;
        }
        let read = match resolve(w.host.as_deref()) {
            Ok(host) => read_all(&host, &w.prs).map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        match read {
            Ok(read) => {
                swept.read += 1;
                settle(db, &w, read, now, &mut swept)?;
            }
            Err(e) => {
                down.insert(w.host.clone());
                fail(db, &w, now, &e, &mut swept)?;
            }
        }
    }
    pr_watches::prune(db, now - KEEP_ENDED_SECS)?;
    Ok(swept)
}

/// A good read: say what changed, and end the watch when it settled or ran out of time.
fn settle(db: &Database, w: &PrWatch, read: Read, now: i64, swept: &mut Swept) -> Result<()> {
    match decide(&read.prs, w.early_red_sent) {
        Decision::Finish(status) => {
            let event = if status == pr_watches::GREEN {
                Event::Green
            } else {
                Event::Red
            };
            say(db, w, event, &read, now, swept)?;
            queue_wakes(db, w, &read, now);
            end(db, w, status, now, swept)?;
        }
        Decision::EarlyRed => {
            say(db, w, Event::EarlyRed, &read, now, swept)?;
            queue_wakes(db, w, &read, now);
            pr_watches::record_read(db, &w.id, &read.prs, now + POLL_SECS, true)?;
        }
        Decision::Keep if now >= w.expires_at => {
            say(db, w, Event::Expired, &read, now, swept)?;
            pr_watches::record_read(db, &w.id, &read.prs, now + POLL_SECS, w.early_red_sent)?;
            end(db, w, pr_watches::EXPIRED, now, swept)?;
        }
        Decision::Keep => {
            pr_watches::record_read(db, &w.id, &read.prs, now + POLL_SECS, w.early_red_sent)?;
        }
    }
    Ok(())
}

/// Leaves a wake for the owning chat for every pull request that settled failed or, once the whole
/// watch is green, passed. The table keeps one row per pull request, outcome, commit and attempt,
/// so a second sweep, a second watch or a restart wakes nothing twice. A watch with no chat wakes
/// nobody. What the wake says and does is `wake` and the web driver's business; nothing read from
/// CI is stored here, only check names and the commit.
fn queue_wakes(db: &Database, w: &PrWatch, read: &Read, now: i64) {
    let Some(thread) = w.owner_thread.as_deref() else {
        return;
    };
    let all_ok = read.prs.iter().all(|p| is_ok(&p.state));
    for (p, c) in read.prs.iter().zip(&read.checks) {
        let Some(c) = c else { continue };
        let (outcome, checks) = match p.state.as_str() {
            "failed" => (
                wakes::FAILED,
                c.checks
                    .iter()
                    .filter(|k| k.state == CheckState::Failed)
                    .map(|k| shown_check(&k.name))
                    .collect::<Vec<_>>(),
            ),
            "passed" if all_ok => (wakes::GREEN, Vec::new()),
            _ => continue,
        };
        let others: Vec<String> = read
            .prs
            .iter()
            .filter(|o| !(o.repo == p.repo && o.number == p.number))
            .map(|o| format!("{}#{}", o.repo, o.number))
            .collect();
        let attempt = wakes::reruns(db, &p.repo, p.number, &c.head_sha).unwrap_or(0);
        let added = wakes::add(
            db,
            &wakes::NewWake {
                watch_id: &w.id,
                owner_thread: Some(thread),
                repo: &p.repo,
                number: p.number,
                outcome,
                sha: &c.head_sha,
                attempt,
                checks: &checks,
                others: &others,
                host: w.host.as_deref(),
                now,
            },
        );
        if let Err(e) = added {
            tracing::warn!(watch = %w.short_ref(), error = %e, "pr-watch: could not queue a wake");
        }
    }
}

/// A read that failed: try again soon, and give up after [`UNREADABLE_AFTER_SECS`] or at the time
/// limit, saying so.
fn fail(db: &Database, w: &PrWatch, now: i64, error: &str, swept: &mut Swept) -> Result<()> {
    let since = w.unreadable_since.unwrap_or(now);
    let unreadable = now - since >= UNREADABLE_AFTER_SECS;
    // A pipeline watch is the only thing that notices its pull request (a failed check to fix, a
    // green one to put on the owner's merge card). It says once that it cannot read, then keeps
    // asking at a slower pace until its own time limit, instead of giving up on a computer that
    // is only asleep.
    let keeps_trying = unreadable && w.branch.is_some() && now < w.expires_at;
    let next = if keeps_trying {
        now + PIPELINE_RETRY_SECS
    } else {
        now + POLL_SECS
    };
    pr_watches::record_failure(db, &w.id, now, next, error)?;
    if keeps_trying {
        let read = Read {
            prs: w.prs.clone(),
            checks: vec![None; w.prs.len()],
        };
        return say(db, w, Event::Unreachable, &read, now, swept);
    }
    if unreadable || now >= w.expires_at {
        // A pipeline watch that kept trying ends at its time limit as expired, not as unreadable.
        let unreadable = unreadable && w.branch.is_none();
        let event = if unreadable {
            Event::Unreadable
        } else {
            Event::Expired
        };
        let read = Read {
            prs: w.prs.clone(),
            checks: vec![None; w.prs.len()],
        };
        say(db, w, event, &read, now, swept)?;
        let status = if unreadable {
            pr_watches::UNREADABLE
        } else {
            pr_watches::EXPIRED
        };
        end(db, w, status, now, swept)?;
    }
    Ok(())
}

fn say(
    db: &Database,
    w: &PrWatch,
    event: Event,
    read: &Read,
    now: i64,
    swept: &mut Swept,
) -> Result<()> {
    let ping = build_ping(event, w, &read.prs, &read.checks, now);
    if announce(db, w, event, &ping)? {
        swept.pinged += 1;
    }
    Ok(())
}

fn end(db: &Database, w: &PrWatch, status: &str, now: i64, swept: &mut Swept) -> Result<()> {
    if pr_watches::end(db, &w.id, status, now)? {
        swept.finished += 1;
    }
    Ok(())
}

// ----- the tool -----

pub struct PrWatchTool {
    db: Arc<Database>,
    /// The web chat this tool's session answers: where a settled watch wakes a turn.
    owner_thread: Option<String>,
}

impl PrWatchTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self {
            db,
            owner_thread: None,
        }
    }

    /// Binds the watches this tool makes to the web chat that asked for them.
    pub fn with_owner_thread(mut self, thread: Option<String>) -> Self {
        self.owner_thread = thread;
        self
    }
}

/// The pull requests a call names: addresses or `<owner>/<repo>#<n>`, at most [`MAX_PRS`].
fn requested(args: &Value) -> Result<Vec<WatchedPr>> {
    let Some(list) = args.get("prs").and_then(Value::as_array) else {
        bail!("`prs` is a list of pull request addresses, or <owner>/<repo>#<number>");
    };
    if list.is_empty() || list.len() > MAX_PRS {
        bail!("name between 1 and {MAX_PRS} pull requests in `prs`");
    }
    let mut out: Vec<WatchedPr> = Vec::new();
    for item in list {
        let text = item.as_str().unwrap_or_default();
        let Some((repo, number)) = parse_pr_ref(text) else {
            bail!("`{text}` is not a pull request address or <owner>/<repo>#<number>");
        };
        if out
            .iter()
            .any(|p| p.repo.eq_ignore_ascii_case(&repo) && p.number == number)
        {
            continue;
        }
        out.push(WatchedPr {
            repo,
            number,
            state: "unknown".into(),
        });
    }
    Ok(out)
}

fn minutes_of(args: &Value) -> Result<i64> {
    match args.get("minutes") {
        None | Some(Value::Null) => Ok(DEFAULT_MINUTES),
        Some(v) => match v.as_i64() {
            Some(m) if (1..=MAX_MINUTES).contains(&m) => Ok(m),
            _ => bail!("minutes is a whole number from 1 to {MAX_MINUTES}"),
        },
    }
}

fn summary(w: &PrWatch, now: i64) -> Value {
    json!({
        "id": w.id,
        "ref": w.short_ref(),
        "status": w.status,
        "watching": w.prs.iter().map(|p| json!({ "pr": format!("{}#{}", p.repo, p.number), "state": p.state })).collect::<Vec<_>>(),
        "host": w.host,
        "minutes_left": ((w.expires_at - now).max(0) + 59) / 60,
        "unreadable_for_minutes": w.unreadable_since.map(|s| (now - s).max(0) / 60),
    })
}

/// Reads for `create`, blocking: states for the PRs, or why one cannot be read.
struct FirstRead {
    prs: Vec<WatchedPr>,
    /// The computer did not answer; the watch is still made and the pass keeps trying.
    unreached: Option<String>,
}

fn first_read(host: Host, prs: Vec<WatchedPr>) -> Result<FirstRead> {
    match read_all(&host, &prs) {
        Ok(read) => Ok(FirstRead {
            prs: read.prs,
            unreached: None,
        }),
        Err(AgentHostError::Api { code, message }) => bail!(
            "{} could not read those pull requests ({code}): {message}. Nothing is being watched. Check the address, or that the computer's GitHub login can see it.",
            host.name()
        ),
        Err(e) => Ok(FirstRead {
            prs,
            unreached: Some(e.to_string()),
        }),
    }
}

impl PrWatchTool {
    async fn create(&self, args: &Value) -> Result<Value> {
        let prs = requested(args)?;
        let minutes = minutes_of(args)?;
        let host_name = crate::pr_merge::plain_host(args)?
            .or_else(|| crate::pr_merge::host_of_repo(&self.db, &prs[0].repo));
        let cfg = hq_core::config::HqConfig::load_cached()?.agent_host.publish;
        self.create_with(prs, minutes, host_name, &cfg, &|name| {
            crate::agent_host::host(name)
        })
        .await
    }

    async fn create_with(
        &self,
        prs: Vec<WatchedPr>,
        minutes: i64,
        host_name: Option<String>,
        _cfg: &PublishConfig,
        open: &(dyn Fn(Option<&str>) -> Result<Host> + Sync),
    ) -> Result<Value> {
        let now = chrono::Utc::now().timestamp();
        // The same set already watched: say so instead of piling up a second one.
        let same = |w: &PrWatch| {
            w.prs.len() == prs.len()
                && prs.iter().all(|p| {
                    w.prs
                        .iter()
                        .any(|q| q.repo.eq_ignore_ascii_case(&p.repo) && q.number == p.number)
                })
        };
        if let Some(w) = pr_watches::watching(&self.db)?.into_iter().find(same) {
            let mut v = summary(&w, now);
            v["note"] = json!(
                "Already watching exactly these pull requests; nothing new was started. Tell the owner in one line, and do not wait or poll."
            );
            return Ok(v);
        }
        let host = open(host_name.as_deref())?;
        let first = {
            let prs = prs.clone();
            blocking(move || first_read(host, prs)).await??
        };
        let FirstRead { prs, unreached } = first;
        if unreached.is_none() {
            match decide(&prs, false) {
                Decision::Finish(status) => {
                    // Nothing to wait for: say so now.
                    return Ok(json!({
                        "settled": true,
                        "result": status,
                        "pull_requests": prs.iter().map(|p| json!({ "pr": format!("{}#{}", p.repo, p.number), "state": p.state })).collect::<Vec<_>>(),
                        "note": "Every pull request has already finished. Nothing is being watched. Tell the owner the result now in a sentence or two.",
                    }));
                }
                Decision::EarlyRed | Decision::Keep => {}
            }
        }
        let id = uuid::Uuid::new_v4().to_string();
        let early_red = prs.iter().any(|p| p.state == "failed");
        let watch = pr_watches::create(
            &self.db,
            &pr_watches::NewWatch {
                id: &id,
                prs: &prs,
                host: host_name.as_deref(),
                created_at: now,
                expires_at: now + minutes * 60,
                first_check_at: now + POLL_SECS,
                owner_thread: self.owner_thread.as_deref(),
                branch: None,
                task_id: None,
                last_signature: None,
            },
            MAX_OPEN,
        )?;
        if early_red {
            // Already failing while others run: the owner is told at once, in this reply, not later.
            self.db.with_conn(|c| {
                c.execute(
                    "UPDATE pr_watches SET early_red_sent = 1 WHERE id = ?1",
                    [&watch.id],
                )?;
                Ok(())
            })?;
        }
        let mut v = summary(&watch, now);
        v["note"] = json!(format!(
            "Watching. This turn is finished: do not wait, poll, sleep or check again yourself. HQ reads them every {} minutes and posts one line in this chat plus a notification when they are all green, one fails, or {minutes} minutes pass. Tell the owner in one line that you are watching{}. Stop it with pr_watch action cancel.",
            POLL_SECS / 60,
            if early_red {
                ", and say which already failed"
            } else {
                ""
            },
        ));
        if let Some(why) = unreached {
            v["warning"] = json!(format!(
                "The computer did not answer just now ({why}). The watch will keep trying; say so."
            ));
        }
        Ok(v)
    }

    fn list(&self) -> Result<Value> {
        let now = chrono::Utc::now().timestamp();
        let watches: Vec<Value> = pr_watches::watching(&self.db)?
            .iter()
            .map(|w| summary(w, now))
            .collect();
        Ok(json!({ "watches": watches }))
    }

    fn cancel(&self, args: &Value) -> Result<Value> {
        let now = chrono::Utc::now().timestamp();
        let reference = arg_str(args, "id");
        let reference = reference.trim();
        let targets: Vec<PrWatch> = if reference.eq_ignore_ascii_case("all") {
            pr_watches::watching(&self.db)?
        } else if reference.is_empty() {
            bail!(
                "name the watch to cancel by its ref (pr_watch action list shows it), or id: \"all\""
            );
        } else {
            match pr_watches::find_running(&self.db, reference)? {
                Some(w) => vec![w],
                None => bail!("no running watch matches `{reference}`"),
            }
        };
        let mut cancelled = Vec::new();
        for w in targets {
            if pr_watches::end(&self.db, &w.id, pr_watches::CANCELLED, now)? {
                cancelled.push(w.short_ref().to_string());
            }
        }
        Ok(json!({ "cancelled": cancelled }))
    }
}

#[async_trait]
impl HqTool for PrWatchTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "Watch the CI of pull requests without waiting: use this whenever the owner says watch CI, ping me when green, or check CI again in a few minutes, and never poll or sleep inside the turn. action create with prs: [\"<owner>/<repo>#<n>\" or the pull request address, ...] registers the watch and returns at once; HQ then reads the checks every 2 minutes with no model call, and posts one line in the chat plus a notification when all are green, when one fails, or after `minutes` (default 180, at most 1440). Several watches can run at once and survive a restart. action list shows them; action cancel with id (the ref from list, or \"all\") stops one. Optional host: the computer whose GitHub login reads them (default: the one that worked on that repository). For anything other than CI, use remind_create (a time) or routine (a schedule)."
    }

    fn search_hint(&self) -> Option<&str> {
        Some("watch CI of pull requests, ping me when green or failed, check CI again later")
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["create", "list", "cancel"] },
                "prs": {
                    "type": "array",
                    "description": "create: pull request addresses or <owner>/<repo>#<n>",
                    "items": { "type": "string" }
                },
                "minutes": { "type": "integer", "description": "create: stop watching after this many minutes (default 180, at most 1440)" },
                "host": { "type": "string", "description": "create: computer to read through, as host_list shows it" },
                "id": { "type": "string", "description": "cancel: the watch ref from list, or \"all\"" }
            },
            "required": ["action"]
        })
    }

    fn category(&self) -> &str {
        "scheduling"
    }

    fn is_read_only(&self) -> bool {
        false
    }

    fn is_destructive(&self) -> bool {
        false
    }

    // A turn nobody is in (a routine, a helper's follow-up) must not start watches of its own.
    fn requires_live_user_turn(&self) -> bool {
        true
    }

    fn tool_policy(&self) -> ToolPolicy {
        ToolPolicy::Weak
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        match arg_str(&args, "action").as_str() {
            "create" => self.create(&args).await,
            "list" => self.list(),
            "cancel" => self.cancel(&args),
            other => bail!("action is create, list or cancel, not '{other}'"),
        }
    }
}

pub mod ci_fix;
pub mod react;
pub mod wake;

#[cfg(test)]
mod tests;
