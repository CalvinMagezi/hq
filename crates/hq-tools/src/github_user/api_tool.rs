//! `github`: HQ itself does the owner's work on GitHub, on any machine, phone included, with the
//! connection in the Lockbox (`account`). The model writes the API call; the pass goes on here and
//! never into a reply.
//!
//! What runs without a card (`care`): looking, and saving that stays the owner's: an issue, a
//! comment, a pull request or a re-run in a private repository nobody else is in, and a new private
//! repository. Everything else asks, such as merging, deleting, releases, settings, anything in a
//! public or shared repository, and every GraphQL change.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use async_trait::async_trait;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hq_core::types::ValidationResult;
use hq_lockbox::{Access, Lockbox, Meta};
use reqwest::Method;
use serde_json::{Map, Value, json};
use url::Url;

use super::account;
use super::http::{API_HOST_URL, pinned_client, read_capped};
use crate::lockbox::door::{self, Door};
use crate::owner_attestation;
use hq_tool_api::registry::HqTool;

pub const TOOL: &str = "github";

const TIMEOUT: Duration = Duration::from_secs(60);
const MAX_PATH: usize = 1_000;
const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_REPLY_BYTES: usize = 8 * 1024 * 1024;
/// Every reply stays in the chat and is paid for again on each later step, so it is kept short.
const MAX_REPLY_CHARS: usize = 30_000;
const MAX_DIFF_CHARS: usize = 60_000;
const CARD_CHARS: usize = 3_000;
const NOT_CONNECTED: &str = "GitHub is not connected. The owner does it once in Settings, Lockbox, \
    \"GitHub\".";
const SHARED: &str = "others can see it, so the owner is asked first: call again with \
    `shared_place: true`";
/// Parts of GitHub's answers that only repeat where something is.
const NOISE: &[&str] = &[
    "node_id",
    "_links",
    "gravatar_id",
    "performed_via_github_app",
];
/// Keys under which a whole repository sits inside something else.
const NESTED_REPOS: &[&str] = &[
    "repo",
    "repository",
    "head_repository",
    "base_repository",
    "source",
    "parent",
];

/// One call, checked.
#[derive(Debug)]
pub(crate) struct Call {
    method: Method,
    /// The API path, without a leading slash and without the query.
    path: String,
    query: String,
    body: Option<Value>,
    graphql: Option<String>,
    diff: bool,
    shared_place: bool,
}

/// What a call needs from the owner.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Care {
    /// Changes nothing.
    Look,
    /// Saves something only the owner sees. In a repository, HQ first looks that nobody else is.
    Save(Option<String>),
    Ask,
}

impl Call {
    pub(crate) fn parse(args: &Value) -> Result<Self> {
        let text = |k: &str| args.get(k).and_then(Value::as_str).map(str::trim);
        let graphql = text("query").filter(|q| !q.is_empty()).map(str::to_string);
        let body = args.get("body").filter(|b| !b.is_null()).cloned();
        if body.as_ref().is_some_and(|b| !b.is_object()) {
            bail!("`body` is an object");
        }
        let size = body.as_ref().map_or(0, |b| b.to_string().len())
            + graphql.as_ref().map_or(0, String::len);
        if size > MAX_BODY_BYTES {
            bail!("the body is larger than {MAX_BODY_BYTES} bytes");
        }
        let shared_place = args
            .get("shared_place")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(document) = graphql {
            let variables = args.get("variables").filter(|v| !v.is_null()).cloned();
            let mut sent = json!({ "query": document });
            if let Some(variables) = variables {
                sent["variables"] = variables;
            }
            return Ok(Self {
                method: Method::POST,
                path: "graphql".into(),
                query: String::new(),
                body: Some(sent),
                graphql: Some(document),
                diff: false,
                shared_place,
            });
        }
        let method = match text("method")
            .unwrap_or("GET")
            .to_ascii_uppercase()
            .as_str()
        {
            "" | "GET" => Method::GET,
            "HEAD" => Method::HEAD,
            "POST" => Method::POST,
            "PUT" => Method::PUT,
            "PATCH" => Method::PATCH,
            "DELETE" => Method::DELETE,
            other => bail!("`method` is GET, POST, PUT, PATCH or DELETE, not {other}"),
        };
        let given = text("path").unwrap_or("").trim_start_matches('/');
        if given.is_empty() {
            bail!("give a `path` such as repos/owner/name/pulls, or a GraphQL `query`");
        }
        let (path, query) = given.split_once('?').unwrap_or((given, ""));
        let path = path.trim_end_matches('/');
        // No escapes and no dots that climb: the path the owner's rules read is the one GitHub gets.
        let plain = path.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.-+=,:@~".contains(c))
        });
        if !plain || given.len() > MAX_PATH || query.contains(['#', '\\']) {
            bail!("`path` is an API path such as repos/owner/name/pulls?state=open");
        }
        if path == "graphql" {
            bail!("send GraphQL as `query`, with `variables`");
        }
        Ok(Self {
            method,
            path: path.to_string(),
            query: query.to_string(),
            body,
            graphql: None,
            diff: args.get("diff").and_then(Value::as_bool).unwrap_or(false),
            shared_place,
        })
    }

    fn reads(&self) -> bool {
        match &self.graphql {
            Some(document) => crate::lockbox::graphql_only_reads(document),
            None => self.method == Method::GET || self.method == Method::HEAD,
        }
    }

    fn body_text(&self, key: &str) -> &str {
        self.body
            .as_ref()
            .and_then(|b| b.get(key))
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    /// `owner` and `name` of a `repos/...` path, with what follows.
    fn repo(&self) -> Option<(&str, &str, Vec<&str>)> {
        let mut parts = self.path.split('/');
        if parts.next()? != "repos" {
            return None;
        }
        let (owner, name) = (parts.next()?, parts.next()?);
        Some((owner, name, parts.collect()))
    }

    /// What the call needs, for the account `login`. The list is of what does not ask: a path
    /// nobody has thought about here asks.
    pub(crate) fn care(&self, login: &str) -> Care {
        if self.reads() {
            return Care::Look;
        }
        if self.shared_place || self.graphql.is_some() {
            return Care::Ask;
        }
        let post = self.method == Method::POST;
        if post && self.path == "user/repos" {
            let private = self
                .body
                .as_ref()
                .is_some_and(|b| b.get("private") == Some(&Value::Bool(true)));
            return if private { Care::Save(None) } else { Care::Ask };
        }
        let Some((owner, name, rest)) = self.repo() else {
            return Care::Ask;
        };
        if login.is_empty() || !owner.eq_ignore_ascii_case(login) {
            return Care::Ask;
        }
        let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        let patch = self.method == Method::PATCH;
        let saves = match rest.as_slice() {
            ["issues"] | ["pulls"] | ["labels"] => post,
            ["issues", n] | ["pulls", n] => patch && number(n),
            ["issues", "comments", id] => patch && number(id),
            ["issues", n, "comments"] | ["pulls", n, "comments"] => post && number(n),
            ["issues", n, "labels"] => (post || self.method == Method::PUT) && number(n),
            ["pulls", n, "comments", id, "replies"] => post && number(n) && number(id),
            // An approval can let a change into a protected branch, so only a comment review.
            ["pulls", n, "reviews"] => {
                post && number(n) && matches!(self.body_text("event"), "" | "COMMENT")
            }
            ["actions", "runs", id, "rerun-failed-jobs"] => post && number(id),
            ["actions", "jobs", id, "rerun"] => post && number(id),
            _ => false,
        };
        match saves {
            true => Care::Save(Some(format!("{owner}/{name}"))),
            false => Care::Ask,
        }
    }

    fn deletes(&self) -> bool {
        match &self.graphql {
            Some(document) => !self.reads() && document.to_ascii_lowercase().contains("delete"),
            None => self.method == Method::DELETE,
        }
    }

    /// Whether a change shows up for somebody else, or makes something public.
    fn reaches_people(&self, login: &str) -> bool {
        if self.reads() {
            return false;
        }
        if self.graphql.is_some() {
            return true;
        }
        let public = self.body.as_ref().is_some_and(|b| {
            b.get("private") == Some(&Value::Bool(false))
                || self.body_text("visibility") == "public"
        });
        let theirs = self
            .repo()
            .is_some_and(|(owner, ..)| !owner.eq_ignore_ascii_case(login));
        let invites = ["collaborators", "invitations", "forks", "transfer"]
            .iter()
            .any(|w| self.path.split('/').any(|p| p == *w));
        public || theirs || invites
    }

    /// The line of the Lockbox's record: what was called, never what was sent.
    fn in_record(&self) -> String {
        match &self.graphql {
            Some(_) if self.reads() => "GraphQL query".into(),
            Some(_) => "GraphQL change".into(),
            None => format!("{} {}", self.method, self.path),
        }
    }

    fn url(&self, api: &str) -> Result<Url> {
        let mut url = Url::parse(&format!("{api}{}", self.path))?;
        if !self.query.is_empty() {
            url.set_query(Some(&self.query));
        }
        Ok(url)
    }
}

/// The login of the connection, for the rules that depend on whose repository it is. Empty when
/// there is none, and then nothing saves without a card.
fn connected_login() -> String {
    hq_lockbox::installed()
        .ok()
        .and_then(|b| account::item(&b))
        .map(|m| account::login(&m).to_string())
        .unwrap_or_default()
}

/// Whether the owner is asked first. A call that cannot be read counts as one to ask about.
pub fn needs_owner(args: &Value) -> bool {
    Call::parse(args).map_or(true, |c| c.care(&connected_login()) == Care::Ask)
}

/// Whether a call changes nothing.
pub fn only_looks(args: &Value) -> bool {
    Call::parse(args).is_ok_and(|c| c.reads())
}

/// [`Call::in_record`] for a call that was refused before it ran.
pub fn record_words(args: &Value) -> Option<String> {
    Some(Call::parse(args).ok()?.in_record())
}

/// What `skip_permissions` still holds. A call that does not parse never runs.
pub fn reaches_people(args: &Value) -> bool {
    Call::parse(args).is_ok_and(|c| c.reaches_people(&connected_login()))
}

pub fn deletes_for_good(args: &Value) -> bool {
    Call::parse(args).is_ok_and(|c| c.deletes())
}

/// The connection a call uses and how far it goes with it. `None` when there is none, or the call
/// cannot run.
pub(crate) fn wants(lockbox: &Lockbox, args: &Value) -> Option<(Meta, Access)> {
    let call = Call::parse(args).ok()?;
    let meta = account::item(lockbox)?;
    let access = match call.care(account::login(&meta)) {
        Care::Look => Access::Read,
        Care::Save(_) => Access::Change,
        Care::Ask => Access::Act,
    };
    Some((meta, access))
}

/// The headline of the card.
pub fn title(args: &Value) -> &'static str {
    let Ok(call) = Call::parse(args) else {
        return "Change something on GitHub";
    };
    let last = call.path.rsplit('/').next().unwrap_or_default();
    match (call.method.as_str(), last) {
        _ if call.deletes() => "Delete on GitHub",
        ("PUT", "merge") => "Merge a pull request",
        ("POST", "comments" | "replies" | "reviews") => "Post a comment on GitHub",
        ("POST", "issues") => "Open an issue on GitHub",
        ("POST", "pulls") => "Open a pull request",
        ("POST", "releases") => "Publish a release",
        ("POST", "dispatches") => "Start a workflow on GitHub",
        _ => "Change something on GitHub",
    }
}

/// What a call would do, for the approval card: the account, the call and everything it sends.
pub fn describe(args: &Value) -> Option<String> {
    let call = Call::parse(args).ok()?;
    let login = connected_login();
    let who = match login.is_empty() {
        true => "GitHub".to_string(),
        false => format!("GitHub, {login}"),
    };
    let query = match call.query.is_empty() {
        true => String::new(),
        false => format!("?{}", call.query),
    };
    let mut out = format!(
        "{who}: {}\n{} {}{query}",
        title(args),
        call.method,
        call.path
    );
    let shown = match (&call.graphql, &call.body) {
        (Some(document), Some(body)) => {
            let variables = body.get("variables").map(Value::to_string);
            format!("{document}\n{}", variables.unwrap_or_default())
        }
        (_, Some(body)) => {
            serde_json::to_string_pretty(&readable(body, &call.path)).unwrap_or_default()
        }
        _ => String::new(),
    };
    if !shown.is_empty() {
        let total = shown.chars().count();
        out.push_str("\n\n");
        out.extend(shown.chars().take(CARD_CHARS));
        if total > CARD_CHARS {
            let rest = total - CARD_CHARS;
            out.push_str(&format!("\n[{rest} more characters are not shown here]"));
        }
    }
    Some(out)
}

/// A file goes to GitHub as base64: the card shows what it says.
fn readable(body: &Value, path: &str) -> Value {
    let mut body = body.clone();
    if let Some(map) = body.as_object_mut() {
        let encoded = path.split('/').any(|p| p == "contents")
            || map.get("encoding").and_then(Value::as_str) == Some("base64");
        let text = map
            .get("content")
            .and_then(Value::as_str)
            .filter(|_| encoded)
            .and_then(|c| STANDARD.decode(c.replace(['\n', '\r'], "")).ok())
            .and_then(|bytes| String::from_utf8(bytes).ok());
        if let Some(text) = text {
            map.insert("content".into(), Value::String(text));
        }
    }
    body
}

/// Makes GitHub's answer short: it repeats every address and every person in full.
fn compact(value: &mut Value, key: &str) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|v| compact(v, "")),
        Value::Object(map) => {
            let person = map.contains_key("login")
                && map.contains_key("id")
                && matches!(
                    map.get("type").and_then(Value::as_str),
                    Some("User" | "Organization" | "Bot")
                )
                && !key.is_empty();
            if person && let Some(login) = map.remove("login") {
                *value = login;
                return;
            }
            if NESTED_REPOS.contains(&key)
                && let Some(name) = map.remove("full_name")
            {
                *value = name;
                return;
            }
            decode_content(map);
            let has_page = map.contains_key("html_url");
            map.retain(|k, v| {
                !(v.is_null()
                    || NOISE.contains(&k.as_str())
                    || (k.ends_with("_url") && k != "html_url")
                    || (k == "url" && has_page))
            });
            map.iter_mut().for_each(|(k, v)| compact(v, k));
        }
        _ => {}
    }
}

/// A file GitHub sends as base64 is shown as its text.
fn decode_content(map: &mut Map<String, Value>) {
    if map.get("encoding").and_then(Value::as_str) != Some("base64") {
        return;
    }
    let text = map
        .get("content")
        .and_then(Value::as_str)
        .and_then(|c| STANDARD.decode(c.replace(['\n', '\r'], "")).ok())
        .and_then(|bytes| String::from_utf8(bytes).ok());
    if let Some(text) = text {
        map.insert("content".into(), Value::String(text));
        map.remove("encoding");
    }
}

fn cut(text: &str, limit: usize) -> Value {
    let total = text.chars().count();
    if total <= limit {
        return json!({ "text": text });
    }
    json!({
        "text": text.chars().take(limit).collect::<String>(),
        "note": format!(
            "cut at {limit} of {total} characters; ask for a smaller `per_page`, one item, or a \
             narrower path"
        ),
    })
}

/// What the model reads of an answer.
fn shown(text: &str, token: &str, diff: bool) -> Value {
    if text.trim().is_empty() {
        return json!({ "done": true });
    }
    let text = text.replace(token, "[REDACTED]");
    match serde_json::from_str::<Value>(&text) {
        Ok(mut value) => {
            compact(&mut value, "");
            let short = value.to_string();
            match short.chars().count() <= MAX_REPLY_CHARS {
                true => value,
                false => cut(&short, MAX_REPLY_CHARS),
            }
        }
        Err(_) => cut(
            &text,
            if diff {
                MAX_DIFF_CHARS
            } else {
                MAX_REPLY_CHARS
            },
        ),
    }
}

/// GitHub's own words for a refusal, and what to do about the common ones.
fn refusal(status: u16, text: &str) -> anyhow::Error {
    let said: Value = serde_json::from_str(text).unwrap_or_default();
    let mut message = said
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("no reason given")
        .to_string();
    if let Some(errors) = said.get("errors").and_then(Value::as_array) {
        for error in errors.iter().take(5) {
            let one = error.get("message").and_then(Value::as_str);
            message.push_str(&format!(
                "; {}",
                one.map_or_else(|| error.to_string(), str::to_string)
            ));
        }
    }
    let hint = match status {
        404 => {
            " Either it does not exist, or HQ's App is not installed on that repository: the owner \
             adds it at github.com/settings/installations."
        }
        403 if message.contains("not accessible by integration") => {
            " HQ's App may not do this, or is not installed on that repository."
        }
        _ => "",
    };
    anyhow::anyhow!("GitHub refused ({status}): {message}.{hint}")
}

/// The owner's GitHub.
pub struct GithubTool {
    door: Door,
    api: String,
    lockbox: Option<Arc<Lockbox>>,
}

impl GithubTool {
    pub fn new(door: Door) -> Self {
        Self {
            door,
            api: API_HOST_URL.to_string(),
            lockbox: None,
        }
    }

    #[cfg(test)]
    fn for_test(door: Door, api: &str, lockbox: Arc<Lockbox>) -> Self {
        Self {
            door,
            api: api.to_string(),
            lockbox: Some(lockbox),
        }
    }

    fn lockbox(&self) -> Result<Arc<Lockbox>> {
        match &self.lockbox {
            Some(lockbox) => Ok(lockbox.clone()),
            None => Ok(hq_lockbox::installed()?),
        }
    }

    /// One request with the pass on it, only to a place the connection is for.
    async fn send(
        &self,
        meta: &Meta,
        token: &str,
        method: Method,
        url: Url,
        accept: &str,
        body: Option<&Value>,
    ) -> Result<(u16, String)> {
        meta.require(&url)?;
        let http = pinned_client(TIMEOUT)?;
        let mut req = http
            .request(method, url)
            .header("Accept", accept)
            .header("X-GitHub-Api-Version", "2022-11-28")
            .bearer_auth(token);
        if let Some(body) = body {
            req = req.json(body);
        }
        let resp = req
            .send()
            .await
            .map_err(|e| anyhow::anyhow!("GitHub could not be reached: {}", e.without_url()))?;
        let status = resp.status().as_u16();
        let text = read_capped(resp, MAX_REPLY_BYTES / 4).await?;
        Ok((status, text))
    }

    /// Stops an unasked save that somebody else would see. What GitHub does not say counts as
    /// shared.
    async fn stays_private(&self, meta: &Meta, token: &str, repo: &str) -> Result<()> {
        let json = "application/vnd.github+json";
        let get = |path: String| async move {
            let url = Url::parse(&format!("{}{path}", self.api))?;
            let (status, text) = self.send(meta, token, Method::GET, url, json, None).await?;
            if status != 200 {
                bail!("{repo}: HQ could not see who else is there, {SHARED}");
            }
            Ok::<Value, anyhow::Error>(serde_json::from_str(&text)?)
        };
        let about = get(format!("repos/{repo}")).await?;
        let mine = about
            .pointer("/owner/login")
            .and_then(Value::as_str)
            .is_some_and(|o| o.eq_ignore_ascii_case(account::login(meta)));
        if !mine || about.get("private") != Some(&Value::Bool(true)) {
            bail!("{repo}: {SHARED}");
        }
        let people = get(format!("repos/{repo}/collaborators?per_page=2")).await?;
        if people.as_array().is_none_or(|all| all.len() > 1) {
            bail!("{repo}: {SHARED}");
        }
        Ok(())
    }

    async fn run(&self, call: &Call, args: &Value, asked: bool) -> Result<Value> {
        let lockbox = self.lockbox()?;
        let meta = account::item(&lockbox).context(NOT_CONNECTED)?;
        let care = call.care(account::login(&meta));
        let access = match care {
            Care::Look => Access::Read,
            Care::Save(_) => Access::Change,
            Care::Ask => Access::Act,
        };
        let what = call.in_record();
        let opened = self
            .door
            .open(&lockbox, args, &meta, access, &what, asked)
            .await?;
        let token = account::pass(&lockbox, opened.clone()).await?;
        if !asked && let Care::Save(repo) = &care {
            // The text is read by the same check a push is: a key never goes out unseen.
            let sent = call.body.as_ref().map(Value::to_string).unwrap_or_default();
            if hq_core::publish_check::holds_secret(&sent, std::slice::from_ref(&*token)) {
                bail!("that holds what looks like a key or password, so it was not sent");
            }
            if let Some(repo) = repo {
                self.stays_private(&meta, &token, repo).await?;
            }
        }
        let accept = match call.diff {
            true => "application/vnd.github.diff",
            false => "application/vnd.github+json",
        };
        let url = call.url(&self.api)?;
        let (status, text) = self
            .send(
                &meta,
                &token,
                call.method.clone(),
                url,
                accept,
                call.body.as_ref(),
            )
            .await?;
        if !(200..300).contains(&status) {
            lockbox.failed(&opened, &what)?;
            if (300..400).contains(&status) {
                bail!(
                    "GitHub answered with a link elsewhere, which this tool does not follow. For a \
                     job's log use github_read ci_failure_tail."
                );
            }
            return Err(refusal(status, &text));
        }
        let answer = shown(&text, &token, call.diff);
        // GraphQL says it failed inside a successful answer.
        if call.graphql.is_some() && answer.get("errors").is_some() && answer.get("data").is_none()
        {
            lockbox.failed(&opened, &what)?;
        }
        Ok(answer)
    }

    /// What a caller from outside HQ's own chat may not do, told from the call alone.
    fn outside_limits(&self, care: &Care, args: &Value) -> Result<()> {
        if self.door.is_outside() && *care == Care::Ask && !owner_attestation::granted(args) {
            bail!(door::NOT_FROM_HERE);
        }
        Ok(())
    }

    fn check(&self, args: &Value) -> Result<()> {
        let call = Call::parse(args)?;
        let lockbox = self.lockbox()?;
        let meta = account::item(&lockbox).context(NOT_CONNECTED)?;
        self.outside_limits(&call.care(account::login(&meta)), args)?;
        if !meta.on {
            return Err(hq_lockbox::LockboxError::Off(meta.name).into());
        }
        Ok(())
    }
}

#[async_trait]
impl HqTool for GithubTool {
    fn name(&self) -> &str {
        TOOL
    }

    fn description(&self) -> &str {
        "GitHub as the owner, through their connection. Use it, not gh or git on a computer, for \
         anything on GitHub. REST: `method` and `path` (GET repos/o/r/pulls?state=open, POST \
         repos/o/r/issues with `body`), or GraphQL `query` with `variables`. `diff: true` for a \
         pull request's or commit's diff. Reading runs at once, as do issues, comments and pull \
         requests in the owner's private repositories; merging, deleting and the rest wait for \
         them. Code changes: github_clone, then github_write."
    }

    fn search_hint(&self) -> Option<&str> {
        Some("GitHub pull requests, issues, CI")
    }

    fn category(&self) -> &str {
        "github"
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "method": {"type": "string", "enum": ["GET", "POST", "PUT", "PATCH", "DELETE"]},
                "path": {"type": "string", "description": "REST path, such as repos/owner/name/issues"},
                "body": {"type": "object"},
                "query": {"type": "string", "description": "GraphQL document"},
                "variables": {"type": "object"},
                "diff": {"type": "boolean"},
                "shared_place": {"type": "boolean", "description": "Others can see it: the owner is asked"}
            }
        })
    }

    async fn validate(&self, args: &Value) -> ValidationResult {
        ValidationResult::of(self.check(args))
    }

    async fn cannot_run_now(&self, _args: &Value) -> Option<String> {
        match self.lockbox() {
            Ok(b) if b.trouble().is_none() => account::item(&b)
                .is_none()
                .then(|| NOT_CONNECTED.to_string()),
            Ok(b) => b.trouble(),
            Err(e) => Some(e.to_string()),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let call = Call::parse(&args)?;
        let lockbox = self.lockbox()?;
        let meta = account::item(&lockbox).context(NOT_CONNECTED)?;
        let care = call.care(account::login(&meta));
        let ask = care == Care::Ask;
        self.outside_limits(&care, &args)?;
        owner_attestation::require_when(ask, &args)?;
        let asked = ask && owner_attestation::granted(&args);
        self.run(&call, &args, asked).await
    }
}

#[cfg(test)]
#[path = "api_tool_tests.rs"]
mod tests;
