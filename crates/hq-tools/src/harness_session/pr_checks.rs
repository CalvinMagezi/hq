//! `harness_session_pr_checks`: a helper reads the CI check status of a pull request it published
//! with `harness_session_publish`. The host runs `gh pr view` with its own login, so the helper
//! never receives `~/.config/gh`, a token or push rights, and can only query PRs recorded under
//! its own attested session id.

use super::*;
use crate::agent_host::{AgentHostError, PrChecks, PrChecksAsk};
use async_trait::async_trait;
use hq_core::merge_check::parse_pr_ref;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;

fn host_refusal(e: AgentHostError) -> anyhow::Error {
    match e {
        AgentHostError::Api { code, message } => {
            anyhow::anyhow!(
                "pr checks refused ({code}): {message}. Try again later, or ask the owner."
            )
        }
        other => anyhow::anyhow!("pr checks failed: {other}"),
    }
}

/// Pull requests this session published through `harness_session_publish`, newest first.
fn published_prs(db: &Database, session_id: &str) -> Result<Vec<(String, u64)>> {
    db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT detail FROM harness_session_events
             WHERE session_id = ?1 AND kind = 'publish'
             ORDER BY id DESC",
        )?;
        let rows = stmt.query_map([session_id], |r| r.get::<_, Option<String>>(0))?;
        let mut prs = Vec::new();
        for row in rows {
            let Some(detail) = row? else {
                continue;
            };
            let Ok(v) = serde_json::from_str::<Value>(&detail) else {
                continue;
            };
            if let Some(pr) = v.get("url").and_then(Value::as_str).and_then(parse_pr_ref)
                && !prs
                    .iter()
                    .any(|(r, n): &(String, u64)| *n == pr.1 && r.eq_ignore_ascii_case(&pr.0))
            {
                prs.push(pr);
            }
        }
        Ok(prs)
    })
}

fn resolve_own_pr(db: &Database, session_id: &str, asked: &str) -> Result<(String, String, u64)> {
    let Some(row) = db.with_conn(|c| registry::get(c, session_id))? else {
        bail!("session {session_id} is not known to HQ");
    };
    let owned = published_prs(db, session_id)?;
    let asked = asked.trim();
    if asked.is_empty() {
        let Some((repo, number)) = owned.into_iter().next() else {
            bail!(
                "this session has not published a pull request yet; call `harness_session_publish` first"
            );
        };
        return Ok((row.host, repo, number));
    }
    let Some((repo, number)) = parse_pr_ref(asked) else {
        bail!("`pr` must be a pull request address or <owner>/<repo>#<number>");
    };
    if !owned
        .iter()
        .any(|(r, n)| *n == number && r.eq_ignore_ascii_case(&repo))
    {
        bail!(
            "you can only check pull requests this session published with `harness_session_publish`"
        );
    }
    Ok((row.host, repo, number))
}

async fn call(host: &Host, ask: PrChecksAsk) -> Result<PrChecks> {
    let host = host.clone();
    agent_host::blocking(move || host.pr_checks(&ask).map_err(host_refusal)).await?
}

/// The whole flow, with the host passed in so a test can script it.
pub(super) async fn pr_checks_for(
    db: &Arc<Database>,
    session_id: &str,
    pr: &str,
    host: impl FnOnce(&str) -> Result<Host>,
) -> Result<Value> {
    let (host_name, repo, number) = resolve_own_pr(db, session_id, pr)?;
    let host = host(&host_name)?;
    let got = call(&host, PrChecksAsk { repo, number }).await?;
    Ok(serde_json::to_value(got)?)
}

pub struct HarnessSessionPrChecksTool {
    pub(super) db: Arc<Database>,
}

#[async_trait]
impl HqTool for HarnessSessionPrChecksTool {
    fn name(&self) -> &str {
        "harness_session_pr_checks"
    }

    fn description(&self) -> &str {
        "Read the CI check status of a pull request this session published with `harness_session_publish`. HQ reads it with the host's own GitHub login, so you never need `~/.config/gh` or a token. Omit `pr` to check the most recent pull request you published, or pass its URL or `<owner>/<repo>#<number>`. Only pull requests published by this session can be checked."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "pr": {
                    "type": "string",
                    "description": "Optional pull request address or <owner>/<repo>#<number> (defaults to the most recent PR this session published)"
                }
            }
        })
    }

    fn category(&self) -> &str {
        "harness"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let Some(session) = super::caller_session(&args) else {
            bail!(
                "only a session HQ launched can check its pull request; this call did not come from one"
            );
        };
        let pr = arg_str(&args, "pr");
        pr_checks_for(&self.db, session, &pr, |name| agent_host::host(Some(name))).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_host::scripted::ScriptedHost;
    use std::os::unix::fs::PermissionsExt;

    const SESSION: &str = "hs-chk";
    const URL: &str = "https://example.com/acme/widgets/pull/7";
    const REPLY: &str = r#"{"repo":"acme/widgets","number":7,"title":"Fix it","url":"https://example.com/acme/widgets/pull/7","state":"OPEN","is_draft":false,"base":"main","head_ref":"feat/x","head_sha":"0123456789abcdef0123456789abcdef01234567","mergeable":"MERGEABLE","overall":"pending","checks":[{"name":"ci","state":"passed"},{"name":"lint","state":"pending"}]}"#;

    struct Fixture {
        dir: tempfile::TempDir,
        db: Arc<Database>,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("reply.json"), REPLY).unwrap();
        let script = "#!/bin/sh\nd=\"$(dirname \"$0\")\"\necho \"$@\" >> \"$d/calls.log\"\ncat \"$d/reply.json\"\n";
        let path = dir.path().join("scripted-host");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: SESSION,
                    harness: "codex",
                    label: "",
                    cwd: "/t",
                    mission_id: None,
                    placement: registry::Placement {
                        host: "local",
                        agent_name: SESSION,
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )
        })
        .unwrap();
        Fixture { dir, db }
    }

    impl Fixture {
        fn host(&self) -> Result<Host> {
            Ok(Arc::new(ScriptedHost::new(
                self.dir.path().join("scripted-host"),
            )))
        }

        fn record_publish(&self, url: &str) {
            let detail = json!({ "repo": "acme/widgets", "branch": "feat/x", "url": url });
            self.db
                .with_conn(|c| {
                    registry::record_event(
                        c,
                        SESSION,
                        "publish",
                        SESSION,
                        Some(&detail.to_string()),
                    )
                })
                .unwrap();
        }
    }

    #[tokio::test]
    async fn helper_reads_its_own_published_pr_by_default_or_by_ref() {
        let f = fixture();
        f.record_publish(URL);
        let got = pr_checks_for(&f.db, SESSION, "", |_| f.host())
            .await
            .unwrap();
        assert_eq!(got["overall"], "pending");
        assert_eq!(got["number"], 7);
        assert_eq!(got["checks"].as_array().unwrap().len(), 2);

        let by_ref = pr_checks_for(&f.db, SESSION, "acme/widgets#7", |_| f.host())
            .await
            .unwrap();
        assert_eq!(by_ref["overall"], "pending");
    }

    #[tokio::test]
    async fn helper_cannot_read_other_prs_or_before_publishing() {
        let f = fixture();
        let before = pr_checks_for(&f.db, SESSION, "", |_| f.host())
            .await
            .unwrap_err()
            .to_string();
        assert!(before.contains("harness_session_publish"), "{before}");

        f.record_publish(URL);
        let other = pr_checks_for(&f.db, SESSION, "acme/widgets#99", |_| f.host())
            .await
            .unwrap_err()
            .to_string();
        assert!(
            other.contains("only check pull requests this session published"),
            "{other}"
        );

        let other_repo = pr_checks_for(&f.db, SESSION, "other/repo#7", |_| f.host())
            .await
            .unwrap_err()
            .to_string();
        assert!(
            other_repo.contains("only check pull requests this session published"),
            "{other_repo}"
        );
    }
}
