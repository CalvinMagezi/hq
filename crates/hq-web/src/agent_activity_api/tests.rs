use super::*;
use hq_db::Database;
use hq_db::ledger::{Entry, Kind, SubjectKind};

const TRACE: &str = "0af7651916cd43dd8448eb211c80319c";

fn db() -> Database {
    Database::open_memory().unwrap()
}

struct Call<'a> {
    kind: Kind,
    actor: &'a str,
    client: Option<&'a str>,
    tool: &'a str,
    subject: Option<(SubjectKind, &'a str)>,
    ok: bool,
    detail: Option<Value>,
}

impl<'a> Call<'a> {
    fn write(actor: &'a str, tool: &'a str) -> Self {
        Self {
            kind: Kind::Write,
            actor,
            client: None,
            tool,
            subject: None,
            ok: true,
            detail: None,
        }
    }

    fn open(actor: &'a str, tool: &'a str) -> Self {
        Self {
            kind: Kind::Open,
            ..Self::write(actor, tool)
        }
    }

    fn task(mut self, id: &'a str) -> Self {
        self.subject = Some((SubjectKind::Task, id));
        self
    }

    fn note(mut self, path: &'a str) -> Self {
        self.subject = Some((SubjectKind::Note, path));
        self
    }

    fn client(mut self, client: &'a str) -> Self {
        self.client = Some(client);
        self
    }

    fn add(self, c: &Connection) {
        ledger::append(
            c,
            &Entry {
                kind: self.kind,
                actor: self.actor,
                agent_session: None,
                client: self.client,
                trace_id: TRACE,
                span_id: "b7ad6b7169203331",
                parent_span_id: None,
                batch_id: None,
                tool: Some(self.tool),
                subject: self.subject,
                ok: self.ok,
                detail: self.detail,
            },
        )
        .unwrap();
    }
}

fn status(c: &Connection, actor: &str, task: &str, before: &str, after: &str) {
    let mut call = Call::write(actor, "task_update").task(task);
    call.kind = Kind::FieldChanged;
    call.detail = Some(json!({ "field": "status", "before": before, "after": after }));
    call.add(c);
}

/// A task made the ordinary way, as (id, display id).
fn task(c: &Connection, title: &str) -> (String, String) {
    tasks::create_initiative(c, "in-a", "personal", None, "Work", "work", "WRK").unwrap();
    let t = tasks::create_task(
        c,
        "task-1",
        "in-a",
        &tasks::NewTask {
            title,
            created_by: "owner",
            ..tasks::NewTask::default()
        },
    )
    .unwrap();
    (t.id, t.display_id)
}

fn read(c: &Connection, who: Option<&str>) -> Activity {
    let q = ActivityQuery {
        since: Some("1h".into()),
        who: who.map(str::to_string),
        ..ActivityQuery::default()
    };
    activity(c, &q, 900).unwrap()
}

#[test]
fn one_entry_per_agent_and_task_with_plain_before_and_after() {
    let db = db();
    db.with_conn(|c| {
        let (id, display) = task(c, "Fix the pump");
        let key = principals::create(c, "gemini", "google", "cli-remote", "agent")?.principal;
        // One write names it by id, the field rows by display id: still one entry.
        Call::open(&key.id, "task_get").task(&id).add(c);
        Call::write(&key.id, "task_update").task(&id).add(c);
        status(c, &key.id, &display, "to_do", "in_progress");
        status(c, &key.id, &display, "in_progress", "complete");

        let a = read(c, None);
        assert_eq!(a.things.len(), 1);
        let t = &a.things[0];
        assert_eq!(t.kind, "task");
        assert_eq!(t.title, "Fix the pump");
        assert_eq!(t.target.as_deref(), Some(display.as_str()));
        assert_eq!(t.opened, 1);
        assert_eq!(t.steps.len(), 1);
        assert_eq!(t.steps[0].tool, "task_update");
        // Two moves read as one: where it began and where it ended.
        assert_eq!(t.changes.len(), 1);
        assert_eq!(t.changes[0].before, "to_do");
        assert_eq!(t.changes[0].after, "complete");

        assert_eq!(a.who.len(), 1);
        assert_eq!(a.who[0].agent.name, "gemini");
        assert_eq!(a.who[0].agent.via, "key");
        assert_eq!((a.who[0].changed, a.who[0].opened), (1, 0));
        Ok(())
    })
    .unwrap();
}

#[test]
fn the_filter_shows_one_agent_and_still_lists_the_others() {
    let db = db();
    db.with_conn(|c| {
        Call::write("env:full", "vault_write_note")
            .note("Notebooks/plan.md")
            .client("codex/1.2")
            .add(c);
        Call::open("env:full", "vault_read")
            .note("Notebooks/plan.md")
            .client("claude-code/2.0")
            .add(c);

        let all = read(c, None);
        // Two programs on the same shared key are two agents.
        assert_eq!(all.who.len(), 2);
        assert_eq!(all.things.len(), 2);

        let one = read(c, Some("env:full|codex"));
        assert_eq!(one.who.len(), 2);
        assert_eq!(one.things.len(), 1);
        assert_eq!(one.things[0].title, "plan");
        assert_eq!(one.things[0].target.as_deref(), Some("Notebooks/plan.md"));
        assert_eq!(one.things[0].via, "shared_key");
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_refusal_is_shown_and_does_not_count_as_a_change() {
    let db = db();
    db.with_conn(|c| {
        let mut call = Call::write("env:notes", "vault_delete").note("_system/a.md");
        call.ok = false;
        call.detail = Some(json!({ "error": "that folder is read-only" }));
        call.add(c);

        let a = read(c, None);
        assert_eq!(a.things[0].failed, 1);
        assert_eq!(
            a.things[0].error.as_deref(),
            Some("that folder is read-only")
        );
        assert_eq!((a.who[0].changed, a.who[0].failed), (0, 1));
        Ok(())
    })
    .unwrap();
}

#[test]
fn searches_are_counted_and_heartbeats_are_left_out() {
    let db = db();
    db.with_conn(|c| {
        let mut search = Call::open("env:full", "vault_search");
        search.kind = Kind::Search;
        search.add(c);
        Call::write("env:full", "task_heartbeat").add(c);
        Call::write("env:full", "reminder_create").add(c);

        let a = read(c, None);
        assert_eq!(a.who[0].searched, 1);
        assert_eq!(a.things.len(), 1);
        assert_eq!(a.things[0].kind, "tool");
        assert_eq!(a.things[0].steps[0].tool, "reminder_create");
        Ok(())
    })
    .unwrap();
}

#[test]
fn a_task_held_now_is_listed_with_its_holder() {
    let db = db();
    db.with_conn(|c| {
        let (id, _) = task(c, "Write the report");
        let key = principals::create(c, "codex", "openai", "cli-local", "agent")?.principal;
        tasks::claim(
            c,
            &id,
            &tasks::LeaseIdentity {
                actor: &key.id,
                ..tasks::LeaseIdentity::default()
            },
            900,
            false,
        )?;
        let a = read(c, None);
        assert_eq!(a.working.len(), 1);
        assert_eq!(a.working[0].name, "codex");
        assert_eq!(a.working[0].who, key.id);
        assert_eq!(a.working[0].title, "Write the report");
        assert!(a.working[0].since.ends_with('Z'));
        Ok(())
    })
    .unwrap();
}

fn holder(actor: impl FnOnce(&Connection) -> String) -> (String, &'static str) {
    let db = db();
    db.with_conn(|c| {
        let actor = actor(c);
        let (id, _) = task(c, "Leased work");
        let who = tasks::LeaseIdentity {
            actor: &actor,
            ..tasks::LeaseIdentity::default()
        };
        tasks::claim(c, &id, &who, 900, false)?;
        let mut a = read(c, None);
        let w = a.working.remove(0);
        Ok((w.name, w.via))
    })
    .unwrap()
}

#[test]
fn a_holder_named_through_a_key_or_a_connection_reads_as_that_name() {
    let keyed = holder(|c| {
        let key = principals::create(c, "codex", "openai", "cli-local", "agent")
            .unwrap()
            .principal;
        format!("mcp:connector/{}", key.id)
    });
    assert_eq!(keyed, ("codex".to_string(), "key"));
    let connected = holder(|_| "mcp:connector/Claude".to_string());
    assert_eq!(connected, ("Claude".to_string(), "connection"));
}

#[test]
fn the_list_of_agents_leaves_out_revoked_keys() {
    let db = db();
    db.with_conn(|c| {
        let kept = principals::create(c, "codex", "openai", "cli-local", "agent")?.principal;
        let gone = principals::create(c, "old", "other", "other", "read")?.principal;
        principals::revoke(c, &gone.id)?;
        principals::pause(c, &kept.id)?;
        let list = agents(c)?;
        let keys = list["keys"].as_array().unwrap();
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0]["id"], kept.id.as_str());
        assert_eq!(keys[0]["paused"], true);
        // Nothing secret goes to the screen: no hash, only the hint.
        assert!(keys[0].get("key_hash").is_none());
        Ok(())
    })
    .unwrap();
}

/// Only the owner's screens call these: nothing in the tools, the agent or the MCP gateway names
/// them, so a paused agent cannot be resumed by a model.
#[test]
fn no_tool_or_mcp_route_reaches_resume() {
    const NAMES: [&str; 3] = ["/api/agents", "agent_activity_api", "principals::resume"];
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for krate in ["hq-tools/src", "hq-mcp/src", "hq-agent/src"] {
        let mut stack = vec![crates.join(krate)];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().filter_map(|e| e.ok()) {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().is_some_and(|e| e == "rs") {
                    let text = std::fs::read_to_string(&path).unwrap();
                    for name in NAMES {
                        assert!(!text.contains(name), "{} names {name}", path.display());
                    }
                }
            }
        }
    }
}
