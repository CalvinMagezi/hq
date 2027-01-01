//! How HQ tests a goal's evidence and done lines. No model: a link must answer, a file must be
//! there, a command the owner saw on the goal card must exit 0 with the files it depends on
//! unchanged. A check that cannot run is not a pass.
//!
//! Nothing an agent sent is ever run. The only commands are the ones in the approved goal, plus
//! HQ's own fixed looks (`test -f`, `gh api repos/<owner>/<repo>/...`).

use std::collections::BTreeMap;
use std::path::{Component, Path};

use async_trait::async_trait;
use hq_core::goal::{Check, Evidence, Spec};

use crate::tasks::verify::observation::ObservationLog;
use crate::tasks::verify::probe::{ProbePolicy, probe_url};

/// What HQ reaches outside the database, so tests can stand in for it.
#[async_trait]
pub trait Probe: Send + Sync {
    /// Whether an https address answers.
    async fn link(&self, url: &str) -> Result<(), String>;
    /// Runs `argv` in `cwd` on a computer HQ can reach: the exit code and what it printed.
    async fn run(
        &self,
        host: Option<&str>,
        cwd: &str,
        argv: &[String],
    ) -> Result<(i32, String), String>;
}

/// The real one: the verification link probe and the connected computer.
pub struct HqProbe;

const CHECK_TIMEOUT_SECS: u64 = 600;

#[async_trait]
impl Probe for HqProbe {
    async fn link(&self, url: &str) -> Result<(), String> {
        let mut log = ObservationLog::new();
        probe_url(&mut log, url, ProbePolicy::default()).await;
        if log.supports("url_probe") {
            return Ok(());
        }
        Err(log
            .items()
            .last()
            .map(|o| o.fact.clone())
            .unwrap_or_else(|| "the link could not be opened".into()))
    }

    async fn run(
        &self,
        host: Option<&str>,
        cwd: &str,
        argv: &[String],
    ) -> Result<(i32, String), String> {
        let host = crate::agent_host::host(host).map_err(|e| e.to_string())?;
        let ask = crate::agent_host::ExecAsk {
            argv: argv.to_vec(),
            cwd: cwd.to_string(),
            timeout_secs: Some(CHECK_TIMEOUT_SECS),
            wall: None,
        };
        // The host call blocks until the command ends.
        let out = tokio::task::spawn_blocking(move || host.exec(&ask))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        if out.timed_out {
            return Err("the command ran out of time".into());
        }
        match out.exit_code {
            Some(code) => Ok((code, out.stdout)),
            None => Err("the command was stopped before it finished".into()),
        }
    }
}

fn words(argv: &[&str]) -> Vec<String> {
    argv.iter().map(|s| s.to_string()).collect()
}

/// `repos/<owner>/<repo>/...` for a github.com pull request, issue or commit in a repository the
/// goal may touch. A private repository answers nothing to a plain fetch, so HQ asks `gh`.
pub fn github_api_path(url: &str, repos: &[String]) -> Option<String> {
    let rest = url.strip_prefix("https://github.com/")?;
    let rest = rest.split(['#', '?']).next()?;
    let parts: Vec<&str> = rest.split('/').collect();
    let [owner, repo, kind, id, ..] = parts.as_slice() else {
        return None;
    };
    let full = format!("{owner}/{repo}");
    let repo_name = repos.iter().find(|r| r.eq_ignore_ascii_case(&full))?;
    let digits = !id.is_empty() && id.chars().all(|c| c.is_ascii_digit());
    let hex = id.len() >= 7 && id.len() <= 40 && id.chars().all(|c| c.is_ascii_hexdigit());
    let tail = match *kind {
        "pull" if digits => format!("pulls/{id}"),
        "issues" if digits => format!("issues/{id}"),
        "commit" if hex => format!("commits/{id}"),
        _ => return None,
    };
    Some(format!("repos/{repo_name}/{tail}"))
}

/// The first computer a goal may use, or HQ's default.
fn goal_host(spec: &Spec) -> Option<&str> {
    spec.in_scope.hosts.first().map(String::as_str)
}

async fn file_exists(
    probe: &dyn Probe,
    vault: &Path,
    spec: &Spec,
    host: Option<&str>,
    path: &str,
) -> Result<(), Untested> {
    let no = |why: String| Err(Untested::False(why));
    let p = Path::new(path);
    if p.components().any(|c| matches!(c, Component::ParentDir)) {
        return no(format!("{path}: a path may not use `..`"));
    }
    if p.is_relative() {
        return if vault.join(p).is_file() {
            Ok(())
        } else {
            no(format!("there is no note or file {path} in the vault"))
        };
    }
    if !spec.in_scope.allows(Some(path), None) {
        return no(format!("{path} is outside the goal's folders"));
    }
    let host = host.or_else(|| goal_host(spec));
    let argv = words(&["test", "-f", path]);
    match probe
        .run(host, "/", &argv)
        .await
        .map_err(Untested::Unreached)?
    {
        (0, _) => Ok(()),
        _ => no(format!("there is no file {path}")),
    }
}

/// A worktree HQ made for a helper on a step, and the branch its work was saved to. It lies
/// beside the goal's folders, not inside them, and is removed once the helper is closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: String,
    pub branch: String,
}

/// Whether a file a helper named in its own worktree is there: on disk, or, with the worktree
/// gone, on the step's branch in one of the goal's folders.
async fn in_a_worktree(
    probe: &dyn Probe,
    spec: &Spec,
    made: &Worktree,
    path: &str,
) -> Result<(), Untested> {
    let on_disk = on_a_host(probe, spec, None, &words(&["test", "-f", path])).await;
    if on_disk == Ok(true) {
        return Ok(());
    }
    let inside = Path::new(path)
        .strip_prefix(&made.path)
        .ok()
        .and_then(Path::to_str)
        .unwrap_or_default();
    let object = format!("{}:{inside}", made.branch);
    let mut away = on_disk.err();
    for folder in &spec.in_scope.folders {
        let argv = words(&["git", "-C", folder, "cat-file", "-e", &object]);
        match on_a_host(probe, spec, None, &argv).await {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(e) => away = Some(e),
        }
    }
    Err(away.unwrap_or_else(|| {
        Untested::False(format!(
            "there is no file {path}, and branch {} does not hold {inside}: commit it first",
            made.branch
        ))
    }))
}

/// Why a piece of evidence did not pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Untested {
    /// HQ looked and it is not so.
    False(String),
    /// HQ could not look: no computer of the goal answered. Nothing is held against the work.
    Unreached(String),
}

/// Runs `argv` on the named computer, or on each of the goal's in turn until one exits 0. A
/// computer that is away must not make true work look false.
async fn on_a_host(
    probe: &dyn Probe,
    spec: &Spec,
    named: Option<&str>,
    argv: &[String],
) -> Result<bool, Untested> {
    let hosts: Vec<Option<&str>> = match named {
        Some(h) => vec![Some(h)],
        None if spec.in_scope.hosts.is_empty() => vec![None],
        None => spec
            .in_scope
            .hosts
            .iter()
            .map(|h| Some(h.as_str()))
            .collect(),
    };
    let (mut ran, mut away) = (false, String::new());
    for host in hosts {
        match probe.run(host, "/", argv).await {
            Ok((0, _)) => return Ok(true),
            Ok(_) => ran = true,
            Err(e) => away = e,
        }
    }
    if ran {
        Ok(false)
    } else {
        Err(Untested::Unreached(away))
    }
}

/// Tests one piece of evidence. `Ok(true)` it was tested and holds, `Ok(false)` it is only a
/// claim (a command or a count an agent reported).
pub async fn evidence(
    probe: &dyn Probe,
    vault: &Path,
    spec: &Spec,
    made: &[Worktree],
    ev: &Evidence,
) -> Result<bool, Untested> {
    match ev {
        Evidence::Link { url } => match github_api_path(url, &spec.in_scope.repos) {
            Some(api) => {
                let argv = words(&["gh", "api", &api, "--jq", ".url"]);
                if on_a_host(probe, spec, None, &argv).await? {
                    Ok(true)
                } else {
                    Err(Untested::False(format!("{url} does not exist on GitHub")))
                }
            }
            None => probe
                .link(url)
                .await
                .map(|()| true)
                .map_err(Untested::False),
        },
        Evidence::File { host, path } => {
            let p = Path::new(path);
            let climbs = p.components().any(|c| matches!(c, Component::ParentDir));
            if let Some(w) = made.iter().find(|w| !climbs && p.starts_with(&w.path)) {
                return in_a_worktree(probe, spec, w, path).await.map(|()| true);
            }
            if p.is_relative() || host.is_some() {
                return file_exists(probe, vault, spec, host.as_deref(), path)
                    .await
                    .map(|()| true);
            }
            if climbs || !spec.in_scope.allows(Some(path), None) {
                return Err(Untested::False(format!(
                    "{path} is outside the goal's folders"
                )));
            }
            if on_a_host(probe, spec, None, &words(&["test", "-f", path])).await? {
                Ok(true)
            } else {
                Err(Untested::False(format!("there is no file {path}")))
            }
        }
        Evidence::Command { .. } | Evidence::Count { .. } => Ok(false),
    }
}

/// Whether a task's evidence passes: at least one piece HQ tested holds, and none is false.
pub async fn all_evidence(
    probe: &dyn Probe,
    vault: &Path,
    spec: &Spec,
    made: &[Worktree],
    items: &[Evidence],
) -> Result<(), Untested> {
    let (mut tested, mut away) = (false, None);
    for ev in items {
        match evidence(probe, vault, spec, made, ev).await {
            Ok(held) => tested |= held,
            Err(Untested::Unreached(why)) => away = Some(why),
            Err(e) => return Err(e),
        }
    }
    match away {
        Some(why) => Err(Untested::Unreached(why)),
        None if tested => Ok(()),
        None => Err(Untested::False(
            "no evidence HQ can test: post a link or a file with goal_post".into(),
        )),
    }
}

async fn hash_of(
    probe: &dyn Probe,
    host: Option<&str>,
    cwd: &str,
    file: &str,
) -> Result<String, Untested> {
    let mut away = None;
    for tool in [&["sha256sum", "--"][..], &["shasum", "-a", "256", "--"][..]] {
        let mut argv = words(tool);
        argv.push(file.to_string());
        match probe.run(host, cwd, &argv).await {
            Ok((0, out)) => {
                if let Some(hash) = out.split_whitespace().next() {
                    return Ok(hash.to_string());
                }
            }
            Ok(_) => {}
            Err(e) => away = Some(e),
        }
    }
    Err(match away {
        Some(e) => Untested::Unreached(e),
        None => Untested::False(format!("HQ could not read {file} to freeze it")),
    })
}

/// The hashes of a command check's frozen files, taken at Start.
pub async fn freeze(probe: &dyn Probe, check: &Check) -> Result<String, String> {
    let mut hashes = BTreeMap::new();
    if let Check::Command {
        host, cwd, frozen, ..
    } = check
    {
        for file in frozen {
            let hash = hash_of(probe, host.as_deref(), cwd, file).await;
            hashes.insert(
                file.clone(),
                hash.map_err(|(Untested::False(why) | Untested::Unreached(why))| why)?,
            );
        }
    }
    serde_json::to_string(&hashes).map_err(|e| e.to_string())
}

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Passed(String),
    /// It ran and said no.
    Failed(String),
    /// It could not run, which is not a pass.
    CouldNotRun(String),
}

/// Runs a command, file or link check. Counts and judged lines are decided elsewhere.
pub async fn line(
    probe: &dyn Probe,
    vault: &Path,
    spec: &Spec,
    check: &Check,
    frozen: &str,
) -> Outcome {
    match check {
        Check::Command {
            host,
            cwd,
            argv,
            frozen: files,
        } => {
            let before: BTreeMap<String, String> = serde_json::from_str(frozen).unwrap_or_default();
            for file in files {
                match hash_of(probe, host.as_deref(), cwd, file).await {
                    Ok(now) if before.get(file) == Some(&now) => {}
                    Ok(_) => {
                        return Outcome::Failed(format!(
                            "{file} changed since the goal started, so its check proves nothing"
                        ));
                    }
                    Err(Untested::Unreached(e)) => return Outcome::CouldNotRun(e),
                    Err(Untested::False(e)) => return Outcome::Failed(e),
                }
            }
            match probe.run(host.as_deref(), cwd, argv).await {
                Ok((0, _)) => Outcome::Passed(format!("`{}` exited 0", argv.join(" "))),
                Ok((code, _)) => Outcome::Failed(format!("`{}` exited {code}", argv.join(" "))),
                Err(e) => Outcome::CouldNotRun(e),
            }
        }
        Check::File { host, path } => {
            match file_exists(probe, vault, spec, host.as_deref(), path).await {
                Ok(()) => Outcome::Passed(format!("{path} exists")),
                Err(Untested::False(e)) => Outcome::Failed(e),
                Err(Untested::Unreached(e)) => Outcome::CouldNotRun(e),
            }
        }
        Check::Link { url } => match probe.link(url).await {
            Ok(()) => Outcome::Passed(format!("{url} answers")),
            Err(e) => Outcome::Failed(e),
        },
        Check::Count | Check::Judged => Outcome::CouldNotRun("not a command check".into()),
    }
}
