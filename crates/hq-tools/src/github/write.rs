//! `github_write`: a tarball checkout's changes as an `hq/` branch and a pull request, nothing more.
//! A worker reads untrusted repository text by design, so instead of a taint gate everything
//! published is scanned for credentials (see `docs/plans/edge-coding-worker.md`, the `hq-edge` harness).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use base64::Engine;
use hq_core::types::ValidationResult;
use reqwest::Method;
use serde_json::{Value, json};

use super::app::{AppClient, AppRecord, Step, Store};
use super::changes::{Change, changes};
use super::tarball::{Base, load_base};
use super::{API_HOST_URL, InFlight, clone_root, records_root, repo, text};
use crate::harness_session::edge::machine::{NothingChanged, SyntaxRejected};
use hq_tool_api::registry::HqTool;

/// The token's own variable, never the read-only `GH_TOKEN` or `GITHUB_TOKEN`.
pub(crate) const TOKEN_ENV: &str = "HQ_GITHUB_WRITE_TOKEN";
const BRANCH_PREFIX: &str = "hq/";
const MAX_MESSAGE_CHARS: usize = 10_000;
use hq_core::private_words::{PrivateWords, reads_as_text};
use hq_core::publish_check::{
    MAX_BODY_CHARS, MAX_TITLE_CHARS, check_branch as check_plain_branch, env_secrets, holds_secret,
};
/// How many of its own commits per branch the tool remembers.
const PUSHED_KEPT: usize = 50;
const PUSHED_RECORD_FILE: &str = "pushed.json";
const ACCEPT_JSON: &str = "application/vnd.github+json";
const REQUEST_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
/// How many changed paths a reply lists; the counts it gives are always exact.
const PATHS_SHOWN: usize = 50;

pub struct GithubWriteTool {
    repos: Vec<String>,
    api_base: String,
    clones: PathBuf,
    records: PathBuf,
    /// A test's own contributor identity; otherwise the owner's config file is read per call.
    #[cfg(test)]
    contributor: Option<hq_core::contributor::ContributorConfig>,
    /// A test's own private list; otherwise the owner's is read per call.
    #[cfg(test)]
    words: String,
}

impl GithubWriteTool {
    pub fn new(repos: Vec<String>) -> Self {
        Self {
            repos,
            api_base: API_HOST_URL.to_string(),
            clones: clone_root(),
            records: records_root(),
            #[cfg(test)]
            contributor: None,
            #[cfg(test)]
            words: String::new(),
        }
    }

    /// The owner's contributor trailer for `repo`, when they listed it.
    fn credit_for(&self, repo: &str) -> Option<String> {
        #[cfg(test)]
        if let Some(c) = &self.contributor {
            return c.credit_for(repo);
        }
        hq_core::contributor::configured_credit(repo)
    }

    fn private_words(&self, repo: &str) -> Result<PrivateWords, String> {
        #[cfg(test)]
        return PrivateWords::new(&self.words, &[]).map(|w| w.for_repo(repo));
        #[cfg(not(test))]
        PrivateWords::load().map(|w| w.for_repo(repo))
    }

    #[cfg(test)]
    fn for_test(repos: Vec<String>, api_base: String, clones: PathBuf, records: PathBuf) -> Self {
        Self {
            repos,
            api_base,
            clones,
            records,
            contributor: Some(Default::default()),
            words: String::new(),
        }
    }
}

#[async_trait]
impl HqTool for GithubWriteTool {
    fn name(&self) -> &str {
        "github_write"
    }

    fn description(&self) -> &str {
        "Publish the changes made in a github_clone checkout (one fetched without git) as a branch \
         named hq/<branch> and open a pull request for review. Only repositories the owner picked \
         for HQ's GitHub App or listed in github_write.repos; never another branch, never a merge, never .github/. Files and \
         text that look like credentials are refused. Push again to the same branch to add a fix \
         after CI fails."
    }

    fn category(&self) -> &str {
        "github"
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "repo": {"type": "string", "description": "owner/name, as given to github_clone"},
                "branch": {"type": "string", "description": "Branch name after hq/, for example fix-plant-log"},
                "message": {"type": "string", "description": "Commit message"},
                "workspace": {"type": "string", "description": "The same `workspace` github_clone was given, when the checkout is a native edge session's own"},
                "open_pr": {"type": "boolean", "description": "Open a pull request if none is open for the branch (default true)"},
                "title": {"type": "string", "description": "Pull request title (default: the message's first line)"},
                "body": {"type": "string", "description": "Pull request description"}
            },
            "required": ["repo", "branch", "message"]
        })
    }

    async fn validate(&self, args: &Value) -> ValidationResult {
        ValidationResult::of(self.request(args))
    }

    async fn cannot_run_now(&self, args: &Value) -> Option<String> {
        let (app, record, request) = self.request(args).ok()?;
        if record.is_some() {
            // The App only reaches the repositories the owner picked for it.
            return app
                .ensure_picked(&request.repo)
                .await
                .err()
                .map(|e| format!("{e:#}."));
        }
        env_token().is_err().then(|| {
            "HQ has no GitHub sign-in it may write with, so this cannot be published yet. The \
             owner connects it once from the phone (Settings, Connect GitHub), or a helper on a \
             connected computer publishes with that computer's own login \
             (`harness_session_publish`)."
                .to_string()
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let (app, record, mut request) = self.request(&args)?;
        if let Some(line) = self.credit_for(&request.repo) {
            // Commits HQ writes itself carry the owner's contributor trailer, and so does the
            // pull request description a squash merge may use.
            request.message = hq_core::contributor::with_credit(&request.message, &line);
            request.body = hq_core::contributor::with_credit(&request.body, &line);
        }
        let Some(record) = record else {
            return self.run(request, env_token()?).await;
        };
        app.ensure_picked(&request.repo).await?;
        let token = app.token(&request.repo, Step::Publish).await?;
        request.author = Some(record.author());
        self.run(request, token.secret().to_string()).await
    }
}

pub(super) fn env_token() -> Result<String> {
    std::env::var(TOKEN_ENV)
        .ok()
        .filter(|t| !t.trim().is_empty())
        .with_context(|| format!("github_write needs a connected GitHub App or {TOKEN_ENV}"))
}

impl GithubWriteTool {
    /// The call as a checked request, and the App that will carry it out if one is connected.
    fn request(&self, args: &Value) -> Result<(AppClient, Option<AppRecord>, Request)> {
        let app = AppClient::new(Store::at(self.records.clone()), &self.api_base)?;
        let record = app.store().load();
        // GitHub refuses a token for a repository the person did not pick, so with an App the
        // installation is the allowlist; the config list is for running without one.
        let allowed = match record.is_some() {
            true => vec![repo(args)?],
            false => self.repos.clone(),
        };
        let request = Request::parse(args, &allowed)?;
        Ok((app, record, request))
    }

    async fn run(&self, request: Request, token: String) -> Result<Value> {
        let mut secrets = env_secrets();
        secrets.push(token.clone());
        request.refuse_secret(&secrets)?;
        let clones = super::scoped(&self.clones, request.workspace.as_deref());
        let checkout = clones.join(&request.repo);
        let records =
            super::scoped(&self.records, request.workspace.as_deref()).join(&request.repo);
        let _claim = InFlight::claim(&checkout)?;
        let base = load_base(&records)
            .filter(|b| b.repo == request.repo)
            .with_context(|| {
                format!(
                    "no github_clone checkout of {} made without git; fetch it first",
                    request.repo
                )
            })?;
        let found = {
            let (checkout, clones, base) = (checkout.clone(), clones.clone(), base.clone());
            tokio::task::spawn_blocking(move || changes(&checkout, &clones, &base, &secrets))
                .await??
        };
        if found.is_empty() {
            return Err(NothingChanged {
                commit: base.commit,
            }
            .into());
        }
        let parsed = syntax_gate(&found).await?;
        let api = Api::new(&self.api_base, &request.repo, token)?;
        refuse_private(&api, &request, &found, self.private_words(&request.repo)).await?;
        let pushed = publish(&api, &request, &base, &found, &records).await?;
        // Even when nothing new was pushed: an earlier call may have pushed and then failed to open it.
        let pr = match request.open_pr {
            true => Some(open_pr(&api, &request, base.git_ref.as_deref()).await?),
            false => None,
        };
        let mut out = reply(&request, pushed.as_ref(), &found, pr);
        out["syntax_parsed"] = json!(parsed);
        out["changed_count"] = json!(found.len());
        Ok(out)
    }
}

/// Refuses a word from the owner's private list in anything about to go to a public repository.
/// GitHub is asked which kind it is only when there is something to refuse.
async fn refuse_private(
    api: &Api,
    req: &Request,
    found: &[Change],
    words: Result<PrivateWords, String>,
) -> Result<()> {
    let why = match words {
        Err(e) => format!("{e}; the owner has to fix it"),
        Ok(words) => {
            let fields = [
                ("`branch`", &req.branch),
                ("`message`", &req.message),
                ("`title`", &req.title),
                ("`body`", &req.body),
            ];
            let field = fields.iter().find(|(_, v)| words.found_in(v));
            let file = || {
                found.iter().find(|c| {
                    let content = c.content.as_deref().filter(|_| reads_as_text(&c.path));
                    let content = content.map(String::from_utf8_lossy).unwrap_or_default();
                    words.found_in(&c.path) || words.found_in(&content)
                })
            };
            let what = match field {
                Some((name, _)) => name.to_string(),
                None => match file() {
                    Some(c) => c.path.clone(),
                    None => return Ok(()),
                },
            };
            format!(
                "{what} holds a word from the owner's private list (a person, a company, this machine) or the wording of one of their tasks"
            )
        }
    };
    let info = api.need(Method::GET, "", None, &[200]).await?;
    if info.get("private").and_then(Value::as_bool) == Some(true) {
        return Ok(());
    }
    bail!("{} is public and {why}; nothing was pushed", req.repo)
}

/// Parses every changed file of a supported language and refuses the push, before anything leaves
/// the machine, when one has an ERROR or MISSING node. The report goes back to the coder as a
/// typed `SyntaxRejected` so the edge machine can send it back to repair the files.
async fn syntax_gate(found: &[Change]) -> Result<usize> {
    let files: Vec<(String, Vec<u8>)> = found
        .iter()
        .filter_map(|c| Some((c.path.clone(), c.content.clone()?)))
        .filter(|(path, _)| hq_syntax::Lang::from_path(path).is_some())
        .collect();
    let parsed = files.len();
    if files.is_empty() {
        return Ok(0);
    }
    let broken = tokio::task::spawn_blocking(move || {
        hq_syntax::check_files(files.iter().map(|(p, c)| (p.as_str(), c.as_slice())))
    })
    .await?;
    if broken.is_empty() {
        return Ok(parsed);
    }
    Err(SyntaxRejected {
        report: hq_syntax::render(&broken),
    }
    .into())
}

/// A validated call: everything here may be published.
struct Request {
    repo: String,
    branch: String,
    message: String,
    title: String,
    body: String,
    open_pr: bool,
    /// The edge session whose checkout this is, if any.
    workspace: Option<String>,
    /// The person the commit is credited to, when the App opens the pull request.
    author: Option<Value>,
}

impl Request {
    fn parse(args: &Value, allowed: &[String]) -> Result<Self> {
        let repo = repo(args)?;
        // With Skip permissions on, what HQ's own login may write to is the limit, not this list.
        if !hq_tool_api::skip_permissions::on()
            && !allowed.iter().any(|r| r.eq_ignore_ascii_case(&repo))
        {
            bail!(
                "github_write may push only to the repositories in github_write.repos, and {repo} is not one. Tell the owner and ask in chat: config_edit puts \"allow {repo}\" on a card (key github_write.repos, the owner approves it on their phone), then call again"
            );
        }
        let branch = resolved_branch(args)?;
        let message = text(args, "message")
            .context("`message` is required")?
            .to_string();
        let first_line = message.lines().next().unwrap_or_default().to_string();
        let request = Self {
            repo,
            branch,
            title: text(args, "title").map_or(first_line, str::to_string),
            body: text(args, "body").unwrap_or_default().to_string(),
            open_pr: args.get("open_pr").and_then(Value::as_bool).unwrap_or(true),
            message,
            workspace: super::workspace(args)?,
            author: None,
        };
        let limits = [
            ("message", &request.message, MAX_MESSAGE_CHARS),
            ("title", &request.title, MAX_TITLE_CHARS),
            ("body", &request.body, MAX_BODY_CHARS),
        ];
        for (field, value, max) in limits {
            if value.chars().count() > max {
                bail!("`{field}` is longer than {max} characters");
            }
        }
        request.refuse_secret(&[])?;
        Ok(request)
    }

    /// The branch, message, title and body are published too, so they are scanned like files.
    fn refuse_secret(&self, secrets: &[String]) -> Result<()> {
        let fields = [
            ("branch", &self.branch),
            ("message", &self.message),
            ("title", &self.title),
            ("body", &self.body),
        ];
        for (name, value) in fields {
            if holds_secret(value, secrets) {
                bail!("`{name}` holds something shaped like a credential; nothing was pushed");
            }
        }
        Ok(())
    }
}

/// Resolve and validate the exact `hq/<branch>` ref that `github_write` will push.
///
/// Shared with governance so the branch check in `hq-agent` and `github_write` validate and
/// normalize the exact same branch name.
pub fn resolved_branch(args: &Value) -> Result<String> {
    let name = text(args, "branch").context("`branch` is required")?;
    let name = name.strip_prefix(BRANCH_PREFIX).unwrap_or(name);
    check_branch(name)?;
    Ok(format!("{BRANCH_PREFIX}{name}"))
}

fn check_branch(name: &str) -> Result<()> {
    check_plain_branch(name).map_err(|e| anyhow::anyhow!(e))
}

/// GitHub's REST API with the write token, for one repository. The token goes only to the API
/// base this tool was built with, and redirects are not followed, so it never goes elsewhere.
pub(super) struct Api {
    pub(super) client: reqwest::Client,
    pub(super) base: String,
    pub(super) repo: String,
    pub(super) token: String,
}

impl Api {
    pub(super) fn new(base: &str, repo: &str, token: String) -> Result<Self> {
        let client = super::pinned_client(REQUEST_TIMEOUT)?;
        Ok(Self {
            client,
            base: base.to_string(),
            repo: repo.to_string(),
            token,
        })
    }

    /// The response body for a status in `ok`, `None` for a 404, an error for anything else.
    pub(super) async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        ok: &[u16],
    ) -> Result<Option<Value>> {
        let url = match path {
            "" => format!("{}repos/{}", self.base, self.repo),
            _ => format!("{}repos/{}/{path}", self.base, self.repo),
        };
        let mut req = self
            .client
            .request(method.clone(), &url)
            .header("Accept", ACCEPT_JSON)
            .bearer_auth(&self.token);
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = req.send().await?;
        let status = resp.status().as_u16();
        let value: Value = resp.json().await.unwrap_or(Value::Null);
        if ok.contains(&status) {
            return Ok(Some(value));
        }
        if status == 404 {
            return Ok(None);
        }
        let said = value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("no message");
        bail!("GitHub refused {method} {path} with {status}: {said}")
    }

    pub(super) async fn need(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        ok: &[u16],
    ) -> Result<Value> {
        self.call(method, path, body, ok)
            .await?
            .with_context(|| format!("GitHub has no {path} in {}", self.repo))
    }

    pub(super) async fn tree_of(&self, commit: &str) -> Result<String> {
        let found = self
            .need(Method::GET, &format!("git/commits/{commit}"), None, &[200])
            .await?;
        Ok(str_field(&found, "/tree/sha")?.to_string())
    }
}

pub(super) fn str_field<'a>(value: &'a Value, pointer: &str) -> Result<&'a str> {
    value
        .pointer(pointer)
        .and_then(Value::as_str)
        .with_context(|| format!("GitHub's answer has no {pointer}"))
}

struct Pushed {
    commit: String,
    created_branch: bool,
}

/// Where the branch is now, refusing one whose head is not a commit this tool made there, unless
/// the checkout was fetched from this very branch, the branch has not moved since, and a pull
/// request is open for it: the way to fix an open `hq/` pull request from a fresh checkout.
async fn branch_head(
    api: &Api,
    req: &Request,
    base: &Base,
    records: &Path,
) -> Result<Option<String>> {
    let head = api
        .call(
            Method::GET,
            &format!("git/ref/heads/{}", req.branch),
            None,
            &[200],
        )
        .await?;
    let Some(head) = head else { return Ok(None) };
    let head = str_field(&head, "/object/sha")?.to_string();
    let ours = read_pushed(records);
    let is_ours = ours
        .get(&req.branch)
        .is_some_and(|shas| shas.contains(&head));
    if is_ours {
        return Ok(Some(head));
    }
    if base.git_ref.as_deref() != Some(req.branch.as_str()) {
        bail!(
            "{} has commits this tool did not push; use a new branch name, or github_clone it with `branch` to update it",
            req.branch
        );
    }
    if base.commit != head {
        bail!(
            "{} moved since the checkout (it was fetched at {}, the branch is at {head}); github_clone it again with refresh: true",
            req.branch,
            base.commit
        );
    }
    if open_pr_url(api, req).await?.is_none() {
        bail!(
            "{} has no open pull request, so it is not updated",
            req.branch
        );
    }
    Ok(Some(head))
}

/// Blobs, a tree on the base commit's tree, a commit and the branch. `None` when the result is
/// exactly what the branch already holds, so a repeated call adds no empty commit.
async fn publish(
    api: &Api,
    req: &Request,
    base: &Base,
    found: &[Change],
    records: &Path,
) -> Result<Option<Pushed>> {
    let base_tree = api.tree_of(&base.commit).await?;
    let head = branch_head(api, req, base, records).await?;
    let tree = tree_entries(api, found).await?;
    let new_tree = api
        .need(
            Method::POST,
            "git/trees",
            Some(json!({"base_tree": base_tree, "tree": tree})),
            &[201],
        )
        .await?;
    let new_tree = str_field(&new_tree, "/sha")?.to_string();
    if let Some(head) = &head
        && api.tree_of(head).await? == new_tree
    {
        return Ok(None);
    }
    let parent = head.clone().unwrap_or_else(|| base.commit.clone());
    let mut body = json!({"message": req.message, "tree": new_tree, "parents": [parent]});
    if let Some(author) = &req.author {
        body["author"] = author.clone();
    }
    let commit = api
        .need(Method::POST, "git/commits", Some(body), &[201])
        .await?;
    let commit = str_field(&commit, "/sha")?.to_string();
    // Recorded before the branch moves: an entry for a commit that never lands is harmless,
    // while a branch moved without one would be refused as someone else's on the next call.
    remember_pushed(records, &req.branch, &commit)?;
    move_branch(api, req, &commit, head.is_some()).await?;
    Ok(Some(Pushed {
        commit,
        created_branch: head.is_none(),
    }))
}

async fn move_branch(api: &Api, req: &Request, commit: &str, exists: bool) -> Result<()> {
    if exists {
        let body = json!({"sha": commit, "force": false});
        api.need(
            Method::PATCH,
            &format!("git/refs/heads/{}", req.branch),
            Some(body),
            &[200],
        )
        .await?;
    } else {
        let body = json!({"ref": format!("refs/heads/{}", req.branch), "sha": commit});
        api.need(Method::POST, "git/refs", Some(body), &[201])
            .await?;
    }
    Ok(())
}

async fn tree_entries(api: &Api, found: &[Change]) -> Result<Vec<Value>> {
    let mut tree = Vec::with_capacity(found.len());
    for change in found {
        let sha = match &change.content {
            Some(bytes) => {
                let content = base64::engine::general_purpose::STANDARD.encode(bytes);
                let body = json!({"content": content, "encoding": "base64"});
                let blob = api
                    .need(Method::POST, "git/blobs", Some(body), &[201])
                    .await?;
                Value::String(str_field(&blob, "/sha")?.to_string())
            }
            None => Value::Null,
        };
        tree.push(json!({"path": change.path, "mode": change.mode, "type": "blob", "sha": sha}));
    }
    Ok(tree)
}

async fn open_pr_url(api: &Api, req: &Request) -> Result<Option<String>> {
    let owner = req.repo.split('/').next().unwrap_or_default();
    let query = format!("pulls?state=open&head={owner}:{}", req.branch);
    let open = api.need(Method::GET, &query, None, &[200]).await?;
    Ok(open
        .pointer("/0/html_url")
        .and_then(Value::as_str)
        .map(str::to_string))
}

/// The open pull request for the branch, or a new one. A checkout fetched from another branch of
/// the owner's asks to merge back into that branch; anything else, into the default branch.
async fn open_pr(api: &Api, req: &Request, fetched_from: Option<&str>) -> Result<String> {
    if let Some(url) = open_pr_url(api, req).await? {
        return Ok(url);
    }
    let base = match fetched_from.filter(|r| !r.starts_with("hq/")) {
        // A tag or a commit id is not a branch, and no pull request can point at one.
        Some(r)
            if api
                .call(Method::GET, &format!("git/ref/heads/{r}"), None, &[200])
                .await?
                .is_some() =>
        {
            r.to_string()
        }
        _ => {
            let info = api.need(Method::GET, "", None, &[200]).await?;
            str_field(&info, "/default_branch")?.to_string()
        }
    };
    let body = json!({"title": req.title, "head": req.branch, "base": base, "body": req.body});
    let pr = api.need(Method::POST, "pulls", Some(body), &[201]).await?;
    Ok(str_field(&pr, "/html_url")?.to_string())
}

type PushedRecord = std::collections::BTreeMap<String, Vec<String>>;

fn read_pushed(records: &Path) -> PushedRecord {
    std::fs::read(records.join(PUSHED_RECORD_FILE))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn remember_pushed(records: &Path, branch: &str, commit: &str) -> Result<()> {
    let mut all = read_pushed(records);
    let shas = all.entry(branch.to_string()).or_default();
    shas.push(commit.to_string());
    let excess = shas.len().saturating_sub(PUSHED_KEPT);
    shas.drain(..excess);
    std::fs::create_dir_all(records)?;
    hq_core::fs_atomic::write_atomic(
        &records.join(PUSHED_RECORD_FILE),
        &serde_json::to_vec_pretty(&all)?,
    )?;
    Ok(())
}

fn reply(req: &Request, pushed: Option<&Pushed>, found: &[Change], pr: Option<String>) -> Value {
    let Some(pushed) = pushed else {
        let note = "the branch already holds exactly these changes";
        return json!({"branch": req.branch, "unchanged": true, "note": note, "pull_request": pr});
    };
    let (deleted, written): (Vec<&Change>, Vec<&Change>) =
        found.iter().partition(|c| c.content.is_none());
    let names = |list: &[&Change]| {
        list.iter()
            .take(PATHS_SHOWN)
            .map(|c| c.path.clone())
            .collect::<Vec<_>>()
    };
    json!({
        "branch": req.branch,
        "commit": pushed.commit,
        "created_branch": pushed.created_branch,
        "written_count": written.len(),
        "written": names(&written),
        "deleted_count": deleted.len(),
        "deleted": names(&deleted),
        "pull_request": pr,
    })
}

#[cfg(test)]
#[path = "write_tests.rs"]
mod tests;
