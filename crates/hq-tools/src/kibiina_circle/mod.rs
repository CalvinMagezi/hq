//! `kibiina_circle`: HQ starts the owner's Kibiina circle and lets their computers into it, so
//! nobody carries codes between terminals.
//!
//! `look` (no card) asks each computer `kibiina status --json`, behind the wall that keeps HQ and
//! the owner's logins out of reach. What it finds is kept for [`FACTS_TTL`] and is what a card is
//! built from: a change to a computer HQ has not looked at is not put to the owner at all.
//!
//! `create` starts a circle on one computer. The eight recovery words go straight to [`words`]
//! and reach only the owner's screen. `add` lets another computer in: it asks the new computer
//! for its request code, a computer that is the circle's admin answers with an invite, and the
//! new computer joins. The hub's line travels sealed to the new computer (`kib1-link-`), so HQ
//! never holds the hub's secret, and no code is returned to the model.
//!
//! Both changes are owner attested: they run only after the owner approves exactly that call, in
//! HQ's chat or on the card an outside agent's call raises. A member of a circle reads everything
//! in it, so the card says so.

pub mod copies;
#[cfg(test)]
mod tests;
pub mod words;

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use async_trait::async_trait;
use serde::Deserialize;
use serde_json::{Value, json};
use zeroize::Zeroize;

use crate::agent_host::{AgentHostError, ExecAsk, ExecOutcome, ExecWall, Host, blocking};
use crate::owner_attestation;
use crate::pr_merge::Refusal;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

pub const TOOL: &str = "kibiina_circle";

/// How long what a look found may stand behind a card.
pub const FACTS_TTL: Duration = Duration::from_secs(60 * 60);
const ROLES: &[&str] = &["writer", "contributor", "reader", "admin"];
const DEFAULT_ROLE: &str = "writer";
const DEFAULT_CIRCLE: &str = "home";
const MAX_CIRCLE_NAME: usize = 40;
/// A code is cut into words no longer than this: the host takes at most 4096 bytes a word, and
/// kibiina joins the words of a code back together.
const CODE_PIECE: usize = 4000;
const WORDS: usize = 8;
const QUICK: u64 = 120;
/// A sync over a slow link.
const SLOW: u64 = 600;

/// Whether this call changes a computer.
pub fn changes_circle(args: &Value) -> bool {
    matches!(arg_str(args, "action").as_str(), "create" | "add")
}

fn word(args: &Value, key: &str) -> String {
    arg_str(args, key).trim().to_string()
}

fn role_of(args: &Value) -> String {
    let role = word(args, "role");
    if role.is_empty() {
        DEFAULT_ROLE.into()
    } else {
        role
    }
}

fn circle_name_of(args: &Value) -> String {
    let name = word(args, "name");
    if name.is_empty() {
        DEFAULT_CIRCLE.into()
    } else {
        name
    }
}

/// A helper, a team or a handed-over turn may not ask. An outside agent may: the owner answers its
/// card like any other.
fn from_a_helper(args: &Value) -> bool {
    [
        crate::harness_session::FROM_SESSION_ARG,
        crate::harness_session::CALLER_SESSION_ARG,
        crate::harness_session::HANDOFF_SCOPE_ARG,
        crate::harness_session::TASKS_SCOPE_ARG,
        "team",
    ]
    .iter()
    .any(|k| {
        args.get(*k)
            .is_some_and(|v| !v.is_null() && v.as_str().is_none_or(|s| !s.trim().is_empty()))
    })
}

/// Why a call may not be asked about at all, from its arguments alone.
pub fn refusal(args: &Value) -> Option<String> {
    match arg_str(args, "action").as_str() {
        "" | "look" => return None,
        "create" | "add" => {}
        other => return Some(format!("unknown action '{other}': use look, create or add")),
    }
    if from_a_helper(args) {
        return Some("A helper or a team cannot change the owner's circle.".into());
    }
    let host = word(args, "host");
    if !crate::host_clean::plain_host(&host) {
        return Some("Name the computer (host), as host_overview shows it.".into());
    }
    if arg_str(args, "action") == "create" {
        let name = circle_name_of(args);
        let plain = name.chars().count() <= MAX_CIRCLE_NAME
            && !name.starts_with('-')
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'));
        return (!plain).then(|| {
            format!(
                "Give the circle a short name of letters, numbers and spaces (at most {MAX_CIRCLE_NAME})."
            )
        });
    }
    let via = word(args, "via");
    if !via.is_empty() && !crate::host_clean::plain_host(&via) {
        return Some("via names the computer that is the circle's admin.".into());
    }
    if via == host {
        return Some("A computer cannot let itself in: via is another computer.".into());
    }
    let role = role_of(args);
    (!ROLES.contains(&role.as_str())).then(|| format!("role is one of: {}", ROLES.join(", ")))
}

/// What a computer in a circle says about it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Member {
    pub circle_id: String,
    #[serde(default)]
    pub circle_name: String,
    #[serde(default)]
    pub role: String,
    /// `hub`, `folder` or `none`.
    #[serde(default)]
    pub road: String,
    #[serde(default)]
    pub devices: Vec<Device>,
    /// `None` from a Kibiina that cannot say.
    #[serde(default)]
    pub copies: Option<Vec<copies::Place>>,
    #[serde(default)]
    pub restore_tested_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Device {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub me: bool,
    #[serde(default)]
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    NotInstalled,
    TooOld,
    Unreachable(String),
    Failed(String),
    NoCircle,
    Removed(Member),
    In(Member),
}

/// What the last look at each computer found.
#[derive(Default)]
pub struct Facts(Mutex<BTreeMap<String, (State, Instant)>>);

pub fn facts() -> &'static Facts {
    static FACTS: Facts = Facts(Mutex::new(BTreeMap::new()));
    &FACTS
}

impl Facts {
    fn fresh(&self) -> MutexGuard<'_, BTreeMap<String, (State, Instant)>> {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        map.retain(|_, (_, at)| at.elapsed() < FACTS_TTL);
        map
    }

    pub fn keep(&self, host: &str, state: State) {
        self.fresh()
            .insert(host.to_string(), (state, Instant::now()));
    }

    pub fn of(&self, host: &str) -> Option<State> {
        self.fresh().get(host).map(|(s, _)| s.clone())
    }

    /// Every computer seen in a circle, by name.
    fn members(&self) -> Vec<(String, Member)> {
        self.fresh()
            .iter()
            .filter_map(|(h, (s, _))| match s {
                State::In(m) => Some((h.clone(), m.clone())),
                _ => None,
            })
            .collect()
    }
}

/// What the tool asks of a computer. `Host` is the real one; a test supplies its own.
pub trait Link {
    fn name(&self) -> &str;
    /// Runs `argv`. `walled` keeps HQ and the owner's logins out of the command's reach.
    fn run(
        &self,
        argv: &[String],
        timeout_secs: u64,
        walled: bool,
    ) -> Result<ExecOutcome, AgentHostError>;
}

impl Link for Host {
    fn name(&self) -> &str {
        (**self).name()
    }
    fn run(
        &self,
        argv: &[String],
        timeout_secs: u64,
        walled: bool,
    ) -> Result<ExecOutcome, AgentHostError> {
        (**self).exec(&ExecAsk {
            argv: argv.to_vec(),
            // Every path kibiina needs is under the home folder; the folder it starts in is not used.
            cwd: "/".into(),
            timeout_secs: Some(timeout_secs),
            wall: walled.then_some(ExecWall::Closed),
        })
    }
}

fn argv(words: &[&str]) -> Vec<String> {
    std::iter::once("kibiina")
        .chain(words.iter().copied())
        .map(str::to_string)
        .collect()
}

/// The first line a failed command said, without the program's name in front.
fn said(out: &ExecOutcome) -> String {
    if out.timed_out {
        return "it took too long and was stopped".into();
    }
    let line = out.stderr.lines().find(|l| !l.trim().is_empty());
    let line = line.unwrap_or("it failed and said nothing");
    line.trim_start_matches("kibiina: ")
        .chars()
        .take(200)
        .collect()
}

fn ran(link: &dyn Link, args: &[String], timeout: u64) -> Result<ExecOutcome> {
    let out = link
        .run(args, timeout, false)
        .map_err(|e| anyhow!("{}", brief(&e)))?;
    if out.exit_code != Some(0) {
        bail!(
            "`kibiina {}` did not work on {}: {}",
            args.get(1).map_or("", String::as_str),
            link.name(),
            said(&out)
        );
    }
    Ok(out)
}

fn brief(e: &AgentHostError) -> String {
    match e {
        AgentHostError::Unreachable { host, detail } => format!("{host} did not answer: {detail}"),
        AgentHostError::Api { code, message } => format!("{code}: {message}"),
    }
}

#[derive(Deserialize)]
struct StatusLine {
    v: u64,
    circle: bool,
}

/// The one JSON line in what a command printed: notes may come before it.
fn json_line(stdout: &str) -> Option<&str> {
    stdout.lines().rev().find(|l| l.starts_with('{'))
}

fn read_status(stdout: &str) -> Option<State> {
    let line = json_line(stdout)?;
    let head: StatusLine = serde_json::from_str(line).ok()?;
    if head.v != 1 {
        return None;
    }
    if !head.circle {
        return Some(State::NoCircle);
    }
    let member: Member = serde_json::from_str(line).ok()?;
    let gone = member.devices.iter().any(|d| d.me && d.removed);
    Some(if gone {
        State::Removed(member)
    } else {
        State::In(member)
    })
}

/// What one computer says about itself now.
pub fn state_of(link: &dyn Link) -> State {
    let ask = |words: &[&str]| link.run(&argv(words), QUICK, true);
    let mut asked = ask(&["status", "--json", "--probe"]);
    // A build from before `--probe` still says whether it is in a circle.
    if asked
        .as_ref()
        .is_ok_and(|o| o.exit_code != Some(0) && o.stderr.contains("unknown option --probe"))
    {
        asked = ask(&["status", "--json"]);
    }
    let out = match asked {
        Ok(out) => out,
        Err(AgentHostError::Api { code, .. }) if code == "program_missing" => {
            return State::NotInstalled;
        }
        Err(e) => return State::Unreachable(brief(&e)),
    };
    if out.exit_code != Some(0) {
        if out.stderr.contains("unknown option --json") {
            return State::TooOld;
        }
        return State::Failed(said(&out));
    }
    read_status(&out.stdout).unwrap_or(State::TooOld)
}

fn short(id: &str) -> String {
    id.chars().take(8).collect()
}

fn state_json(host: &str, state: &State) -> Value {
    let (word, more) = match state {
        State::NotInstalled => (
            "kibiina_not_installed",
            json!({ "next": "Install Kibiina there first. It has no published release yet, so it is built from source (Rust and a C compiler)." }),
        ),
        State::TooOld => (
            "kibiina_too_old",
            json!({ "next": "Update Kibiina there: this build cannot answer HQ." }),
        ),
        State::Unreachable(why) => ("unreachable", json!({ "why": why })),
        State::Failed(why) => ("failed", json!({ "why": why })),
        State::NoCircle => ("not_in_a_circle", json!({})),
        State::Removed(m) => (
            "removed_from_its_circle",
            json!({ "circle": m.circle_name, "circle_id": short(&m.circle_id) }),
        ),
        State::In(m) => (
            "in_a_circle",
            json!({
                "circle": m.circle_name,
                "circle_id": short(&m.circle_id),
                "role": m.role,
                "syncs_through": m.road,
                "copy": copies::report(
                    host,
                    &m.road,
                    m.copies.as_deref(),
                    m.restore_tested_ms,
                    now_ms(),
                ),
                "devices": m.devices.iter().filter(|d| !d.removed)
                    .map(|d| json!({ "name": d.name, "role": d.role }))
                    .collect::<Vec<_>>(),
            }),
        ),
    };
    let mut out = json!({ "host": host, "state": word });
    if let (Some(out), Some(more)) = (out.as_object_mut(), more.as_object()) {
        out.extend(more.clone());
    }
    out
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Looks at each computer, keeps what it found, and says what can be done next.
pub fn look(links: &[&dyn Link], facts: &Facts) -> Value {
    let found: Vec<Value> = links
        .iter()
        .map(|l| {
            let state = state_of(*l);
            facts.keep(l.name(), state.clone());
            state_json(l.name(), &state)
        })
        .collect();
    let next = if facts.members().is_empty() {
        "No computer looked at is in a circle. To start one, call create with the host that should be its first admin (look at every computer that may already have one first). The owner approves it on a card."
    } else {
        "To let a computer in, call add with host set to one that is not_in_a_circle. The owner approves it on a card."
    };
    json!({ "computers": found, "next": next })
}

fn not_looked(host: &str) -> Refusal {
    Refusal(format!(
        "HQ has not looked at {host} lately, so there is nothing to show the owner. Call kibiina_circle with action look first."
    ))
}

/// Why `host` cannot take a new circle or join one, or `Ok`.
fn free(host: &str, facts: &Facts) -> Result<(), Refusal> {
    match facts.of(host) {
        None => Err(not_looked(host)),
        Some(State::NoCircle) => Ok(()),
        Some(State::In(m)) => Err(Refusal(format!(
            "{host} is already in the circle \"{}\" as {}.",
            m.circle_name, m.role
        ))),
        Some(State::Removed(_)) => Err(Refusal(format!(
            "{host} was removed from a circle. Kibiina does not let the same home folder back in: the owner moves it aside on that computer first."
        ))),
        Some(State::NotInstalled) => Err(Refusal(format!(
            "Kibiina is not installed on {host}. Install it there first."
        ))),
        Some(State::TooOld) => Err(Refusal(format!(
            "The Kibiina on {host} is too old for this. Update it first."
        ))),
        Some(State::Unreachable(why) | State::Failed(why)) => Err(Refusal(format!(
            "HQ could not read {host} ({why}). Look again."
        ))),
    }
}

/// The computer that lets a new one in: the one named, or the only admin HQ saw.
fn admin_for(args: &Value, facts: &Facts) -> Result<(String, Member), Refusal> {
    let via = word(args, "via");
    let mut admins: Vec<(String, Member)> = facts
        .members()
        .into_iter()
        .filter(|(h, m)| m.role == "admin" && (via.is_empty() || *h == via))
        .collect();
    let one_circle = admins
        .iter()
        .all(|(_, m)| Some(&m.circle_id) == admins.first().map(|(_, f)| &f.circle_id));
    if !one_circle {
        return Err(Refusal(
            "HQ sees admins of more than one circle. Name the one to use with via.".into(),
        ));
    }
    if admins.is_empty() {
        return Err(Refusal(if via.is_empty() {
            "HQ has seen no computer that is a circle's admin. Look at the one that started the circle, or start a circle with create.".into()
        } else {
            format!("HQ has not seen that {via} is a circle's admin. Look at it first.")
        }));
    }
    Ok(admins.remove(0))
}

fn role_words(role: &str) -> &'static str {
    match role {
        "admin" => "It can also add and remove computers.",
        "reader" => "It can read and cannot write.",
        "contributor" => "It can add new records and cannot change the circle.",
        _ => "It can read and write records.",
    }
}

fn road_words(host: &str, circle: &Member) -> String {
    let places = circle.copies.as_deref().unwrap_or_default();
    let silent = places
        .iter()
        .any(|p| p.route == "hub" && p.copying() == copies::Copying::Unreachable);
    match circle.road.as_str() {
        "hub" if silent => format!(
            "This circle copies itself through its keeper, which did not answer when HQ looked. {host} gets the keys now and nothing is copied to it until the keeper answers."
        ),
        "hub" => format!("{host} then copies the circle through its keeper."),
        "folder" => format!(
            "This circle copies itself through a shared folder. {host} gets the keys now and copies nothing until it is given that folder."
        ),
        _ => format!(
            "This circle has no keeper or shared folder yet. {host} gets the keys now and nothing is copied to it until there is one."
        ),
    }
}

/// The card's account of a change, from what the last look found. `Err` is a [`Refusal`]: the
/// owner is not asked. `None` for a look.
pub fn card_text(args: &Value) -> Result<Option<String>> {
    card_text_from(args, facts())
}

pub(crate) fn card_text_from(args: &Value, facts: &Facts) -> Result<Option<String>> {
    if !changes_circle(args) {
        return Ok(None);
    }
    if let Some(why) = refusal(args) {
        return Err(Refusal(why).into());
    }
    let host = word(args, "host");
    free(&host, facts)?;
    if arg_str(args, "action") == "create" {
        if let Some((other, m)) = facts.members().first() {
            return Err(Refusal(format!(
                "{other} is already in the circle \"{}\". Use add to let {host} into it.",
                m.circle_name
            ))
            .into());
        }
        let name = circle_name_of(args);
        return Ok(Some(format!(
            "This starts a new Kibiina circle called \"{name}\" on {host}, and {host} becomes its admin.\n\n\
             Kibiina makes eight words that open everything the circle will ever hold. HQ shows them to you \
             once, on your own screen. They are kept in memory for 30 minutes at most, never saved and never \
             shown to any model. Write them on paper: without them, losing your devices loses the data."
        )));
    }
    let (via, circle) = admin_for(args, facts)?;
    let role = role_of(args);
    Ok(Some(format!(
        "This adds {host} to your Kibiina circle \"{}\" ({}) as {role}. {via} lets it in. {}\n\n\
         From then on {host} can read everything in the circle, including what is added later, until you \
         remove it. Removing it stops new records reaching it and cannot take back what it has read.\n\n{}",
        circle.circle_name,
        short(&circle.circle_id),
        role_words(&role),
        road_words(&host, &circle),
    )))
}

/// The card's headline facts from the arguments alone. `None` for a look.
pub fn describe(args: &Value) -> Option<String> {
    let host = word(args, "host");
    match arg_str(args, "action").as_str() {
        "create" => Some(format!("Start a Kibiina circle on {host}.")),
        "add" => Some(format!("Add {host} to your Kibiina circle.")),
        _ => None,
    }
}

#[derive(Deserialize)]
struct Made {
    circle_id: String,
    circle_name: String,
    words: Vec<String>,
}

/// Starts a circle on `link` after the owner approved it, and puts its words where only the
/// owner can read them.
pub fn create(link: &dyn Link, args: &Value, facts: &Facts, store: &words::Words) -> Result<Value> {
    owner_attestation::require(args)?;
    card_text_from(args, facts)?;
    let host = link.name().to_string();
    if state_of(link) != State::NoCircle {
        bail!("{host} is not as it was when HQ looked. Nothing was changed: look again.");
    }
    let name = circle_name_of(args);
    let mut out = ran(
        link,
        &argv(&["init", &name, "--json", "--label", &host]),
        QUICK,
    )?;
    let made = json_line(&out.stdout).and_then(|l| serde_json::from_str::<Made>(l).ok());
    out.stdout.zeroize();
    let Some(made) = made.filter(|m| m.words.len() == WORDS) else {
        // Nothing of what it printed may be repeated here: the words may be in it.
        bail!(
            "The circle was started on {host}, but HQ could not read its words. Ask the owner to run `kibiina new-words` in a terminal there, which shows a new set."
        );
    };
    store.hold(&made.circle_name, &host, made.words);
    facts.keep(&host, state_of(link));
    Ok(json!({
        "created": made.circle_name,
        "circle_id": short(&made.circle_id),
        "admin": host,
        "tell_the_owner": "Your circle is made. Its eight words are waiting on your screen: open HQ, tap Show the words above the chat box or in Needs you, and write them on paper. HQ forgets them after 30 minutes.",
    }))
}

/// The line of a command's output that starts with `prefix`.
fn printed<'a>(stdout: &'a str, prefix: &str) -> Option<&'a str> {
    stdout
        .lines()
        .map(str::trim)
        .find(|l| l.starts_with(prefix))
}

/// A code as words the host will take.
fn pieces(code: &str) -> impl Iterator<Item = &str> {
    // Codes are ASCII, so any cut is a whole character.
    code.as_bytes()
        .chunks(CODE_PIECE)
        .filter_map(|c| std::str::from_utf8(c).ok())
}

/// Lets `new` into the circle through `admin`, after the owner approved it.
pub fn add(new: &dyn Link, admin: &dyn Link, args: &Value, facts: &Facts) -> Result<Value> {
    owner_attestation::require(args)?;
    card_text_from(args, facts)?;
    let (_, circle) = admin_for(args, facts)?;
    let (host, via) = (new.name().to_string(), admin.name().to_string());
    match state_of(admin) {
        State::In(m) if m.role == "admin" && m.circle_id == circle.circle_id => {}
        _ => bail!("{via} is not as it was when HQ looked. Nothing was changed: look again."),
    }
    if state_of(new) != State::NoCircle {
        bail!("{host} is not as it was when HQ looked. Nothing was changed: look again.");
    }

    let asked = ran(new, &argv(&["request", "--label", &host]), QUICK)?;
    let request = printed(&asked.stdout, "kib1-req-")
        .ok_or_else(|| anyhow!("{host} did not print a request code"))?;
    let role = role_of(args);
    let mut invite = argv(&["invite"]);
    invite.extend(pieces(request).map(str::to_string));
    invite.extend(["--role", &role, "--yes", "--with-link"].map(str::to_string));
    let invited = ran(admin, &invite, QUICK)?;
    let code = printed(&invited.stdout, "kib1-inv-")
        .ok_or_else(|| anyhow!("{via} did not print an invite"))?;
    // The hub's line, sealed to the new computer: HQ cannot open it.
    let sealed =
        printed(&invited.stdout, "kibiina-link: ").and_then(|l| l.strip_prefix("kibiina-link: "));
    let mut join = argv(&["join"]);
    join.extend(pieces(code).map(str::to_string));
    if let Some(sealed) = sealed {
        if sealed.len() > CODE_PIECE {
            bail!(
                "The keeper's line is too long to pass on. {host} is let in but has not joined: run add again after the keeper has a shorter address."
            );
        }
        join.extend(["--hub", sealed].map(str::to_string));
    }
    ran(new, &join, SLOW)?;

    // The admin sends the news first, then the new computer takes it.
    let mut not_synced = None;
    if circle.road == "hub" {
        for link in [admin, new] {
            if let Err(e) = ran(link, &argv(&["sync"]), SLOW) {
                not_synced = Some(e.to_string());
                break;
            }
        }
    }
    let now = state_of(new);
    facts.keep(&host, now.clone());
    if !matches!(&now, State::In(m) if m.circle_id == circle.circle_id) {
        bail!("{host} joined but does not say it is in the circle yet. Look again.");
    }
    let copied = match (&not_synced, circle.road.as_str()) {
        (None, "hub") => "It has the circle's records.".to_string(),
        (Some(why), _) => {
            format!("The first copy did not finish ({why}); `kibiina sync` there finishes it.")
        }
        (None, _) => road_words(&host, &circle),
    };
    Ok(json!({
        "added": host,
        "circle": circle.circle_name,
        "role": role,
        "let_in_by": via,
        "tell_the_owner": format!("{host} is in your circle \"{}\". {copied}", circle.circle_name),
    }))
}

async fn one_host(name: String) -> Result<Host> {
    blocking(move || crate::agent_host::host(Some(&name))).await?
}

#[derive(Default)]
pub struct KibiinaCircleTool;

impl KibiinaCircleTool {
    pub fn new() -> Self {
        Self
    }
}

#[async_trait]
impl HqTool for KibiinaCircleTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "The owner's Kibiina circle (encrypted data kept on their own devices). `look` (no approval) says which computers have Kibiina, are in the circle, and what is known about their copies: say a copy is safe only when `copy.summary` says it was read back. `create` starts a circle on a computer; its recovery words go only to the owner's screen. `add` lets another computer in. The owner approves create and add on a card."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["look", "create", "add"], "default": "look" },
                "host": { "type": "string", "description": "The computer, as host_overview names it. create, add" },
                "hosts": { "type": "array", "items": { "type": "string" }, "description": "look: only these (default all)" },
                "name": { "type": "string", "description": "create: the circle's name (default home)" },
                "via": { "type": "string", "description": "add: the admin computer, if more than one" },
                "role": { "type": "string", "enum": ["writer", "contributor", "reader", "admin"] }
            }
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    async fn validate(&self, args: &Value) -> hq_core::types::ValidationResult {
        hq_core::types::ValidationResult::unless(refusal(args))
    }
    async fn cannot_run_now(&self, args: &Value) -> Option<String> {
        if !changes_circle(args) {
            return None;
        }
        crate::host_ready::blocked(&word(args, "host"), crate::host_ready::Needs::Unlocked).await
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if let Some(why) = refusal(&args) {
            bail!(why);
        }
        if !changes_circle(&args) {
            let named: Vec<String> = args
                .get("hosts")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect();
            return blocking(move || {
                let hosts = if named.is_empty() {
                    crate::agent_host::all_hosts()?
                } else {
                    named
                        .iter()
                        .map(|n| crate::agent_host::host(Some(n)))
                        .collect::<Result<Vec<_>>>()?
                };
                let links: Vec<&dyn Link> = hosts.iter().map(|h| h as &dyn Link).collect();
                Ok(look(&links, facts()))
            })
            .await?;
        }
        let new = one_host(word(&args, "host")).await?;
        if arg_str(&args, "action") == "create" {
            return blocking(move || create(&new, &args, facts(), words::words())).await?;
        }
        let (via, _) = admin_for(&args, facts())?;
        let admin = one_host(via).await?;
        blocking(move || add(&new, &admin, &args, facts())).await?
    }
}
