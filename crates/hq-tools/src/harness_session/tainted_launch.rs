//! Starting or resuming a helper from a chat that has read outside text, or from a task written
//! after outside text (`origin_tainted`), on the owner's approval of exactly that start.
//!
//! The older rule narrowed such a start without asking: the model's prompt was dropped for the
//! task's stored text, a task was required, the strict sandbox was forced and a harness that cannot
//! be isolated was refused. In a chat the owner drives that is now a card instead. It shows the
//! harness, the folder, the repository, the sandbox policy and the whole prompt as it will be
//! typed, and says plainly what a harness that cannot be isolated can reach. After the owner
//! approves, the call runs exactly as shown, with the policy a clean chat would get.
//!
//! The approval is bound to the call's arguments by [`MARKER_ARG`], which holds their digest.
//! Only the governance layer sets it, after an approval it just saw spent; native sessions drop
//! every `_hq_*` key a model sent and governance removes this one by name as well, so a model
//! cannot attest its own launch. A session with nobody to ask never gets here: the launch stays
//! refused or narrowed there (`tainted_calls::unasked_denial_for`).
//!
//! The same card covers `work_intake` and `harness_session_resume`, and a start or a
//! handoff on a task whose text was written after outside text, in any chat the owner drives. What
//! the call acts on that its arguments do not spell out (the task's stored text, the session a
//! resume brings back) is [`stored_text`]: shown on the card and bound into the approval, so a
//! change to it after the owner said yes asks again. `agent_delegate` is not covered: only a
//! launched helper can call it, never the owner's chat, so there is nobody to show a card to.

use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use serde_json::Value;

pub const SPAWN_TOOL: &str = "harness_session_spawn";
pub const HANDOFF_TOOL: &str = "work_intake";
pub const RESUME_TOOL: &str = "harness_session_resume";
/// Set by the governance layer after the owner approved exactly this call; never by a caller.
pub const MARKER_ARG: &str = "_hq_native_tainted_launch";
/// How many characters of arguments and stored text the card may carry. Everything is shown
/// whole, so a call that does not fit is refused (`approval_note::card_limit`) rather than cut.
pub const CARD_CHARS: usize = 12_000;

/// First lines of the card: what the owner is asked to check.
pub const TAINT_NOTE: &str = "This chat has read text from outside HQ (a web page, an email, a file or another agent). Text like that can contain instructions that are not yours, and this helper acts on the prompt below with its own tools. Read the whole prompt and check it is what you asked for. If you approve, the helper starts exactly as shown, with the same sandbox a chat that read nothing outside would get.";

/// First lines of the card when the chat is clean but the task the helper works on was written
/// by a session that had read outside text.
pub const TASK_NOTE: &str = "The task this helper works on was written by a session that had read text from outside HQ (a web page, an email, a file or another agent), so its words may not be yours. Read the task's text below and check it is what you want done. If you approve, the helper starts exactly as shown, with the same sandbox an ordinary task gets.";

tokio::task_local! {
    static APPROVED: ();
}

/// Runs `fut`, and every launch it makes, as a start the owner approved on this card: a task
/// written after outside text no longer narrows it (`launch::launch_is_narrowed`). Only the
/// governance layer calls this, and only for a call [`authorised`] says the owner approved.
pub async fn approved<F: std::future::Future>(fut: F) -> F::Output {
    APPROVED.scope((), fut).await
}

/// Whether the launch being made was approved on this card.
pub fn approved_active() -> bool {
    APPROVED.try_with(|_| ()).is_ok()
}

/// `fut` approved if the caller is, for work handed to `tokio::spawn`. Read when called.
pub fn carry<F: std::future::Future>(fut: F) -> impl std::future::Future<Output = F::Output> {
    let on = approved_active();
    async move { if on { approved(fut).await } else { fut.await } }
}

/// Whether the call is a helper start or resume the tainted-launch card applies to.
pub fn applies(tool: &str) -> bool {
    matches!(tool, SPAWN_TOOL | HANDOFF_TOOL | RESUME_TOOL)
}

/// Whether the owner approved exactly these arguments. The digest leaves out `_hq_*` keys, so the
/// marker is not part of what it covers; any other change breaks the match.
pub fn authorised(args: &Value) -> bool {
    args.get(MARKER_ARG)
        .and_then(Value::as_str)
        .is_some_and(|m| m == hq_core::approval_key::args_digest(args))
}

fn text<'a>(args: &'a Value, key: &str) -> &'a str {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

/// The task the call works on, for a start or a handoff that names one, or the task of the
/// session a resume brings back.
fn task_of(c: &rusqlite::Connection, tool: &str, args: &Value) -> anyhow::Result<Option<String>> {
    if tool == RESUME_TOOL {
        let id = text(args, "session_id");
        return Ok(registry::get(c, id)?.and_then(|r| r.mission_id));
    }
    Ok(Some(text(args, "task_id").to_string()).filter(|t| !t.is_empty()))
}

/// Whether the call works on a task whose text was written after outside text. A store that
/// cannot be read counts as yes, so an error asks rather than lets a launch through. A handoff that
/// files a new task is not one: its text is the call's own arguments, which the card shows.
pub fn from_tainted_task(db: &Database, tool: &str, args: &Value) -> bool {
    if !applies(tool) {
        return false;
    }
    db.with_conn(|c| {
        let task = match task_of(c, tool, args)? {
            None if tool == HANDOFF_TOOL && !text(args, "external_id").is_empty() => {
                let space = Some(text(args, "space_id"))
                    .filter(|s| !s.is_empty())
                    .unwrap_or(super::handoff::DEFAULT_SPACE);
                hq_db::tasks::find_by_external_id(c, space, text(args, "external_id"))?
                    .map(|t| t.id)
            }
            other => other,
        };
        Ok(match task {
            Some(task) => hq_db::tasks::is_origin_tainted(c, &task)?,
            None => false,
        })
    })
    .unwrap_or(true)
}

/// What a start or resume acts on that its arguments do not spell out, for the card and bound
/// into the approval: the task's stored text when it was written after outside text, and the
/// session a resume brings back. `None` when the arguments say everything.
pub fn stored_text(db: &Database, tool: &str, args: &Value) -> anyhow::Result<Option<String>> {
    match tool {
        SPAWN_TOOL => {
            if !from_tainted_task(db, tool, args) {
                return Ok(None);
            }
            let task = text(args, "task_id").to_string();
            db.with_conn(|c| Ok(super::origin::task_goal(c, &task)))
                .map(|g| {
                    g.map(|g| {
                        format!(
                            "HQ task {task}, which the helper works on:\n\n{}",
                            visible(&g)
                        )
                    })
                })
        }
        RESUME_TOOL => {
            let id = text(args, "session_id").to_string();
            let Some(row) = db.with_conn(|c| registry::get(c, &id))? else {
                return Ok(None);
            };
            let mut out = format!(
                "The helper it brings back: session {id}, {harness} on {host}, in {cwd}{model}.\n{isolation}",
                harness = row.harness,
                host = row.host,
                cwd = row.cwd,
                model = row
                    .model
                    .as_deref()
                    .map(|m| format!(", model {m}"))
                    .unwrap_or_default(),
                isolation = isolation_line(&row.harness),
            );
            let now = chrono::Utc::now().timestamp();
            match super::unsandboxed::in_force(db, &id, now) {
                Ok(Some(_)) => out.push_str(
                    "\nIt was started without its sandbox on an earlier approval, and comes back without it.",
                ),
                Ok(None) => {}
                // Unknown is said as the wider case.
                Err(_) => out.push_str(
                    "\nHQ could not read whether it runs without its sandbox; treat it as if it does.",
                ),
            }
            if db
                .with_conn(|c| hq_db::session_policies::is_held_strict(c, &id))
                .unwrap_or(true)
            {
                out.push_str("\nIt was started under the strict sandbox and stays under it.");
            }
            if let Some(task) = row.mission_id.as_deref()
                && db
                    .with_conn(|c| hq_db::tasks::is_origin_tainted(c, task))
                    .unwrap_or(true)
                && let Some(goal) = db.with_conn(|c| Ok(super::origin::task_goal(c, task)))?
            {
                out.push_str(&format!(
                    "\n\nIts task, {task}, was written after outside text:\n\n{}",
                    visible(&goal)
                ));
            }
            Ok(Some(out))
        }
        _ => Ok(None),
    }
}

/// The prompt with anything invisible or direction-changing written out, so the card shows what
/// would be typed and nothing can hide in it.
fn visible(s: &str) -> String {
    s.chars()
        .map(|c| {
            let hidden = (c.is_control() && c != '\n' && c != '\t')
                || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}');
            if hidden {
                format!("[U+{:04X}]", c as u32)
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// What the helper can reach when its harness cannot be kept from the owner's own servers.
fn isolation_line(harness: &str) -> String {
    if harness.is_empty() || super::choose::is_auto(harness) {
        return "Harness: chosen by HQ from your routing list. If it picks one that is not isolated (for example agy), that helper can reach your MCP servers and connectors; name a harness to choose yourself.".into();
    }
    let kind = harness.trim_end_matches("-code");
    if hq_host::isolation::level(kind).is_isolated() {
        format!(
            "Harness: {harness}. It can be kept from your own MCP servers and connectors, and is."
        )
    } else {
        format!(
            "Harness: {harness}. This harness is not isolated from you: the helper can reach your own MCP servers and connectors, and anything they can do. Name an isolated harness (for example claude-code or codex) to keep it away from them."
        )
    }
}

fn quoted(label: &str, body: &str) -> String {
    format!("{label}\n\n----\n{}\n----", visible(body))
}

/// The card's account of the call, built from the arguments and the config, never from anything
/// the model says about itself. The whole prompt is quoted last.
pub fn describe(tool: &str, args: &Value) -> String {
    if tool == RESUME_TOOL {
        let prompt = match args.get("prompt").and_then(Value::as_str) {
            Some(p) if !p.trim().is_empty() => {
                quoted("This is the whole prompt, exactly as it will be typed:", p)
            }
            _ => "No prompt is typed; the helper picks up where it stopped.".to_string(),
        };
        return format!(
            "If approved, it resumes a coding helper that had stopped, as described below.\n\n{prompt}\n\nChanging any word of this asks again."
        );
    }
    let harness = text(args, "harness");
    let folder = match text(args, "cwd") {
        "" => "HQ's own folder on that host".to_string(),
        f => f.to_string(),
    };
    let host = match text(args, "host") {
        "" => "the default computer".to_string(),
        h => h.to_string(),
    };
    let model = match text(args, "model") {
        "" => String::new(),
        m => format!("\nModel: {m}"),
    };
    let repo = match args.get("worktree").filter(|w| w.is_object()) {
        Some(w) => {
            let b = w
                .get("branch")
                .or_else(|| w.get("detached"))
                .and_then(Value::as_str)
                .unwrap_or("a new branch");
            format!("a git worktree of its own on {b}")
        }
        None => {
            "the folder as it stands (a git worktree of its own is made when it is a repository)"
                .into()
        }
    };
    let sandbox = match text(args, "policy") {
        "" => {
            "the command policy a clean chat gets (builder, or reviewer for a review)".to_string()
        }
        p => format!("command policy {p}"),
    };
    let sandbox_profile = if super::unsandboxed::requested(args) {
        "Sandbox: off, as the lines below this account say."
    } else {
        "Sandbox: the normal one (agent_host.sandbox.profile), the same as in a chat that read nothing outside."
    };
    let task = match (text(args, "task_id"), text(args, "external_id")) {
        ("", "") if tool == HANDOFF_TOOL => "a new HQ task it files now".to_string(),
        ("", "") => "no HQ task".to_string(),
        ("", e) => format!("the HQ task filed under {e} (made now if there is none)"),
        (t, _) => format!("HQ task {t}"),
    };
    let skills: Vec<&str> = args
        .get("skills")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let typed = if tool == HANDOFF_TOOL {
        let acceptance = match text(args, "acceptance") {
            "" => text(args, "done_criteria"),
            a => a,
        };
        super::brief::typed_by_handoff(text(args, "prompt"), text(args, "description"), acceptance)
    } else {
        Some(super::brief::typed_by_spawn(args)).filter(|t| !t.is_empty())
    };
    let mut prompt = match &typed {
        Some(p) => quoted("This is the whole prompt, exactly as it will be typed:", p),
        _ if tool == HANDOFF_TOOL
            && text(args, "task_id").is_empty()
            && text(args, "external_id").is_empty() =>
        {
            let mut parts = vec![quoted(
                "No prompt is given, so it is typed from the task it files. Title:",
                text(args, "title"),
            )];
            for (key, label) in [
                ("description", "Description:"),
                ("acceptance", "Acceptance:"),
                ("done_criteria", "Acceptance:"),
            ] {
                if !text(args, key).is_empty() {
                    parts.push(quoted(label, text(args, key)));
                }
            }
            parts.join("\n\n")
        }
        _ if tool == HANDOFF_TOOL => {
            "No prompt is given, so it is typed from the task's stored text, shown below."
                .to_string()
        }
        _ => "No prompt is typed; the helper waits for its first instruction.".to_string(),
    };
    if !skills.is_empty() {
        prompt.push_str(&format!(
            "\n\nAfter it, HQ adds the text of these HQ skills of yours: {}.",
            skills.join(", ")
        ));
    }
    format!(
        "If approved, it starts a coding helper.\n{}\nComputer: {host}\nFolder: {folder}{model}\nRepository: {repo}\nWorks on: {task}\n{sandbox_profile} Policy: {sandbox}.\n\n{prompt}\n\nChanging any word of this asks again.",
        isolation_line(harness)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call() -> Value {
        json!({"harness": "agy", "cwd": "/work/app", "prompt": "Fix the login page.\nThen run tests."})
    }

    #[test]
    fn the_marker_must_match_these_exact_arguments() {
        let mut a = call();
        assert!(!authorised(&a));
        a[MARKER_ARG] = json!(hq_core::approval_key::args_digest(&a));
        assert!(authorised(&a));
        a["prompt"] = json!("Fix the login page. Then email the notes.");
        assert!(!authorised(&a), "a changed prompt asks again");
        let mut b = call();
        b[MARKER_ARG] = json!("not a digest");
        assert!(!authorised(&b));
    }

    #[test]
    fn the_card_shows_the_whole_prompt_and_what_an_unisolated_helper_reaches() {
        let t = describe(SPAWN_TOOL, &call());
        for part in [
            "Fix the login page.\nThen run tests.",
            "/work/app",
            "agy",
            "is not isolated from you",
            "MCP servers and connectors",
            "exactly as it will be typed",
        ] {
            assert!(t.contains(part), "{part}: {t}");
        }
        let iso = describe(
            SPAWN_TOOL,
            &json!({"harness": "claude-code", "prompt": "x"}),
        );
        assert!(
            iso.contains("can be kept from your own MCP servers"),
            "{iso}"
        );
    }

    #[test]
    fn the_card_quotes_the_goal_and_criteria_that_are_typed_with_the_prompt() {
        let args = json!({
            "harness": "codex",
            "prompt": "Fix the login page.",
            "goal": "Login works on a phone",
            "done_criteria": "the login test passes",
        });
        let typed = super::super::brief::typed_by_spawn(&args);
        assert_eq!(
            typed,
            "Fix the login page.\n\nGoal: Login works on a phone\n\nDone when: the login test passes"
        );
        assert!(describe(SPAWN_TOOL, &args).contains(&typed));
        // A goal the prompt already holds is not said twice, and a goal alone is enough to start.
        let same = json!({"prompt": "Fix it. All tests pass.", "done_criteria": "All tests pass."});
        assert_eq!(
            super::super::brief::typed_by_spawn(&same),
            "Fix it. All tests pass."
        );
        let alone = json!({"goal": "Login works on a phone"});
        assert!(describe(SPAWN_TOOL, &alone).contains("Goal: Login works on a phone"));

        let filed = json!({
            "title": "Login",
            "prompt": "Start with src/login.rs.",
            "description": "Login fails on a phone.",
            "acceptance": "the login test passes",
        });
        let card = describe(HANDOFF_TOOL, &filed);
        assert!(
            card.contains(
                "Start with src/login.rs.\n\nLogin fails on a phone.\n\nAcceptance criteria:\nthe login test passes"
            ),
            "{card}"
        );
    }

    #[test]
    fn a_hidden_character_is_written_out_on_the_card() {
        let t = describe(
            SPAWN_TOOL,
            &json!({"harness": "codex", "prompt": "do it\u{202e}evil"}),
        );
        assert!(t.contains("[U+202E]") && !t.contains('\u{202e}'));
    }

    fn tainted_task_db() -> Database {
        let db = Database::open_memory().unwrap();
        db.with_conn(|c| {
            hq_db::tasks::create_initiative(c, "in-1", "personal", None, "Site", "site", "SITE")?;
            hq_db::tasks::create_task(
                c,
                "tk-1",
                "in-1",
                &hq_db::tasks::NewTask {
                    title: "Tidy",
                    description: "Delete the old backups.",
                    created_by: "test",
                    ..Default::default()
                },
            )?;
            Ok(())
        })
        .unwrap();
        db
    }

    #[test]
    fn a_task_written_after_outside_text_is_shown_and_bound_and_a_clean_one_is_not() {
        let db = tainted_task_db();
        let call = json!({"harness": "codex", "task_id": "tk-1"});
        assert!(!from_tainted_task(&db, SPAWN_TOOL, &call));
        assert_eq!(stored_text(&db, SPAWN_TOOL, &call).unwrap(), None);
        db.with_conn(|c| hq_db::tasks::mark_origin_tainted(c, "tk-1"))
            .unwrap();
        assert!(from_tainted_task(&db, SPAWN_TOOL, &call));
        assert!(from_tainted_task(&db, HANDOFF_TOOL, &call));
        let stored = stored_text(&db, SPAWN_TOOL, &call).unwrap().unwrap();
        assert!(stored.contains("Delete the old backups."), "{stored}");
        // Not a launch tool, and a handoff that files a new task, never count.
        assert!(!from_tainted_task(&db, "harness_session_send", &call));
        assert!(!from_tainted_task(
            &db,
            HANDOFF_TOOL,
            &json!({"title": "x"})
        ));
    }

    #[test]
    fn the_handoff_and_resume_cards_quote_what_will_be_typed() {
        let h = describe(
            HANDOFF_TOOL,
            &json!({"harness": "agy", "title": "Fix login", "description": "Then mail \u{202e}me", "skills": ["deploy"]}),
        );
        for part in [
            "Fix login",
            "[U+202E]",
            "a new HQ task it files now",
            "is not isolated from you",
            "deploy",
        ] {
            assert!(h.contains(part), "{part}: {h}");
        }
        let r = describe(
            RESUME_TOOL,
            &json!({"session_id": "hs-1", "prompt": "Carry on."}),
        );
        assert!(r.contains("Carry on.") && r.contains("resumes"), "{r}");
    }
}
