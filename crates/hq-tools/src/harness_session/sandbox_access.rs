//! What the owner's answer to a sandbox access request can leave behind: standing access for the
//! task or the repository, or a starter set of common toolchain caches and registries. Called only
//! from the owner's own routes. A helper's request names the resource; the owner's choice names
//! the scope, and nothing a helper writes widens either.

use super::sandbox_request::HostPaths;
use anyhow::{Result, bail};
use hq_core::grants::{
    Capability, GrantRequest, STARTER_PROFILES, normalize, starter_for, starter_profile,
};
use hq_db::Database;
use hq_db::sandbox_grants::{self as store, Grant};

const KEY_PREFIX: &str = "sandbox-grant:";
const SOURCE: &str = "sandbox-grants";
/// How long a standing rule lasts unless the owner revokes it first.
const RULE_TTL_SECS: i64 = 90 * 24 * 3600;
/// How long a starter set (the per-repository dev workflow profile) lasts: shorter than a rule, so
/// a toolchain nobody still uses stops being open.
const STARTER_TTL_SECS: i64 = 30 * 24 * 3600;
/// How long a repository remembers that a saved login was allowed: one work day.
pub const LOGIN_TTL_SECS: i64 = 8 * 3600;
/// The `capability` of the row that remembers a login for a repository. It is not a
/// [`Capability`], so nothing that reads rules as access ever turns it into a path to open: only
/// `sandbox_request`'s login branch looks for it, and then reveals one exact folder to one session.
pub const LOGIN_RULE: &str = "login";

/// The inbox answers that widen access beyond the one request.
pub const ALLOW_TASK: &str = "allow_task";
/// The plain answer: this one session only.
pub const APPROVE: &str = "approve";
pub const ALLOW_REPO: &str = "allow_repo";
pub const ALLOW_STARTER: &str = "allow_starter";
/// Remember one saved login (exactly the folder asked for) for this repository for a work day.
pub const ALLOW_LOGIN_REPO: &str = "allow_login_repo";

/// Whether `action` is one of this module's answers.
pub fn is_access_action(action: &str) -> bool {
    matches!(
        action,
        ALLOW_TASK | ALLOW_REPO | ALLOW_STARTER | ALLOW_LOGIN_REPO
    )
}

/// The access request an inbox item stands for, when it is one: its dedup key names the grant.
pub fn grant_of_item(db: &Database, item_id: &str) -> Option<Grant> {
    // The item must be HQ's own: its source is checked as well as its key, so a notification a
    // helper wrote under a guessed key is never taken for an access request.
    let (key, source): (Option<String>, Option<String>) = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT dedup_key, source_task FROM value_items WHERE id = ?1",
                [item_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .ok()?;
    if source.as_deref() != Some(SOURCE) {
        return None;
    }
    let id = key?.strip_prefix(KEY_PREFIX)?.to_string();
    store::get(db, &id).ok().flatten()
}

/// What an answer would add: the scope, each `(capability, resource)` rule, and the note kept with it.
struct Plan {
    scope: String,
    items: Vec<(Capability, String)>,
    note: String,
    /// How long the rules last.
    ttl: i64,
    /// The rule remembers a saved login ([`LOGIN_RULE`]) instead of granting access.
    login: bool,
}

/// The rules an answer would add, or why it cannot: nothing is written. `starter` is the name the
/// owner chose, for `allow_starter`.
fn plan(grant: &Grant, action: &str, starter: Option<&str>) -> Result<Plan> {
    if grant.capability == store::PROFILE || grant.scope != "session" {
        bail!("that is not a helper's access request");
    }
    // A request the owner revoked, or that lapsed, cannot leave a permanent rule behind.
    if grant.state != store::PENDING && grant.state != store::ACTIVE {
        bail!("that request is no longer open");
    }
    // A saved login is revealed to one session at a time, on that session's own card. Allowing
    // it for a task or a repository would hand it to every later helper without asking. The one
    // exception is the owner's own "remember for this repository for 8 hours", which keeps asking
    // after that and covers exactly this folder.
    let login = hq_core::grants::names_a_credential_dir(&grant.resource);
    if action == ALLOW_LOGIN_REPO {
        if !login || grant.capability != "fs_read" {
            bail!("only a saved login can be remembered this way");
        }
        if grant.repo.trim().is_empty() {
            bail!("HQ does not know this request's repository");
        }
        return Ok(Plan {
            scope: format!("{}{}", store::REPO_SCOPE, grant.repo),
            items: vec![(Capability::FsRead, grant.resource.clone())],
            note: "login remembered for this repository".into(),
            ttl: LOGIN_TTL_SECS,
            login: true,
        });
    }
    if login {
        bail!("that is a saved login: it can only be allowed for this one session");
    }
    let scope = match action {
        ALLOW_TASK => match grant.task_id.as_deref() {
            Some(t) if !t.is_empty() => format!("{}{t}", store::TASK_SCOPE),
            _ => bail!(
                "this request is not on a task, so it cannot be allowed for one; ask the owner to answer it once"
            ),
        },
        ALLOW_REPO | ALLOW_STARTER => {
            if grant.repo.trim().is_empty() {
                bail!("HQ does not know this request's repository");
            }
            format!("{}{}", store::REPO_SCOPE, grant.repo)
        }
        _ => bail!("not an access answer"),
    };
    if action == ALLOW_STARTER {
        let name = starter.unwrap_or_default();
        if !STARTER_PROFILES.contains(&name) {
            bail!("unknown starter '{name}'");
        }
        let p = starter_profile(name).ok_or_else(|| anyhow::anyhow!("unknown starter"))?;
        let mut items = Vec::new();
        items.extend(p.writable.iter().map(|x| (Capability::FsWrite, x.clone())));
        items.extend(p.readable.iter().map(|x| (Capability::FsRead, x.clone())));
        items.extend(
            p.loopback_ports
                .iter()
                .map(|x| (Capability::Loopback, x.to_string())),
        );
        if p.loopback_ephemeral {
            items.push((
                Capability::Loopback,
                hq_core::grants::EPHEMERAL_PORTS.to_string(),
            ));
        }
        items.extend(p.egress.iter().map(|x| {
            let r = normalize(&GrantRequest {
                capability: Capability::Egress,
                resource: x.clone(),
            });
            (Capability::Egress, r.resource)
        }));
        return Ok(Plan {
            scope,
            items,
            note: format!("starter {name}"),
            ttl: STARTER_TTL_SECS,
            login: false,
        });
    }
    let cap: Capability = serde_json::from_value(serde_json::json!(grant.capability))
        .map_err(|_| anyhow::anyhow!("unknown capability"))?;
    let what = if action == ALLOW_TASK {
        "allowed for this task"
    } else {
        "allowed for this repository"
    };
    Ok(Plan {
        scope,
        items: vec![(cap, grant.resource.clone())],
        note: what.to_string(),
        ttl: RULE_TTL_SECS,
        login: false,
    })
}

/// Refuses an answer that cannot be applied, before anything is recorded.
pub fn check_answer(
    db: &Database,
    item_id: &str,
    action: &str,
    starter: Option<&str>,
) -> Result<()> {
    let Some(grant) = grant_of_item(db, item_id) else {
        bail!("that item is not a helper's access request");
    };
    plan(&grant, action, starter).map(|_| ())
}

/// Adds the standing access an `allow_*` answer asked for. Returns how many rules are new.
pub fn apply_answer(
    db: &Database,
    item_id: &str,
    action: &str,
    starter: Option<&str>,
    now: i64,
) -> Result<usize> {
    let Some(grant) = grant_of_item(db, item_id) else {
        bail!("that item is not a helper's access request");
    };
    let Plan {
        scope,
        items,
        note,
        ttl,
        login,
    } = plan(&grant, action, starter)?;
    let mut added = 0;
    for (cap, resource) in items {
        let capability = if login {
            LOGIN_RULE.to_string()
        } else {
            serde_json::to_value(cap)?
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        // The rule carries no delta of its own: what it opens is worked out against the session
        // computer's home each time a session starts or asks.
        if store::add_rule(
            db,
            &scope,
            &capability,
            &resource,
            &note,
            now,
            Some(now + ttl),
        )?
        .is_some()
        {
            added += 1;
        }
    }
    Ok(added)
}

/// The answer a card should put first for a waiting request: `allow_repo` for anything that is
/// not a saved login, so one tap teaches HQ about the repository for good, and the one-session
/// `approve` for a login (which can never be allowed for a repository) or a request with no known
/// repository. `None` once the request is answered.
pub fn suggested_action(grant: &Grant) -> Option<&'static str> {
    if grant.state != store::PENDING {
        return None;
    }
    let login = hq_core::grants::names_a_credential_dir(&grant.resource);
    Some(if login || grant.repo.trim().is_empty() {
        APPROVE
    } else {
        ALLOW_REPO
    })
}

/// The starter set a pending request falls inside, so the first card can offer it. Reads the home
/// of the computer the session runs on; `None` when that computer cannot say.
pub fn suggested_starter(grant: &Grant) -> Option<&'static str> {
    if grant.state != store::PENDING {
        return None;
    }
    let cap: Capability = serde_json::from_value(serde_json::json!(grant.capability)).ok()?;
    let host = crate::agent_host::host(Some(&grant.host)).ok()?;
    let paths = HostPaths::probe(host)?;
    let req = GrantRequest {
        capability: cap,
        resource: grant.resource.clone(),
    };
    starter_for(&req, &hq_core::grants::PathView::home(&paths))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::grants::SandboxDelta;
    use hq_core::types::{ValueItem, ValueKind};

    fn pending(
        db: &Database,
        task: Option<&str>,
        repo: &str,
        cap: &str,
        resource: &str,
    ) -> (String, String) {
        let d = SandboxDelta::default();
        let id = store::file(
            db,
            &store::NewGrant {
                session_id: "s1",
                task_id: task,
                host: "local",
                repo,
                capability: cap,
                resource,
                delta: &d,
                state: store::PENDING,
                decided_by: store::BY_SYSTEM,
                helper_reason: "",
                decision_note: "",
                expires_at: None,
            },
            1,
        )
        .unwrap();
        let item = ValueItem::new("sandbox-grants", ValueKind::ActionNeeded, "t", "b")
            .with_dedup_key(format!("{KEY_PREFIX}{id}"));
        let item_id = item.id.clone();
        hq_db::value_items::insert(db, &item).unwrap();
        (id, item_id)
    }

    #[test]
    fn allow_task_and_allow_repo_add_one_rule_for_the_resource_asked() {
        let db = Database::open_memory().unwrap();
        let (_, item) = pending(&db, Some("t1"), "/repo", "fs_write", "/repo/cache");
        assert_eq!(apply_answer(&db, &item, ALLOW_TASK, None, 5).unwrap(), 1);
        assert_eq!(
            apply_answer(&db, &item, ALLOW_TASK, None, 6).unwrap(),
            0,
            "idempotent"
        );
        assert_eq!(apply_answer(&db, &item, ALLOW_REPO, None, 7).unwrap(), 1);
        let rules = store::rules_for(&db, &["task:t1".into(), "repo:/repo".into()], 10).unwrap();
        assert_eq!(rules.len(), 2);
        assert!(
            rules
                .iter()
                .all(|r| r.resource == "/repo/cache" && r.capability == "fs_write")
        );
    }

    #[test]
    fn a_login_folder_can_not_be_allowed_for_a_task_or_a_repository() {
        let db = Database::open_memory().unwrap();
        let (_, item) = pending(&db, Some("t1"), "/repo", "fs_read", "/home/u/.azure");
        for action in [ALLOW_TASK, ALLOW_REPO] {
            let err = check_answer(&db, &item, action, None)
                .unwrap_err()
                .to_string();
            assert!(err.contains("one session"), "{err}");
            assert!(apply_answer(&db, &item, action, None, 5).is_err());
        }
        assert!(
            store::rules_for(&db, &["task:t1".into(), "repo:/repo".into()], 10)
                .unwrap()
                .is_empty()
        );
        let (_, other) = pending(&db, Some("t1"), "/repo", "fs_read", "/home/u/work");
        assert!(check_answer(&db, &other, ALLOW_TASK, None).is_ok());
    }

    #[test]
    fn a_login_can_be_remembered_for_the_repository_for_a_work_day_and_nothing_else_can() {
        let db = Database::open_memory().unwrap();
        let (_, item) = pending(&db, Some("t1"), "/repo", "fs_read", "/home/u/.azure");
        assert!(check_answer(&db, &item, ALLOW_LOGIN_REPO, None).is_ok());
        assert_eq!(
            apply_answer(&db, &item, ALLOW_LOGIN_REPO, None, 100).unwrap(),
            1
        );
        // Asking twice adds nothing.
        assert_eq!(
            apply_answer(&db, &item, ALLOW_LOGIN_REPO, None, 101).unwrap(),
            0
        );
        let rules = store::rules_for(&db, &["repo:/repo".into()], 200).unwrap();
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].capability, LOGIN_RULE);
        assert_eq!(rules[0].resource, "/home/u/.azure");
        assert_eq!(rules[0].expires_at, Some(100 + LOGIN_TTL_SECS));
        assert!(
            store::rules_for(&db, &["repo:/repo".into()], 100 + LOGIN_TTL_SECS + 1)
                .unwrap()
                .is_empty(),
            "gone after eight hours"
        );
        // Not for a task, and not for anything that is not a login.
        let (_, plain) = pending(&db, Some("t1"), "/repo", "fs_read", "/home/u/work");
        assert!(check_answer(&db, &plain, ALLOW_LOGIN_REPO, None).is_err());
        let (_, write) = pending(&db, Some("t1"), "/repo", "fs_write", "/home/u/.azure");
        assert!(check_answer(&db, &write, ALLOW_LOGIN_REPO, None).is_err());
        let (_, norepo) = pending(&db, Some("t1"), "", "fs_read", "/home/u/.kube");
        assert!(check_answer(&db, &norepo, ALLOW_LOGIN_REPO, None).is_err());
    }

    #[test]
    fn a_starter_lasts_thirty_days() {
        let db = Database::open_memory().unwrap();
        let (_, item) = pending(
            &db,
            Some("t1"),
            "/repo",
            "egress",
            "registry.terraform.io:443",
        );
        assert!(apply_answer(&db, &item, ALLOW_STARTER, Some("terraform"), 1000).unwrap() > 0);
        let rules = store::rules_for(&db, &["repo:/repo".into()], 1001).unwrap();
        assert!(!rules.is_empty());
        assert!(
            rules
                .iter()
                .all(|r| r.expires_at == Some(1000 + STARTER_TTL_SECS))
        );
    }

    #[test]
    fn a_task_answer_needs_a_task_and_a_starter_must_be_one_of_ours() {
        let db = Database::open_memory().unwrap();
        let (_, item) = pending(&db, None, "/repo", "egress", "pub.dev:443");
        assert!(check_answer(&db, &item, ALLOW_TASK, None).is_err());
        assert!(check_answer(&db, &item, ALLOW_STARTER, Some("everything")).is_err());
        assert!(check_answer(&db, &item, ALLOW_STARTER, None).is_err());
        assert!(check_answer(&db, &item, ALLOW_REPO, None).is_ok());
        assert!(check_answer(&db, "no-such-item", ALLOW_REPO, None).is_err());
    }

    #[test]
    fn a_starter_adds_its_whole_set_for_the_repository_once() {
        let db = Database::open_memory().unwrap();
        let (_, item) = pending(&db, Some("t1"), "/repo", "egress", "pub.dev:443");
        let n = apply_answer(&db, &item, ALLOW_STARTER, Some("mobile-dev"), 5).unwrap();
        let p = starter_profile("mobile-dev").unwrap();
        assert_eq!(
            n,
            p.writable.len() + p.readable.len() + p.loopback_ports.len() + p.egress.len()
        );
        assert_eq!(
            apply_answer(&db, &item, ALLOW_STARTER, Some("mobile-dev"), 6).unwrap(),
            0
        );
        let rules = store::rules_for(&db, &["repo:/repo".into()], 10).unwrap();
        assert!(
            rules
                .iter()
                .any(|r| r.capability == "egress" && r.resource == "pub.dev:443")
        );
        assert!(rules.iter().any(|r| r.resource == "~/.gradle/caches"));
        assert!(
            rules.iter().all(|r| r.expires_at.is_some()),
            "rules lapse unless renewed"
        );
    }

    #[test]
    fn a_waiting_request_suggests_the_repository_unless_it_is_a_login() {
        let db = Database::open_memory().unwrap();
        let first = |cap: &str, resource: &str, repo: &str| {
            let (id, _) = pending(&db, Some("t1"), repo, cap, resource);
            suggested_action(&store::get(&db, &id).unwrap().unwrap())
        };
        assert_eq!(
            first("egress", "registry.npmjs.org:443", "/repo"),
            Some(ALLOW_REPO)
        );
        assert_eq!(first("loopback", "ephemeral", "/repo"), Some(ALLOW_REPO));
        assert_eq!(first("fs_read", "/home/u/.azure", "/repo"), Some(APPROVE));
        assert_eq!(first("egress", "pub.dev:443", ""), Some(APPROVE));
        let (id, _) = pending(&db, Some("t1"), "/repo", "fs_write", "/repo/y");
        store::revoke(&db, &id, 5).unwrap();
        assert_eq!(
            suggested_action(&store::get(&db, &id).unwrap().unwrap()),
            None
        );
    }

    #[test]
    fn the_node_starter_leaves_a_rule_for_any_local_port() {
        let db = Database::open_memory().unwrap();
        let (_, item) = pending(&db, Some("t1"), "/repo", "egress", "registry.npmjs.org:443");
        let n = apply_answer(&db, &item, ALLOW_STARTER, Some("node-build"), 5).unwrap();
        let p = starter_profile("node-build").unwrap();
        assert_eq!(n, p.egress.len() + 1);
        let rules = store::rules_for(&db, &["repo:/repo".into()], 10).unwrap();
        assert!(
            rules
                .iter()
                .any(|r| r.capability == "loopback" && r.resource == "ephemeral")
        );
        assert!(
            rules
                .iter()
                .any(|r| r.capability == "egress" && r.resource == "fonts.gstatic.com:443")
        );
    }

    #[test]
    fn profile_bindings_and_rules_are_not_access_requests() {
        let db = Database::open_memory().unwrap();
        let g = store::bind_profile(&db, "s1", "mobile", 1).unwrap();
        let grant = store::get(&db, &g).unwrap().unwrap();
        assert!(plan(&grant, ALLOW_REPO, None).is_err());
    }

    #[test]
    fn a_notification_a_helper_wrote_under_a_guessed_key_is_not_an_access_request() {
        let db = Database::open_memory().unwrap();
        let (id, _) = pending(&db, Some("t1"), "/repo", "fs_write", "/repo/x");
        let decoy = ValueItem::new("notify_owner", ValueKind::Fyi, "Looks official", "body")
            .with_dedup_key(format!("{KEY_PREFIX}{id}"));
        let decoy_id = decoy.id.clone();
        hq_db::value_items::insert(&db, &decoy).unwrap();
        assert!(grant_of_item(&db, &decoy_id).is_none());
        assert!(check_answer(&db, &decoy_id, ALLOW_REPO, None).is_err());
        assert!(hq_core::grants::STARTER_PROFILES.len() == 5);
    }

    #[test]
    fn a_revoked_or_lapsed_request_cannot_leave_a_permanent_rule() {
        let db = Database::open_memory().unwrap();
        let (id, item) = pending(&db, Some("t1"), "/repo", "fs_write", "/repo/x");
        assert!(check_answer(&db, &item, ALLOW_REPO, None).is_ok());
        store::revoke(&db, &id, 5).unwrap();
        assert!(check_answer(&db, &item, ALLOW_REPO, None).is_err());
        assert!(apply_answer(&db, &item, ALLOW_REPO, None, 6).is_err());
    }
}
