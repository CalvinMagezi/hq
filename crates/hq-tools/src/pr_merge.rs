//! `pr_merge`: the owner asks HQ's chat to merge pull requests, and HQ does it after one approval.
//!
//! `check` reads each pull request through a host (its own `gh` login, run outside any sandbox)
//! and reports what it found: ready, or the first rule it breaks. It merges nothing and asks nobody.
//! `merge` is the change. The approval layer in `hq-agent` asks the owner once for the whole
//! call: the card lists every pull request with its repository, number, title, branch, commit and
//! the checks that passed, taken from what `check` read (`stored_text`), never from what the model
//! says about them. On the owner's yes the governance layer sets the owner secret
//! (`owner_attestation`), and only then does the tool merge, one pull request at a time, each with
//! the commit the owner saw. The host re-reads the pull request first and GitHub itself refuses the
//! merge if a commit landed in between, so a pull request that moved is skipped and reported.
//!
//! The rules a pull request must pass are the ones a helper's request passes
//! (`hq_core::merge_check`, run on the host): open, not a draft, a branch of the repository itself,
//! mergeable, every check passed. A helper's request must also aim at the default branch; the
//! owner's card does not need that, because it names both branches (`any_branch`): a pull request
//! into `staging` merges on one Allow, and a release from `staging` into `main` is merged with a
//! merge commit and keeps its branch. There is no refusal here that the owner cannot answer by
//! tapping Allow, except the ones that are about the pull request itself (conflict, red checks). `never_merge`
//! repositories are refused outright. Squash only; never forced, never `--admin`, never
//! auto-merge. The repository does not have to be on the helper lists
//! (`agent_host.publish.merge`): the owner's card is the allowance, for exactly these pull
//! requests at exactly these commits, and nothing is remembered for later.
//!
//! Only the owner's own typed chat lists the tool with an approval layer around it. Any other
//! path (a helper, a driver turn, the MCP gateway) has no way to set the secret, so `merge`
//! refuses there.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::config::{HqConfig, PublishConfig};
use hq_core::merge_check::{NEVER_MERGE_REASON, Waiver, parse_pr_ref, parse_waivers, waiver_for};
use hq_db::Database;
use serde_json::{Value, json};

use crate::agent_host::{Host, MergeAsk, MergeOutcome, blocking};
use crate::harness_session::merge::{host_refusal, shown_title};
use crate::owner_attestation;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub const TOOL: &str = "pr_merge";
/// Most pull requests one call may name, so a card stays readable.
const MAX_PRS: usize = 10;
/// How long what `check` read may be shown on a card and merged on. The host re-reads the pull
/// request at merge time, so this only stops a very old read from being offered again. It is as
/// long as an approval lives (24 hours): the owner often answers from a phone hours later, and an
/// approval whose read had been forgotten could not be spent, so the owner would be asked twice.
const FACTS_TTL: Duration = Duration::from_secs(24 * 60 * 60);
/// Remembered reads, oldest dropped first.
const MAX_FACTS: usize = 50;

/// Whether this call changes anything: only `merge` does.
pub fn changes_repository(args: &Value) -> bool {
    arg_str(args, "action") == "merge"
}

// ----- what check read -----

#[derive(Clone)]
struct Facts {
    outcome: MergeOutcome,
    /// The host it was read on; the merge goes through the same one.
    host: Option<String>,
    read_at: chrono::DateTime<chrono::Utc>,
    kept: Instant,
}

fn store() -> &'static Mutex<HashMap<String, Facts>> {
    static STORE: OnceLock<Mutex<HashMap<String, Facts>>> = OnceLock::new();
    STORE.get_or_init(Default::default)
}

fn fact_key(repo: &str, number: u64) -> String {
    format!("{}#{number}", repo.to_ascii_lowercase())
}

/// Records what a check read, for the card and the merge. Only the tool and tests call it.
pub fn remember(outcome: &MergeOutcome, host: Option<&str>) {
    let mut map = store().lock().unwrap_or_else(|p| p.into_inner());
    map.retain(|_, f| f.kept.elapsed() < FACTS_TTL);
    while map.len() >= MAX_FACTS {
        let Some(oldest) = map
            .iter()
            .min_by_key(|(_, f)| f.kept)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        map.remove(&oldest);
    }
    // The time of the read is on the card, so it is part of what the owner's approval binds. A
    // second check of the same commit keeps the first time, or checking again while the card waits
    // would change the card and void the answer.
    let key = fact_key(&outcome.repo, outcome.number);
    let read_at = map
        .get(&key)
        .filter(|f| f.outcome.head_sha.eq_ignore_ascii_case(&outcome.head_sha))
        .map_or_else(chrono::Utc::now, |f| f.read_at);
    map.insert(
        key,
        Facts {
            outcome: outcome.clone(),
            host: host.map(str::to_string),
            read_at,
            kept: Instant::now(),
        },
    );
}

fn recall(repo: &str, number: u64) -> Option<Facts> {
    let map = store().lock().unwrap_or_else(|p| p.into_inner());
    map.get(&fact_key(repo, number))
        .filter(|f| f.kept.elapsed() < FACTS_TTL)
        .cloned()
}

fn forget(repo: &str, number: u64) {
    store()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .remove(&fact_key(repo, number));
}

// ----- the request -----

/// One pull request named in a call: the address as given, and for `merge` the commit the owner
/// is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Req {
    repo: String,
    number: u64,
    sha: Option<String>,
    /// Rules the owner may set aside for this pull request on the card (`waive` in the call).
    waive: Vec<Waiver>,
}

fn is_sha(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.chars().all(|c| c.is_ascii_hexdigit())
}

/// The pull requests a call names. `prs` is a list of addresses (or `<owner>/<repo>#<n>`); for
/// `merge` each is `{pr, sha}`.
fn requests(args: &Value) -> Result<Vec<Req>> {
    let merging = changes_repository(args);
    let Some(list) = args.get("prs").and_then(Value::as_array) else {
        bail!("`prs` is a list of pull request addresses, or <owner>/<repo>#<number>");
    };
    if list.is_empty() || list.len() > MAX_PRS {
        bail!("name between 1 and {MAX_PRS} pull requests in `prs`");
    }
    let mut out: Vec<Req> = Vec::new();
    for item in list {
        let (pr, sha, waive) = match item {
            Value::String(s) => (s.clone(), None, Vec::new()),
            Value::Object(_) => (
                arg_str(item, "pr"),
                Some(arg_str(item, "sha")).filter(|s| !s.is_empty()),
                waivers_of(item)?,
            ),
            _ => bail!("each of `prs` is an address or {{pr, sha, waive}}"),
        };
        let Some((repo, number)) = parse_pr_ref(&pr) else {
            bail!("`{pr}` is not a pull request address or <owner>/<repo>#<number>");
        };
        if merging && !sha.as_deref().is_some_and(is_sha) {
            bail!(
                "`merge` needs the commit of every pull request, as `check` reported it: prs: [{{pr, sha}}]"
            );
        }
        let sha = sha.map(|s| s.to_ascii_lowercase());
        if out
            .iter()
            .any(|r| r.repo.eq_ignore_ascii_case(&repo) && r.number == number)
        {
            continue;
        }
        out.push(Req {
            repo,
            number,
            sha,
            waive,
        });
    }
    Ok(out)
}

/// The rules named in an item's `waive` list. An unknown word is an error, never "nothing".
fn waivers_of(item: &Value) -> Result<Vec<Waiver>> {
    let Some(list) = item.get("waive") else {
        return Ok(Vec::new());
    };
    let words: Vec<String> = list
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("`waive` is a list of words"))?
        .iter()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    if words.len() != list.as_array().map_or(0, Vec::len) {
        bail!("`waive` is a list of words");
    }
    parse_waivers(&words).map_err(anyhow::Error::msg)
}

fn keys_of(waive: &[Waiver]) -> Vec<String> {
    waive.iter().map(|w| w.key().to_string()).collect()
}

pub(crate) fn plain_host(args: &Value) -> Result<Option<String>> {
    let host = arg_str(args, "host");
    let host = host.trim();
    if host.is_empty() {
        return Ok(None);
    }
    let plain = host.chars().count() <= 80
        && host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    if !plain {
        bail!("`host` is a computer's name, as host_list shows it");
    }
    Ok(Some(host.to_string()))
}

// ----- the card -----

/// A refusal the approval layer shows the model as it is, instead of asking the owner about
/// something that cannot run.
#[derive(Debug)]
pub struct Refusal(pub String);

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refusal {}

/// What the owner is told the call does, built from the arguments alone. `None` for `check`.
pub fn describe(args: &Value) -> Option<String> {
    if !changes_repository(args) {
        return None;
    }
    Some(
        "If approved, HQ squash-merges each pull request listed above, one at a time, at exactly \
         the commit shown, with the GitHub login on the computer that read it. Before each merge \
         that computer reads the pull request again: one that has a new commit, a failing or \
         running check, a conflict or no longer targets the branch shown is skipped, not \
         merged, unless the card names it as an exception you are approving. GitHub's squash merge deletes the merged branch, except that a release from a long-lived \
         branch such as staging is merged with a merge commit and the branch is kept. Nothing is \
         forced, bypassed or set to merge later, and this approval covers only these pull requests."
            .into(),
    )
}

/// The pull requests as HQ read them, shown on the card and bound into its approval. Errors with a
/// [`Refusal`] when one was not checked, or was checked at another commit, so the owner is never
/// asked about something HQ has not looked at.
pub fn card_text(args: &Value) -> Result<Option<String>> {
    if !changes_repository(args) {
        return Ok(None);
    }
    let reqs = requests(args).map_err(|e| Refusal(e.to_string()))?;
    let mut lines = Vec::new();
    for r in reqs {
        let sha = r.sha.as_deref().unwrap_or_default();
        let Some(facts) = recall(&r.repo, r.number) else {
            return Err(Refusal(format!(
                "HQ has no recent read of {}#{}. Call pr_merge with action check first, then ask again with the commit it reports.",
                r.repo, r.number
            ))
            .into());
        };
        let o = &facts.outcome;
        if !o.head_sha.eq_ignore_ascii_case(sha) {
            return Err(Refusal(format!(
                "{}#{} was last read at commit {}, not {}. Call pr_merge with action check again.",
                r.repo, r.number, o.head_sha, sha
            ))
            .into());
        }
        let exception_note = exception_note(&r, o)?;
        lines.push(format!(
            "\u{2022} {repo}#{n}: {title}\n  branch {head} into {base}, commit {sha}{branch_note}\n  checks passed: {checks}{exception_note}\n  {url}\n  read from GitHub at {at} UTC",
            branch_note = branch_note(o),
            repo = o.repo,
            n = o.number,
            title = shown_title(&o.title),
            head = shown_title(&o.head_ref),
            base = shown_title(&o.base),
            sha = o.head_sha,
            checks = if o.checks.is_empty() {
                "none".to_string()
            } else {
                o.checks.join(", ")
            },
            url = o.url,
            at = facts.read_at.format("%H:%M"),
        ));
    }
    Ok(Some(lines.join("\n")))
}

/// The lines for a pull request that breaks a rule the owner may set aside: one line each, in
/// fixed words plus what the host saw. A rule the read found broken and the call does not name is
/// a [`Refusal`], so the owner is never asked to approve an exception the call did not ask for,
/// and never one the model did not name.
fn exception_note(r: &Req, o: &MergeOutcome) -> Result<String> {
    let mut out = String::new();
    for e in &o.exceptions {
        let Some(w) = Waiver::parse(&e.rule) else {
            return Err(Refusal(format!(
                "{}#{} was read with an exception HQ does not know ({}); check it again",
                r.repo,
                r.number,
                shown_title(&e.rule)
            ))
            .into());
        };
        if !r.waive.contains(&w) {
            return Err(Refusal(format!(
                "{}#{} breaks a rule the owner has not been asked to set aside ({}). To merge it anyway, call pr_merge again with waive: [\"{}\"] on that pull request, then the card asks the owner about exactly that.",
                r.repo,
                r.number,
                shown_title(&e.detail),
                w.key()
            ))
            .into());
        }
        out.push_str(&format!(
            "\n  You are approving an exception: {}. ({})",
            w.words(),
            shown_title(&e.detail)
        ));
    }
    Ok(out)
}

/// A plain line for the card when the merge is not an ordinary branch into the default branch,
/// so the owner sees what is different before tapping Allow.
fn branch_note(o: &MergeOutcome) -> String {
    let mut notes = Vec::new();
    let base = shown_title(&o.base);
    let default = shown_title(&o.default_branch);
    if !default.is_empty() && !o.base.eq_ignore_ascii_case(&o.default_branch) {
        notes.push(format!(
            "\n  This merges into {base}, not the repository's default branch ({default})."
        ));
    }
    if hq_core::merge_check::branch_is_long_lived(&o.head_ref, &o.default_branch) {
        notes.push(format!(
            "\n  {} is a long-lived branch: it is merged with a merge commit and the branch is kept.",
            shown_title(&o.head_ref)
        ));
    }
    notes.concat()
}

// ----- the tool -----

pub struct PrMergeTool {
    db: Arc<Database>,
}

impl PrMergeTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }
}

/// The computer that last ran a helper in a worktree of this repository, so a merge goes where
/// the GitHub login that opened the pull request lives.
pub(crate) fn host_of_repo(db: &Database, repo: &str) -> Option<String> {
    let name = repo.rsplit('/').next()?.to_ascii_lowercase();
    let needle = format!("/worktrees/{name}/");
    let rows = db
        .with_conn(|c| hq_db::harness_sessions_registry::list(c, None, 200))
        .ok()?;
    rows.into_iter()
        .find(|r| r.cwd.to_ascii_lowercase().contains(&needle))
        .map(|r| r.host)
}

/// Hosts by name, built once per call.
struct Hosts<'a> {
    open: &'a (dyn Fn(Option<&str>) -> Result<Host> + Sync),
    made: HashMap<Option<String>, Host>,
}

impl Hosts<'_> {
    fn get(&mut self, name: Option<&str>) -> Result<Host> {
        let key = name.map(str::to_string);
        if let Some(h) = self.made.get(&key) {
            return Ok(h.clone());
        }
        let host = (self.open)(name)?;
        self.made.insert(key, host.clone());
        Ok(host)
    }
}

async fn ask_host(host: &Host, ask: MergeAsk) -> Result<MergeOutcome> {
    let host = host.clone();
    blocking(move || host.pr_merge(&ask).map_err(host_refusal))
        .await?
        .map_err(|e| anyhow::anyhow!("{}", host_is_old(&e.to_string())))
}

/// A host built before `any_branch` rejects the whole request as an unknown field. Say what is
/// wrong and what fixes it, so the owner is never left with a bare protocol error.
fn host_is_old(reason: &str) -> String {
    if reason.contains("any_branch") || reason.contains("`waive`") {
        "this computer's HQ host is older than this merge: it needs to be updated first (host_update, which asks the owner once), then merge again".into()
    } else {
        reason.to_string()
    }
}

/// Why a pull request could not be read as ready.
enum NotReady {
    /// `never_merge` repository.
    NeverMerge(String),
    /// No computer could be opened for it.
    NoHost(anyhow::Error),
    /// The host read it and refused, or answered for another pull request.
    Refused(String),
}

impl std::fmt::Display for NotReady {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NeverMerge(why) | Self::Refused(why) => f.write_str(why),
            Self::NoHost(e) => write!(f, "{e}"),
        }
    }
}

/// Reads one pull request through its host and remembers what was read for the card.
async fn read_one(
    db: &Database,
    cfg: &PublishConfig,
    r: &Req,
    host_arg: Option<&str>,
    hosts: &mut Hosts<'_>,
) -> std::result::Result<MergeOutcome, NotReady> {
    if cfg.never_merges(&r.repo) {
        return Err(NotReady::NeverMerge(format!(
            "HQ never merges in {}: {NEVER_MERGE_REASON}",
            r.repo
        )));
    }
    let name = host_arg
        .map(str::to_string)
        .or_else(|| host_of_repo(db, &r.repo));
    let host = hosts.get(name.as_deref()).map_err(NotReady::NoHost)?;
    let read = MergeAsk {
        repo: r.repo.clone(),
        number: r.number,
        approved_sha: None,
        credit: None,
        any_branch: true,
        approved_base: None,
        waive: keys_of(&r.waive),
    };
    match ask_host(&host, read).await {
        Ok(o) if o.repo.eq_ignore_ascii_case(&r.repo) && o.number == r.number => {
            remember(&o, name.as_deref());
            Ok(o)
        }
        Ok(_) => Err(NotReady::Refused(
            "the host answered for a different pull request than the one asked about".into(),
        )),
        Err(e) => Err(NotReady::Refused(e.to_string())),
    }
}

/// What a read of one pull request found, for a caller that acts on it without a model.
#[derive(Debug)]
// One short-lived value per read: boxing the read would only move every caller (hq-web matches it).
#[allow(clippy::large_enum_variant)]
pub enum Readiness {
    /// Ready to merge as read; the read is remembered, so the approval card can quote it.
    Ready(Box<MergeOutcome>),
    /// A rule is broken. `reason` is the host's own wording and may carry text from the pull
    /// request: show only `block`.
    Blocked {
        block: hq_core::merge_check::Block,
        reason: String,
    },
    /// HQ's own rule: this repository's pull requests are never merged.
    NeverMerge,
    /// No computer could read it.
    NoHost(String),
}

/// Reads one pull request exactly as `pr_merge` `check` does (same rules, same host choice,
/// same remembered facts) and returns what it found as a value, so the green-CI path can raise
/// the owner's merge card with no model turn. Merges nothing.
pub async fn read_for_card(
    db: &Database,
    repo: &str,
    number: u64,
    host: Option<&str>,
) -> Readiness {
    let open = |name: Option<&str>| crate::agent_host::host(name);
    let mut hosts = Hosts {
        open: &open,
        made: HashMap::new(),
    };
    let cfg = match HqConfig::load_cached() {
        Ok(c) => c.agent_host.publish,
        Err(e) => return Readiness::NoHost(format!("HQ's settings could not be read: {e}")),
    };
    read_with(db, &cfg, repo, number, host, &mut hosts).await
}

async fn read_with(
    db: &Database,
    cfg: &PublishConfig,
    repo: &str,
    number: u64,
    host: Option<&str>,
    hosts: &mut Hosts<'_>,
) -> Readiness {
    let req = Req {
        repo: repo.to_string(),
        number,
        sha: None,
        waive: Vec::new(),
    };
    match read_one(db, cfg, &req, host, hosts).await {
        Ok(o) => Readiness::Ready(Box::new(o)),
        Err(NotReady::NeverMerge(_)) => Readiness::NeverMerge,
        Err(NotReady::NoHost(e)) => Readiness::NoHost(e.to_string()),
        Err(NotReady::Refused(reason)) => Readiness::Blocked {
            block: hq_core::merge_check::classify(&reason),
            reason,
        },
    }
}

/// Merges one pull request with no card, for the green-CI pass of a repository the owner listed
/// under `agent_host.publish.merge.on_green`. The caller has already asked
/// `hq_core::merge_on_green::judge`; this is the one place that merges without the owner's secret,
/// and it re-checks the two things that need no judgement: the repository is still listed and not
/// on `never_merge`. The host then re-reads the pull request with its own login, refuses on any
/// rule `hq_core::merge_check` has, and squash-merges only if the head is still `sha`
/// (`--match-head-commit`). The error is a plain reason with no text from the pull request.
pub async fn merge_on_green(
    repo: &str,
    number: u64,
    sha: &str,
    host: Option<&str>,
) -> std::result::Result<MergeOutcome, String> {
    let cfg = HqConfig::load_cached()
        .map_err(|_| "HQ's settings could not be read".to_string())?
        .agent_host
        .publish;
    if !cfg.merges_on_green(repo) {
        return Err(format!("merge on green is not turned on for {repo}"));
    }
    if !is_sha(sha) {
        return Err("the commit to merge is not a full commit id".to_string());
    }
    let host = crate::agent_host::host(host)
        .map_err(|_| "no computer could be reached to merge it".to_string())?;
    let ask = MergeAsk {
        repo: repo.to_string(),
        number,
        approved_sha: Some(sha.to_string()),
        credit: hq_core::contributor::configured_credit(repo),
        // Merge on green is default branch only: no card was shown, so no other base is allowed.
        any_branch: false,
        approved_base: None,
        waive: Vec::new(),
    };
    match ask_host(&host, ask).await {
        Ok(done) if done.merged => {
            forget(repo, number);
            tracing::info!(pr = %format!("{repo}#{number}"), sha = %done.head_sha, "pr_merge: merged on green");
            Ok(done)
        }
        Ok(_) => Err("the computer did not merge it".to_string()),
        Err(_) => {
            forget(repo, number);
            Err("the computer refused the merge (the pull request may have moved); the merge card is raised instead".to_string())
        }
    }
}

/// The arguments of the `merge` call for one pull request read at `sha`: what the card binds.
pub fn merge_call(repo: &str, number: u64, sha: &str) -> Value {
    json!({ "action": "merge", "prs": [{ "pr": format!("{repo}#{number}"), "sha": sha }] })
}

/// Whether `args` is a `merge` call for this pull request at this commit.
pub fn is_merge_of(args: &Value, repo: &str, number: u64, sha: &str) -> bool {
    changes_repository(args)
        && requests(args).is_ok_and(|reqs| {
            reqs.iter().any(|r| {
                r.repo.eq_ignore_ascii_case(repo)
                    && r.number == number
                    && r.sha
                        .as_deref()
                        .is_some_and(|s| s.eq_ignore_ascii_case(sha))
            })
        })
}

/// Reads each pull request and says which are ready. Nothing is merged.
async fn check_with(
    db: &Database,
    cfg: &PublishConfig,
    reqs: &[Req],
    host_arg: Option<&str>,
    hosts: &mut Hosts<'_>,
) -> Result<Value> {
    let (mut ready, mut refused) = (Vec::new(), Vec::new());
    let mut waivable = false;
    for r in reqs {
        let shown = format!("{}#{}", r.repo, r.number);
        match read_one(db, cfg, r, host_arg, hosts).await {
            Ok(o) => ready.push(json!({
                "pr": shown,
                "title": shown_title(&o.title),
                "branch": o.head_ref,
                "base": o.base,
                "default_branch": o.default_branch,
                "sha": o.head_sha,
                "checks_passed": o.checks,
                "exceptions": o.exceptions.iter().map(|e| json!({
                    "rule": e.rule,
                    "detail": shown_title(&e.detail),
                })).collect::<Vec<_>>(),
                "url": o.url,
            })),
            // Opening the host failed: the whole call fails, as it always did.
            Err(NotReady::NoHost(e)) => return Err(e),
            Err(e) => {
                let why = e.to_string();
                let mut item = json!({ "pr": shown, "why": why });
                if let (NotReady::Refused(_), Some(w)) = (&e, waiver_for(&why)) {
                    // The owner can still approve this one on the card.
                    item["owner_can_accept"] = json!(w.key());
                    waivable = true;
                }
                refused.push(item);
            }
        }
    }
    let next = if waivable {
        "Some pull requests are refused only for a rule the owner can set aside: an item with `owner_can_accept` can still be merged if the owner accepts that exception. Tell the owner in a sentence what is wrong (for example the check that failed) and ask whether to merge anyway; if they say yes, call check again with prs: [{pr, waive: [<owner_can_accept>]}], then merge with prs: [{pr, sha, waive: [...]}]. The card then says plainly that they are approving an exception. Do not decide this for them, and never send them to GitHub to merge by hand. For the rest: checks running: pr_watch; a conflict: a helper can rebase it; a draft or a fork cannot be merged from here, say so."
    } else if ready.is_empty() {
        "Nothing is ready to merge. Tell the owner why for each pull request, and what HQ can do about it (checks running: pr_watch; a conflict: a helper can rebase it). Never send the owner to GitHub to merge by hand."
    } else {
        "To merge, call pr_merge with action merge and prs: [{pr, sha}] for the ready ones the owner \
         wants merged, using the sha shown here. HQ asks the owner once for the whole list on a card \
         that shows these facts; nothing merges until they approve. Tell the owner what is ready \
         and what is not, in a sentence each."
    };
    Ok(json!({ "ready": ready, "refused": refused, "next": next }))
}

/// Merges what the owner approved. The caller has checked the owner's secret.
async fn merge_with(reqs: &[Req], hosts: &mut Hosts<'_>) -> Result<Value> {
    let (mut merged, mut skipped) = (Vec::new(), Vec::new());
    for r in reqs {
        let shown = format!("{}#{}", r.repo, r.number);
        let sha = r.sha.clone().unwrap_or_default();
        let Some(facts) = recall(&r.repo, r.number) else {
            skipped.push(json!({ "pr": shown, "why": "not checked recently; call check first" }));
            continue;
        };
        if !facts.outcome.head_sha.eq_ignore_ascii_case(&sha) {
            skipped.push(json!({
                "pr": shown,
                "why": "checked at a different commit than the one approved; check again",
            }));
            continue;
        }
        let host = hosts.get(facts.host.as_deref())?;
        // Only a rule the read found broken AND the call names reaches the host as set aside.
        let waive: Vec<String> = facts
            .outcome
            .exceptions
            .iter()
            .filter(|e| r.waive.iter().any(|w| w.key() == e.rule))
            .map(|e| e.rule.clone())
            .collect();
        let go = MergeAsk {
            repo: r.repo.clone(),
            number: r.number,
            approved_sha: Some(sha.clone()),
            credit: hq_core::contributor::configured_credit(&r.repo),
            any_branch: true,
            approved_base: Some(facts.outcome.base.clone()),
            waive,
        };
        match ask_host(&host, go).await {
            Ok(done) if done.merged => {
                tracing::info!(pr = %shown, sha = %done.head_sha, "pr_merge: merged after the owner approved");
                forget(&r.repo, r.number);
                merged.push(json!({ "pr": shown, "url": done.url, "sha": done.head_sha }));
            }
            Ok(_) => skipped.push(json!({ "pr": shown, "why": "the host did not merge it" })),
            Err(e) => {
                forget(&r.repo, r.number);
                skipped.push(json!({ "pr": shown, "why": e.to_string() }));
            }
        }
    }
    Ok(json!({
        "merged": merged,
        "not_merged": skipped,
        "note": "Tell the owner what merged and what did not, with each reason. A skipped pull request \
                 needs a new check and a new approval.",
    }))
}

#[async_trait]
impl HqTool for PrMergeTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn search_hint(&self) -> Option<&str> {
        Some("Merge a pull request with approval")
    }

    fn description(&self) -> &str {
        "Merge pull requests the owner names. Two steps. First action check with prs: [\"<owner>/<repo>#<n>\" or the pull request address, ...]: HQ reads each one and reports which are ready (open, not a draft, mergeable, every check passed) and which are not and why; nothing merges. Then action merge with prs: [{pr, sha}] for the ready ones, using the sha check reported: the owner gets ONE approval card listing every pull request with its branch, commit and passing checks, and HQ squash-merges them only after they approve. Never forces. If check says owner_can_accept, ask the owner; if they accept, pass waive: [word] on that pull request in both calls. If only checks are running, call pr_watch. Optional host."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["check", "merge"] },
                "prs": {
                    "type": "array",
                    "description": "check: pull request addresses or <owner>/<repo>#<n>, or {pr, waive}. merge: objects {pr, sha} with the sha check reported, plus waive: [words] only for a rule the owner agreed to set aside.",
                    "items": {}
                },
                "host": { "type": "string", "description": "Computer to use, as host_list shows it" }
            },
            "required": ["action", "prs"]
        })
    }

    fn category(&self) -> &str {
        "harness"
    }

    async fn cannot_run_now(&self, args: &Value) -> Option<String> {
        if !changes_repository(args) {
            return None;
        }
        // The computers `merge` will use: the ones that read the pull requests.
        let mut asked: Vec<Option<String>> = Vec::new();
        for facts in requests(args)
            .ok()?
            .iter()
            .filter_map(|r| recall(&r.repo, r.number))
        {
            if asked.contains(&facts.host) {
                continue;
            }
            let host = match &facts.host {
                Some(name) => name.clone(),
                None => HqConfig::load_cached().ok()?.agent_host.default_host,
            };
            if let Some(why) =
                crate::host_ready::blocked(&host, crate::host_ready::Needs::Answering).await
            {
                return Some(why);
            }
            asked.push(facts.host);
        }
        None
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let action = arg_str(&args, "action");
        if action != "check" && action != "merge" {
            bail!("action is check or merge");
        }
        let reqs = requests(&args)?;
        let host_arg = plain_host(&args)?;
        let cfg = HqConfig::load_cached()?.agent_host.publish;
        let open = |name: Option<&str>| crate::agent_host::host(name);
        let mut hosts = Hosts {
            open: &open,
            made: HashMap::new(),
        };
        if action == "check" {
            return check_with(&self.db, &cfg, &reqs, host_arg.as_deref(), &mut hosts).await;
        }
        owner_attestation::require(&args)?;
        for r in &reqs {
            if cfg.never_merges(&r.repo) {
                bail!("HQ never merges in {}: {NEVER_MERGE_REASON}", r.repo);
            }
        }
        merge_with(&reqs, &mut hosts).await
    }
}

#[cfg(test)]
mod tests;
