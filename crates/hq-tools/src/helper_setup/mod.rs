//! First-run helper setup: HQ finds which coding helpers a computer has, installs the free-tier
//! ones the owner wants, starts each sign-in on that computer, and remembers what is ready. One
//! approval covers the whole batch. Design, security model and limits: `docs/HELPER_SETUP.md`.

pub use crate::helper_catalog as catalog;
#[cfg(test)]
mod catalog_tests;
pub mod runner;
pub mod service;

use std::sync::Arc;

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_core::types::{ValueItem, ValueKind};
use hq_db::Database;
use serde_json::{Value, json};

use crate::agent_host::{Host, blocking};
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;
pub use service::HelperReport;

pub const TOOL: &str = "helper_setup";
/// The actions that install software or open a sign-in, which wait for the owner's one yes.
pub const CHANGING_ACTIONS: &[&str] = &["setup", "install", "login"];

/// Source of the note that says how a setup ended.
const RESULT_SOURCE: &str = "helper-setup";

/// The longest step plus a grace, in seconds.
const STALE_AFTER_SECS: i64 = service::INSTALL_TIMEOUT.as_secs() as i64 + 2 * 60;

/// Fails runs still "running" past any step's timeout (their process died), so they stop showing
/// as live. Age-based rather than process-start-based: another process may own a live run.
pub fn fail_stale_runs(db: &Database) {
    let cutoff = chrono::Utc::now().timestamp() - STALE_AFTER_SECS;
    if let Err(e) = hq_db::helper_status::fail_stale_runs(db, cutoff) {
        tracing::warn!(error = %e, "failing stale setup runs failed");
    }
}

/// Whether `action` changes the computer.
pub fn changes_computer(action: &str) -> bool {
    CHANGING_ACTIONS.contains(&action)
}

/// What approving a `helper_setup` call means, in the owner's words, from the catalog and never
/// from the model's own description. `None` for a call that changes nothing.
pub fn describe(args: &Value) -> Option<String> {
    let action = arg_str(args, "action");
    if !changes_computer(&action) {
        return None;
    }
    let ids: Vec<String> = args
        .get("helpers")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let helpers = service::pick(&ids).ok()?;
    let host = arg_str(args, "host");
    let on = if host.is_empty() {
        "the connected computer".to_string()
    } else {
        host
    };
    let installs: Vec<String> = helpers
        .iter()
        .filter(|_| action != "login")
        .map(|h| {
            let how = h
                .installs
                .iter()
                .map(|i| i.label)
                .collect::<Vec<_>>()
                .join(" or ");
            format!("{} ({how})", h.title)
        })
        .collect();
    let names = helpers
        .iter()
        .map(|h| h.title)
        .collect::<Vec<_>>()
        .join(", ");
    let mut text = String::from("If approved, HQ will ");
    if installs.is_empty() {
        text.push_str(&format!("open the sign-in for {names} on {on}."));
    } else {
        text.push_str(&format!(
            "download and run these vendors' own installers on {on} for what is not installed yet: {}.",
            installs.join("; ")
        ));
        if action == "setup" {
            text.push_str(" Then it opens each sign-in on that computer.");
        }
    }
    text.push_str(" It will not ask again for each helper. Nothing is installed outside your home folder except through Homebrew if you use it.");
    Some(text)
}

/// The one computer to set up when the owner named none: the only one that answers. More than
/// one is the owner's call, so it errors with the names.
pub fn only_reachable_host() -> Result<Host> {
    let mut up: Vec<Host> = crate::agent_host::all_hosts()?
        .into_iter()
        .filter(|h| h.version().is_ok())
        .collect();
    match up.len() {
        0 => bail!(
            "No computer is connected to HQ right now, so there is nowhere to set helpers up. Pair a computer or start HQ's host on this one."
        ),
        1 => Ok(up.remove(0)),
        _ => bail!(
            "More than one computer is connected ({}). Say which one to set up.",
            up.iter()
                .map(|h| h.name().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

/// Starts `action` for `ids` (empty: every helper in the catalog) on `host` in the background and
/// returns at once: an install and a sign-in take minutes, longer than a tool call may. The
/// result is in `helper_status` and `helper_setup_runs`, and an inbox note says when it ends.
pub fn start(db: Database, host: Host, action: &str, ids: &[String]) -> Result<Vec<&'static str>> {
    if !changes_computer(action) {
        bail!("'{action}' does not change a computer");
    }
    let helpers = service::pick(ids)?;
    let guard = service::HostGuard::take(host.name())?;
    let titles: Vec<&'static str> = helpers.iter().map(|h| h.title).collect();
    let action = action.to_string();
    tokio::spawn(async move {
        let _guard = guard;
        let name = host.name().to_string();
        let job_db = db.clone();
        let result = blocking(move || {
            let mut reports = Vec::new();
            for helper in helpers {
                let one = match action.as_str() {
                    "install" => service::install(host.as_ref(), &job_db, helper),
                    "login" => service::login(host.as_ref(), &job_db, helper),
                    _ => service::setup_one(host.as_ref(), &job_db, helper),
                };
                reports.push(one);
            }
            reports
        })
        .await;
        announce(&db, &name, result);
    });
    Ok(titles)
}

/// How a computer is named to the owner, who may be reading on their phone: "this computer" would
/// be the wrong one there.
fn place_of(host: &str) -> &str {
    if hq_core::config::is_own_host(host) {
        "the computer HQ runs on"
    } else {
        host
    }
}

/// One inbox note saying how the setup ended. It takes the place of the last one for the computer.
fn announce(db: &Database, host: &str, result: Result<Vec<Result<HelperReport>>>) {
    let place = place_of(host);
    let (title, body) = match result {
        Err(e) => (format!("Helper setup on {place} stopped"), e.to_string()),
        Ok(reports) => {
            let mut ready = Vec::new();
            let mut lines = Vec::new();
            for r in reports {
                match r {
                    Ok(r) => {
                        if r.ready {
                            ready.push(r.title.clone());
                        }
                        lines.push(format!("{}: {}", r.title, r.message));
                    }
                    // A computer that is off says the same for every helper: once is enough.
                    Err(e) if lines.contains(&e.to_string()) => {}
                    Err(e) => lines.push(e.to_string()),
                }
            }
            let title = if ready.is_empty() {
                format!("Helper setup on {place} finished, none ready yet")
            } else {
                format!("Ready on {place}: {}", ready.join(", "))
            };
            (title, lines.join("\n"))
        }
    };
    let key = format!("{RESULT_SOURCE}:{host}");
    let item = ValueItem::new(RESULT_SOURCE, ValueKind::Fyi, title, body).with_dedup_key(&key);
    let kept = db.with_conn(|c| {
        hq_db::value_items::dismiss_open_by_dedup_on(c, RESULT_SOURCE, &key)?;
        hq_db::value_items::insert_on(c, &item)
    });
    if let Err(e) = kept {
        tracing::warn!(error = %e, "could not leave the helper setup note");
    }
}

/// Source and key prefix of the inbox item that offers the setup. Approving it starts the setup.
/// The key is `helper-setup-offer:<computer>:<helper ids>`; an older offer has no ids and meant
/// every helper in the catalog.
pub const OFFER_SOURCE: &str = "helper-setup-offer";
pub const OFFER_KEY_PREFIX: &str = "helper-setup-offer:";

fn offer_parts(dedup_key: &str) -> Option<(&str, &str)> {
    let rest = dedup_key.strip_prefix(OFFER_KEY_PREFIX)?;
    let (host, ids) = rest.split_once(':').unwrap_or((rest, ""));
    (!host.is_empty()).then_some((host, ids))
}

/// The computer named by an offer item's dedup key.
pub fn offer_host(dedup_key: &str) -> Option<&str> {
    offer_parts(dedup_key).map(|(host, _)| host)
}

/// The helpers an offer item's dedup key names: every helper when it names none.
pub fn offer_helpers(dedup_key: &str) -> Vec<String> {
    offer_parts(dedup_key)
        .map(|(_, ids)| {
            ids.split(',')
                .filter(|i| !i.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Looks at which helpers `host` has and what version each reports, and records it. Asks nothing
/// of a helper but its version.
pub fn refresh_installed(
    host: &dyn crate::agent_host::HostBackend,
    db: &Database,
) -> Result<Vec<HelperReport>> {
    let found = service::detect(host, &catalog::all_programs())?;
    for helper in catalog::CATALOG {
        let installed = helper.programs.iter().any(|p| found.contains(*p));
        hq_db::helper_status::record(db, host.name(), helper.id, installed, None, None)?;
    }
    service::record_versions(host, db, &found);
    catalog::CATALOG
        .iter()
        .map(|helper| service::report(db, host.name(), helper))
        .collect()
}

/// The offers to make now: for each connected computer that answers, one inbox item that installs
/// the catalog's helpers it lacks when approved. HQ looks at each computer on every pass, so a
/// computer that connects is read (versions included) within half an hour. An offer is made once
/// for a set of missing helpers: a dismissed one does not come back, and neither does one for a
/// subset of what was already offered, so installing one helper by hand never re-asks about the
/// rest.
pub fn offers(db: &Database) -> Result<Vec<ValueItem>> {
    let mut items = Vec::new();
    for host in crate::agent_host::all_hosts()? {
        if host.version().is_err() {
            continue;
        }
        let reports = refresh_installed(host.as_ref(), db)?;
        let missing: Vec<&catalog::Helper> = catalog::CATALOG
            .iter()
            .zip(&reports)
            .filter(|(_, r)| !r.installed)
            .map(|(h, _)| h)
            .collect();
        let ids: Vec<&str> = missing.iter().map(|h| h.id).collect();
        if ids.is_empty() || already_offered(db, host.name(), &ids)? {
            continue;
        }
        items.push(offer_item(host.name(), &missing, &reports));
    }
    Ok(items)
}

fn offer_item(host: &str, missing: &[&catalog::Helper], reports: &[HelperReport]) -> ValueItem {
    let place = match host {
        hq_core::config::NATIVE_HOST => "the computer HQ runs on",
        named => named,
    };
    let names = |hs: Vec<&str>| hs.join(", ");
    let lacking = names(missing.iter().map(|h| h.title).collect());
    let there = names(
        reports
            .iter()
            .filter(|r| r.installed)
            .map(|r| r.title.as_str())
            .collect(),
    );
    let mut body = format!(
        "HQ can set up {lacking} on {place}. HQ installs each with the vendor's own installer and opens the sign-in page on that computer; you only sign in."
    );
    if missing.iter().any(|h| catalog::sign_in_by_hand(h)) {
        body.push_str(" Claude Code and GitHub Copilot sign in inside their own screen, so for those you open the program once and sign in there.");
    }
    if !there.is_empty() {
        body.push_str(&format!(" Already there: {there}."));
    }
    body.push_str(" Approve to start. You will not be asked again for each one.");
    let ids: Vec<&str> = missing.iter().map(|h| h.id).collect();
    ValueItem::new(
        OFFER_SOURCE,
        ValueKind::ActionNeeded,
        format!("Set up {lacking} on {place}"),
        body,
    )
    .with_dedup_key(format!("{OFFER_KEY_PREFIX}{host}:{}", ids.join(",")))
    .owner_only(true)
}

/// Whether an offer for `host` that covered every one of `ids` was ever left in the inbox, answered,
/// dismissed or expired: the owner said no once, and a half-hourly task must not ask again.
fn already_offered(db: &Database, host: &str, ids: &[&str]) -> Result<bool> {
    let keys: Vec<String> = db.with_conn(|c| {
        let mut stmt = c.prepare(
            "SELECT dedup_key FROM value_items WHERE dedup_key LIKE 'helper-setup-offer:%'",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<Vec<String>>>()?)
    })?;
    Ok(keys.iter().any(|k| {
        offer_host(k) == Some(host) && {
            let offered = offer_helpers(k);
            offered.is_empty() || ids.iter().all(|i| offered.iter().any(|o| o == i))
        }
    }))
}

pub struct HelperSetupTool {
    db: Arc<Database>,
}

impl HelperSetupTool {
    pub fn new(db: Arc<Database>) -> Self {
        Self { db }
    }

    fn status(&self) -> Result<Value> {
        let known = service::known(&self.db)?;
        fail_stale_runs(&self.db);
        let runs = hq_db::helper_status::latest_runs(&self.db)?;
        let hosts: Vec<Value> = crate::agent_host::native_host_names()
            .into_iter()
            .map(|name| {
                let rows = known.get(&name).cloned().unwrap_or_default();
                json!({ "host": name, "checked": !rows.is_empty(), "helpers": rows,
                        "runs": runs.iter().filter(|r| r.host == name).collect::<Vec<_>>() })
            })
            .collect();
        let catalog: Vec<Value> = catalog::CATALOG
            .iter()
            .map(|h| json!({ "id": h.id, "title": h.title, "about": h.blurb, "free": h.free_note }))
            .collect();
        Ok(json!({
            "hosts": hosts,
            "catalog": catalog,
            "next": "A helper is ready when it is installed and signed in. `setup` installs what is missing and opens each sign-in on that computer; the owner approves it once. HQ does the rest, and the owner only signs in on each vendor's own page.",
        }))
    }
}

#[async_trait]
impl HqTool for HelperSetupTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "Coding helpers on the owner's computer(s): which are installed and signed in, and setting up the helpers (Claude Code, Codex, Copilot, Cursor, Antigravity). `status` reads what HQ last saw (no changes, no approval). `check` looks again at one computer now. `setup` installs what is missing and starts each sign-in on that computer; `install` and `login` do one half. These change the computer, so the owner approves the call once, and nothing else is asked per helper. The commands are fixed by HQ; you only choose the computer (`host`, optional when one is connected) and which helpers (`helpers`, default all). It returns at once and works in the background: the owner sees sign-in pages open on that computer and gets an inbox note when it ends. Offer this when no helper is ready, when a helper is not installed, or when a job needs one."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["status", "check", "setup", "install", "login"], "default": "status" },
                "host": { "type": "string", "description": "The computer; leave out when only one is connected" },
                "helpers": { "type": "array", "items": { "type": "string", "enum": catalog::CATALOG.iter().map(|h| h.id).collect::<Vec<_>>() },
                             "description": "Which helpers; leave out for all" }
            }
        })
    }
    fn category(&self) -> &str {
        "harness"
    }
    async fn execute(&self, args: Value) -> Result<Value> {
        let action = match arg_str(&args, "action").as_str() {
            "" => "status".to_string(),
            other => other.to_string(),
        };
        if action == "status" {
            return self.status();
        }
        let ids: Vec<String> = args
            .get("helpers")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(|v| v.as_str().map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let named = arg_str(&args, "host");
        let host = if named.is_empty() {
            blocking(only_reachable_host).await??
        } else {
            let name = named.clone();
            blocking(move || crate::agent_host::host(Some(&name))).await??
        };
        match action.as_str() {
            "check" => {
                let db = self.db.clone();
                let helpers = service::pick(&ids)?;
                let name = host.name().to_string();
                let reports = blocking(move || {
                    helpers
                        .into_iter()
                        .map(|h| service::check(host.as_ref(), &db, h))
                        .collect::<Result<Vec<_>>>()
                })
                .await??;
                Ok(json!({ "host": name, "helpers": reports }))
            }
            a if changes_computer(a) => {
                let name = host.name().to_string();
                let titles = start((*self.db).clone(), host, a, &ids)?;
                Ok(json!({
                    "started": true, "host": name, "helpers": titles,
                    "tell_the_owner": format!("Setting up {} on {name}. Pages to sign in will open on that computer; the owner only has to sign in on each one. This takes a few minutes. Look at `helper_setup` status to follow it.", titles.join(", ")),
                }))
            }
            other => bail!("unknown action '{other}'"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_old_running_run_is_failed() {
        let db = Database::open_memory().unwrap();
        let old = hq_db::helper_status::start_run(&db, "laptop", "codex", "install").unwrap();
        let fresh = hq_db::helper_status::start_run(&db, "laptop", "cursor", "install").unwrap();
        let aged = chrono::Utc::now().timestamp() - STALE_AFTER_SECS - 60;
        db.with_conn(|c| {
            c.execute(
                "UPDATE helper_setup_runs SET started_at = ?2 WHERE id = ?1",
                rusqlite::params![old, aged],
            )?;
            Ok(())
        })
        .unwrap();
        fail_stale_runs(&db);
        let state = |id| {
            hq_db::helper_status::latest_runs(&db)
                .unwrap()
                .into_iter()
                .find(|r| r.id == id)
                .unwrap()
                .state
        };
        assert_eq!(state(old), "failed");
        assert_eq!(state(fresh), "running");
    }

    #[test]
    fn an_offer_names_its_computer_and_helpers_in_its_key() {
        assert_eq!(offer_host("helper-setup-offer:laptop"), Some("laptop"));
        assert_eq!(
            offer_host("helper-setup-offer:laptop:codex,cursor"),
            Some("laptop")
        );
        assert_eq!(offer_host("helper-setup-offer:"), None);
        assert_eq!(offer_host("owner-approval:web:t1:bash:abc"), None);
        assert_eq!(
            offer_helpers("helper-setup-offer:laptop:codex,cursor"),
            ["codex", "cursor"]
        );
        assert!(offer_helpers("helper-setup-offer:laptop").is_empty());
    }

    fn leave(db: &Database, key: &str, dismiss: bool) {
        let item = ValueItem::new(OFFER_SOURCE, ValueKind::ActionNeeded, "t", "b")
            .with_dedup_key(key.to_string());
        hq_db::value_items::insert(db, &item).unwrap();
        if dismiss {
            hq_db::value_items::dismiss_by_id(db, &item.id).unwrap();
        }
    }

    #[test]
    fn a_dismissed_offer_is_never_made_again_for_what_it_covered() {
        let db = Database::open_memory().unwrap();
        assert!(!already_offered(&db, "laptop", &["codex", "cursor"]).unwrap());
        leave(
            &db,
            "helper-setup-offer:laptop:codex,cursor,claude-code",
            true,
        );
        assert!(already_offered(&db, "laptop", &["codex", "cursor"]).unwrap());
        // Installing one by hand does not bring the offer back for the rest.
        assert!(already_offered(&db, "laptop", &["cursor"]).unwrap());
        // A helper that was not part of it is a new offer, and another computer is its own.
        assert!(!already_offered(&db, "laptop", &["codex", "antigravity"]).unwrap());
        assert!(!already_offered(&db, "laptop-2", &["codex"]).unwrap());
        // An older offer carried no helpers and meant all of them.
        leave(&db, "helper-setup-offer:desk", false);
        assert!(already_offered(&db, "desk", &["claude-code", "antigravity"]).unwrap());
    }

    #[test]
    fn looking_at_a_computer_records_what_is_there_and_its_versions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        // Every program is "found", so no setup command (which a scripted host cannot run) is needed.
        let found = serde_json::to_string(&catalog::all_programs()).unwrap();
        let script = format!(
            r#"#!/bin/sh
case "$1" in
  programs) echo '{{"found":{found}}}' ;;
  exec) case "$2" in
    *claude*) echo '{{"program":"/h/.local/bin/claude","exit_code":0,"stdout":"2.1.7 (Claude Code)","stderr":"","duration_ms":3}}' ;;
    *) echo '{{"program":"/h/.local/bin/other","exit_code":1,"stdout":"","stderr":"boom","duration_ms":3}}' ;;
  esac ;;
  *) exit 1 ;;
esac
"#
        );
        let path = dir.path().join("scripted-host");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        let host = crate::agent_host::scripted::ScriptedHost::new(path).without_binary_preflight();
        let db = Database::open_memory().unwrap();
        let reports = refresh_installed(&host, &db).unwrap();
        let by = |id: &str| reports.iter().find(|r| r.helper == id).unwrap();
        assert!(by("claude-code").installed);
        assert_eq!(
            by("claude-code").version.as_deref(),
            Some("2.1.7 (Claude Code)")
        );
        assert!(
            by("claude-code")
                .message
                .contains("Claude Code (2.1.7 (Claude Code)) is installed"),
            "{}",
            by("claude-code").message
        );
        // Installed, but it would not say (exit 1): no version, and nothing is made up.
        assert!(by("codex").installed && by("codex").version.is_none());
        assert!(by("cursor").installed && by("cursor").version.is_none());
    }

    #[test]
    fn an_offer_says_what_is_missing_and_what_is_already_there() {
        let claude = catalog::find("claude-code").unwrap();
        let codex = catalog::find("codex").unwrap();
        let there = HelperReport {
            helper: "codex".into(),
            title: "Codex (codex-cli 0.9.0)".into(),
            installed: true,
            signed_in: None,
            version: Some("codex-cli 0.9.0".into()),
            ready: false,
            message: String::new(),
        };
        let item = offer_item("laptop", &[claude], &[there]);
        assert_eq!(item.title, "Set up Claude Code on laptop");
        assert!(
            item.body.contains("Already there: Codex (codex-cli 0.9.0)"),
            "{}",
            item.body
        );
        assert!(item.body.contains("sign in inside their own screen"));
        assert_eq!(
            item.dedup_key.as_deref(),
            Some("helper-setup-offer:laptop:claude-code")
        );
        let here = offer_item(hq_core::config::NATIVE_HOST, &[codex], &[]);
        assert_eq!(here.title, "Set up Codex on the computer HQ runs on");
        assert_eq!(
            here.dedup_key.as_deref(),
            Some("helper-setup-offer:native:codex")
        );
        assert!(
            !offer_item("laptop", &[codex], &[])
                .body
                .contains("own screen")
        );
    }

    #[test]
    fn the_approval_text_comes_from_the_catalog_and_only_for_changing_actions() {
        let all = describe(&json!({"action": "setup"})).unwrap();
        for h in catalog::CATALOG {
            assert!(all.contains(h.title), "{all}");
        }
        let login = describe(&json!({"action": "login", "helpers": ["codex"]})).unwrap();
        assert!(
            login.contains("sign-in") && !login.contains("installers"),
            "{login}"
        );
        assert!(describe(&json!({"action": "status"})).is_none());
        assert!(describe(&json!({"action": "setup", "helpers": ["nope"]})).is_none());
    }

    #[test]
    fn a_setup_leaves_one_note_that_names_the_computer_plainly() {
        let db = Database::open_memory().unwrap();
        let off = || Err(anyhow::anyhow!("That computer did not answer."));
        for _ in 0..2 {
            announce(&db, "native", Ok(vec![off(), off()]));
        }
        announce(&db, "laptop", Ok(vec![off()]));
        let open =
            hq_db::value_items::list_by_state(&db, hq_core::types::ValueState::Pending).unwrap();
        assert_eq!(open.len(), 2, "{open:?}");
        let here = open
            .iter()
            .find(|i| i.title.contains("HQ runs on"))
            .unwrap();
        assert_eq!(
            here.title,
            "Helper setup on the computer HQ runs on finished, none ready yet"
        );
        assert_eq!(here.body, "That computer did not answer.");
    }
}
