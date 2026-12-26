//! "Sign in" on a login in the Lockbox screen: HQ opens the site in the owner's Chrome, finds the
//! boxes and signs in. No model takes part.
//!
//! It is the same road a chat's sign-in takes. The call is a `browser` `act_batch` of `fill_secret`
//! steps, the owner sees the same card for it, the same signed yes opens it, the yes covers the
//! login for the same eight hours and the same computer checks the site before it types. Only the
//! one who asks differs: the owner, by pressing a button. The routes that call this are the
//! owner's alone (`hq-web/src/lockbox_sign_in_api.rs`); no tool, helper or connected app can
//! (`hq-web/tests/lockbox_stays_with_the_owner.rs`).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use hq_db::Database;
use hq_host::browser_policy;
use hq_lockbox::Meta;
use hq_tool_api::registry::HqTool as _;
use serde::Serialize;
use serde_json::{Value, json};
use url::Url;

use super::{
    BrowserTool, MARKER_ARG, PINNED_ORIGIN_ARG, SESSION_ARG, Signing, clip, from_lockbox,
    host_error, sign_in,
};
use crate::agent_host::{AgentHostError, Host, blocking};
use crate::lockbox::{door, logins};

/// The chat a sign-in from this button is signed as. No real chat has this id.
const SESSION: &str = "web:lockbox";
/// How long the card waits for the owner.
const CARD_LIVES: Duration = Duration::from_secs(5 * 60);
const POLL: Duration = Duration::from_millis(if cfg!(test) { 10 } else { 700 });
/// How long a finished run can still be asked about.
const KEPT: Duration = Duration::from_secs(15 * 60);
/// Sign-ins waiting for a yes at once.
const MAX_WAITING: usize = 3;
/// How long the password box of a two-page sign-in is waited for.
const NEXT_PAGE: Duration = Duration::from_secs(8);
/// Open tabs of a site that are looked at for sign-in boxes.
const MAX_TABS: usize = 5;

/// Where the owner said to sign in, when HQ had to ask.
#[derive(Debug, Clone, Default)]
pub struct Place {
    pub computer: Option<String>,
    pub profile: Option<String>,
}

/// One browser the owner can pick.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub computer: String,
    pub profile: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum State {
    /// The card waits for the owner.
    Waiting {
        card: String,
        title: String,
        text: String,
    },
    SigningIn,
    /// The login was typed. `message` says what is left for the owner, if anything.
    Done {
        message: String,
    },
    Declined,
    Expired,
    Failed {
        message: String,
    },
    /// More than one browser could be meant: press again with one of these.
    Choose {
        choices: Vec<Choice>,
    },
}

impl State {
    fn over(&self) -> bool {
        !matches!(self, Self::Waiting { .. } | Self::SigningIn)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Run {
    pub id: String,
    #[serde(flatten)]
    pub state: State,
}

struct Held {
    login: String,
    state: State,
    at: Instant,
}

static RUNS: LazyLock<Mutex<HashMap<String, Held>>> = LazyLock::new(Mutex::default);

fn runs() -> MutexGuard<'static, HashMap<String, Held>> {
    let mut runs = RUNS.lock().unwrap_or_else(|e| e.into_inner());
    runs.retain(|_, held| held.at.elapsed() < KEPT);
    runs
}

fn set(id: &str, state: State) {
    if let Some(held) = runs().get_mut(id) {
        held.state = state;
        held.at = Instant::now();
    }
}

/// Where a sign-in stands.
pub fn status(id: &str) -> Option<Run> {
    runs().get(id).map(|held| Run {
        id: id.to_string(),
        state: held.state.clone(),
    })
}

/// The run of `login` still going, so a second press does not put a second card up.
fn going(login: &str) -> Option<Run> {
    runs()
        .iter()
        .find(|(_, h)| h.login == login && !h.state.over())
        .map(|(id, h)| Run {
            id: id.clone(),
            state: h.state.clone(),
        })
}

/// The call a sign-in makes, ready but for the owner's yes.
struct Plan {
    host: Host,
    args: Value,
    /// No password box yet: it is looked for again once the account name is in.
    two_pages: bool,
    submits: bool,
}

/// The owner pressed Sign in on the login `name`.
pub async fn begin(db: Database, name: String, place: Place) -> Result<Run> {
    if let Some(run) = going(&name) {
        return Ok(run);
    }
    let meta = usable(&name)?;
    let waiting = runs()
        .values()
        .filter(|h| matches!(h.state, State::Waiting { .. }))
        .count();
    if waiting >= MAX_WAITING {
        bail!("{MAX_WAITING} sign-ins already wait for your yes. Answer or dismiss those first.");
    }
    let id = uuid::Uuid::new_v4().to_string();
    let found = {
        let meta = meta.clone();
        blocking(move || pick(&meta, &place)).await??
    };
    let (host, profile, tabs) = match found {
        Picked::One(host, profile, tabs) => (host, profile, tabs),
        Picked::Choose(choices) => {
            return Ok(Run {
                id,
                state: State::Choose { choices },
            });
        }
    };
    let plan = {
        let meta = meta.clone();
        blocking(move || plan(host, &meta, profile, tabs)).await??
    };
    // One press at a time got this far: the second finds the first's run.
    if let Some(run) = going(&name) {
        return Ok(run);
    }
    // The same rule a chat is held to: a yes for this login today, or the switch that skips
    // asking, and otherwise a card.
    let asks = !from_lockbox::already_open(&plan.args) && !hq_tool_api::skip_permissions::on();
    let state = if asks {
        card(&db, &id, &meta, &plan)?
    } else {
        State::SigningIn
    };
    runs().insert(
        id.clone(),
        Held {
            login: name,
            state: state.clone(),
            at: Instant::now(),
        },
    );
    let run = Run {
        id: id.clone(),
        state,
    };
    tokio::spawn(async move {
        let end = match finish(&db, &id, plan, asks).await {
            Ok(end) => end,
            Err(e) => State::Failed {
                message: e.to_string(),
            },
        };
        set(&id, end);
    });
    Ok(run)
}

fn usable(name: &str) -> Result<Meta> {
    let meta = logins::find(name)
        .with_context(|| format!("there is no website login named {name:?} in the Lockbox"))?;
    if let Some(why) = hq_lockbox::installed()?.trouble() {
        bail!(why);
    }
    if !meta.on {
        bail!(hq_lockbox::LockboxError::Off(meta.name).to_string());
    }
    Ok(meta)
}

fn card_key(id: &str) -> String {
    format!("sign-in\u{1f}{id}")
}

fn card(db: &Database, id: &str, meta: &Meta, plan: &Plan) -> Result<State> {
    let host = plan.args["sign_in"]["site"]
        .as_str()
        .and_then(|s| Url::parse(s).ok())
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default();
    let title = format!("Sign in to {host} with {}?", door::shown(&meta.label));
    let text = format!(
        "{}\nYou pressed Sign in on this login in the Lockbox. If you did not, dismiss this.",
        sign_in::describe(&plan.args).context("this is not a sign-in")?
    );
    let card = door::chrome::file(db, &card_key(id), &title, &text, CARD_LIVES)?;
    Ok(State::Waiting { card, title, text })
}

/// Waits for the owner's yes when a card went up, then signs in.
async fn finish(db: &Database, id: &str, plan: Plan, asks: bool) -> Result<State> {
    if asks {
        let until = Instant::now() + CARD_LIVES;
        loop {
            match door::chrome::answer(db, &card_key(id))? {
                Some(door::Answer::Yes) => break,
                Some(door::Answer::No) => return Ok(State::Declined),
                Some(door::Answer::Waiting) if Instant::now() < until => {
                    tokio::time::sleep(POLL).await;
                }
                _ => return Ok(State::Expired),
            }
        }
        door::chrome::spend(db, &card_key(id))?;
        set(id, State::SigningIn);
    }
    sign(plan).await
}

/// Runs the call the owner said yes to, through the `browser` tool itself.
async fn run(mut args: Value) -> Result<Value> {
    args[MARKER_ARG] = json!(hq_core::approval_key::args_digest(&args));
    let out = BrowserTool::new().execute(args).await?;
    if out["ok"] != json!(true) {
        let why = out["error"]["message"]
            .as_str()
            .or_else(|| {
                out["steps"]
                    .as_array()?
                    .iter()
                    .find_map(|s| s["message"].as_str())
            })
            .unwrap_or("the page did not take the login");
        bail!("{}", clip(why, 300));
    }
    Ok(out)
}

async fn sign(plan: Plan) -> Result<State> {
    let Plan {
        host,
        args,
        two_pages,
        submits,
    } = plan;
    let pressed = "HQ typed the login and pressed the button. See the tab in Chrome.";
    let typed = "HQ typed the login. Press the sign-in button in Chrome.";
    run(args.clone()).await?;
    if !two_pages {
        let message = if submits { pressed } else { typed };
        return Ok(State::Done {
            message: message.into(),
        });
    }
    let by_hand = State::Done {
        message: "HQ typed the account name. Finish signing in in Chrome.".into(),
    };
    if !submits {
        return Ok(by_hand);
    }
    let name = args["steps"][0]["secret"]["name"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let meta = usable(&name)?;
    let profile = args["profile"].as_str().unwrap_or_default().to_string();
    let tab = args["tab_id"].as_i64().unwrap_or_default();
    let until = Instant::now() + NEXT_PAGE;
    loop {
        tokio::time::sleep(Duration::from_millis(1000)).await;
        let (host, meta, profile) = (host.clone(), meta.clone(), profile.clone());
        let next = blocking(move || second_page(host, &meta, profile, tab)).await?;
        match next {
            Ok(Some(second)) => {
                run(second.args).await?;
                let message = if second.submits { pressed } else { typed };
                return Ok(State::Done {
                    message: message.into(),
                });
            }
            Ok(None) | Err(_) if Instant::now() < until => {}
            Ok(None) | Err(_) => return Ok(by_hand),
        }
    }
}

enum Picked {
    One(Host, String, Vec<i64>),
    Choose(Vec<Choice>),
}

struct Browser {
    host: Host,
    choice: Choice,
    /// Tabs already on one of the login's sites, the ones in front first.
    tabs: Vec<i64>,
}

fn ask(host: &Host, method: &str, params: &Value) -> Result<Value> {
    host.browser(method, params)
        .map_err(|e| host_error(host, &e))
}

fn on_site(meta: &Meta, url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| meta.allows(&u))
}

/// The tabs of `listed` to look at: on the login's sites and not a helper's, the ones in front
/// first.
fn tabs_for(meta: &Meta, listed: &Value) -> Vec<i64> {
    let mut mine: Vec<&Value> = listed["tabs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| {
            on_site(meta, t["url"].as_str().unwrap_or(""))
                && !t["group"].as_str().is_some_and(|g| g.starts_with("HQ "))
        })
        .collect();
    mine.sort_by_key(|t| t["active"] != json!(true));
    mine.iter()
        .filter_map(|t| t["id"].as_i64())
        .take(MAX_TABS)
        .collect()
}

/// Every Chrome profile HQ can reach, or why there is none.
fn browsers(meta: &Meta, place: &Place) -> Result<Vec<Browser>> {
    let mut found = Vec::new();
    let mut why = Vec::new();
    for host in crate::agent_host::all_hosts()? {
        let name = host.name().to_string();
        if place.computer.as_ref().is_some_and(|c| *c != name) {
            continue;
        }
        let profiles = match host.browser("browser.profiles", &json!({})) {
            Ok(p) => p,
            Err(AgentHostError::Unreachable { .. }) => continue,
            Err(e) => {
                why.push(format!("{name}: {}", host_error(&host, &e)));
                continue;
            }
        };
        for p in profiles["profiles"].as_array().into_iter().flatten() {
            let Some(profile) = p["profile"].as_str() else {
                continue;
            };
            if place.profile.as_ref().is_some_and(|w| w != profile) {
                continue;
            }
            let listed = ask(&host, "browser.tabs", &json!({ "profile": profile }))?;
            found.push(Browser {
                host: host.clone(),
                choice: Choice {
                    computer: name.clone(),
                    profile: profile.to_string(),
                    label: door::shown(p["label"].as_str().unwrap_or("Chrome")),
                },
                tabs: tabs_for(meta, &listed),
            });
        }
    }
    if found.is_empty() {
        if why.is_empty() {
            bail!(
                "No computer with Chrome is connected. Open Chrome, with the Agent HQ extension on, and press Sign in again."
            );
        }
        bail!("{}", why.join(" "));
    }
    Ok(found)
}

/// The one browser meant: the only one with the site open, or else the only one there is.
fn pick(meta: &Meta, place: &Place) -> Result<Picked> {
    let mut all = browsers(meta, place)?;
    if all.iter().any(|b| !b.tabs.is_empty()) {
        all.retain(|b| !b.tabs.is_empty());
    }
    if all.len() > 1 {
        return Ok(Picked::Choose(all.into_iter().map(|b| b.choice).collect()));
    }
    let one = all.remove(0);
    Ok(Picked::One(one.host, one.choice.profile, one.tabs))
}

#[derive(Default)]
struct Form {
    username: Option<String>,
    password: Option<String>,
    submit: Option<String>,
    sign_up: bool,
}

/// The sign-in boxes of `tab`, on the login's own sites only.
fn form_on(host: &Host, meta: &Meta, profile: &str, tab: i64) -> Result<Form> {
    let found = host
        .browser(
            "browser.login_form",
            &json!({ "profile": profile, "tab_id": tab, "allow": meta.origins }),
        )
        .map_err(|e| match &e {
            AgentHostError::Api { code, .. } if code == "unknown_op" => anyhow::anyhow!(
                "The Chrome extension on {} is older than this button. Run `hq chrome install` there, then try again.",
                host.name()
            ),
            _ => host_error(host, &e),
        })?;
    let word = |k: &str| found[k].as_str().map(str::to_string);
    Ok(Form {
        username: word("username"),
        password: word("password"),
        submit: word("submit"),
        sign_up: found["problem"] == json!("not_a_sign_in"),
    })
}

fn origin_of_tab(host: &Host, profile: &str, tab: i64) -> Result<String> {
    let listed = ask(host, "browser.tabs", &json!({ "profile": profile }))?;
    listed["tabs"]
        .as_array()
        .and_then(|tabs| tabs.iter().find(|t| t["id"].as_i64() == Some(tab)))
        .and_then(|t| browser_policy::origin_of(t["url"].as_str().unwrap_or("")))
        .context("that tab is gone, or is not on a web page")
}

/// The call that types `form`'s boxes and presses its button.
fn call_for(host: Host, meta: &Meta, profile: String, tab: i64, form: Form) -> Result<Plan> {
    let origin = origin_of_tab(&host, &profile, tab)?;
    if !on_site(meta, &origin) {
        bail!(
            "The page went to {origin}, which is not one of this login's sites. Nothing was typed."
        );
    }
    let fill = |r: &str, field: &str| json!({ "kind": "fill_secret", "ref": r, "secret": { "name": meta.name, "field": field } });
    let mut steps: Vec<Value> = Vec::new();
    steps.extend(form.username.as_deref().map(|r| fill(r, "username")));
    steps.extend(form.password.as_deref().map(|r| fill(r, "password")));
    steps.extend(
        form.submit
            .as_deref()
            .map(|r| json!({ "kind": "click", "ref": r })),
    );
    let mut args = json!({
        "action": "act_batch",
        "host": host.name(),
        "profile": profile,
        "tab_id": tab,
        "steps": steps,
    });
    args[PINNED_ORIGIN_ARG] = json!(origin);
    args[SESSION_ARG] = json!(SESSION);
    args[sign_in::CARD_ARG] = sign_in::card_facts(&host, &args, &profile, tab, &origin)?;
    Ok(Plan {
        two_pages: form.password.is_none(),
        submits: form.submit.is_some(),
        host,
        args,
    })
}

/// The first of `tabs` with sign-in boxes. When none has them, the first tab and what it showed.
fn with_boxes(host: &Host, meta: &Meta, profile: &str, tabs: &[i64]) -> Result<(i64, Form)> {
    let mut without: Option<(i64, Form)> = None;
    let mut failed = None;
    for &tab in tabs {
        match form_on(host, meta, profile, tab) {
            Ok(form) if form.username.is_some() || form.password.is_some() => {
                return Ok((tab, form));
            }
            Ok(form) if without.is_none() => without = Some((tab, form)),
            Ok(_) => {}
            Err(e) => failed = Some(e),
        }
    }
    match (without, failed) {
        (Some(found), _) => Ok(found),
        (None, Some(e)) => Err(e),
        (None, None) => bail!("the tab did not open"),
    }
}

/// Finds or opens the site in the chosen browser and reads what to type where. Nothing is typed.
fn plan(host: Host, meta: &Meta, profile: String, mut tabs: Vec<i64>) -> Result<Plan> {
    // Before anything is opened or asked: a computer HQ cannot sign for gets no card.
    Signing::for_host(host.name())?;
    let site = meta.origins.first().context("this login names no site")?;
    if tabs.is_empty() {
        tabs.extend(
            ask(
                &host,
                "browser.open",
                &json!({ "profile": profile, "url": site }),
            )?["tab_id"]
                .as_i64(),
        );
    }
    let (tab, form) = with_boxes(&host, meta, &profile, &tabs)?;
    ask(
        &host,
        "browser.focus",
        &json!({ "profile": profile, "tab_id": tab }),
    )?;
    if form.sign_up {
        bail!(
            "That page is for a new account or a password change, not for signing in. Open the sign-in page in Chrome and press Sign in again."
        );
    }
    if form.username.is_none() && form.password.is_none() {
        bail!(
            "HQ found no sign-in boxes on that page. If you are not signed in already, go to the sign-in page in Chrome and press Sign in again."
        );
    }
    call_for(host, meta, profile, tab, form)
}

/// The password page of a two-page sign-in, once it is there.
fn second_page(host: Host, meta: &Meta, profile: String, tab: i64) -> Result<Option<Plan>> {
    let form = form_on(&host, meta, &profile, tab)?;
    if form.password.is_none() {
        return Ok(None);
    }
    // The account name went in on the page before: only the password and the button are left.
    let form = Form {
        username: None,
        ..form
    };
    call_for(host, meta, profile, tab, form).map(Some)
}

#[cfg(test)]
mod tests;
