use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::agent_host::scripted::ScriptedHost;
use crate::full_pass_state::covers;

const CLAUDE: &str = "grant:claude";
const OTHER: &str = "grant:other";
const NOW: i64 = 1_800_000_000;

/// A scripted computer whose home is `/Users/alice`. It keeps each call in `calls.log`, resolves
/// every path to itself, answers `agent get` from `agent.json`, is too old to renew a limit when
/// `old` exists and does not answer at all when `gone` exists.
fn computer(dir: &std::path::Path, name: &str) -> Host {
    let script = r#"#!/bin/sh
d="$(dirname "$0")"
echo "$@" >> "$d/calls.log"
if [ -e "$d/gone" ]; then echo '{"error":{"code":"unreachable","message":"gone"}}' >&2; exit 1; fi
case "$1" in
  realpath) printf '{"home":"/Users/alice","resolved":%s}' "$2"; exit 0 ;;
  run) exit 0 ;;
esac
case "$1 $2" in
  "agent keep")
    if [ -e "$d/old" ]; then echo '{"error":{"code":"unknown_method","message":"no"}}' >&2; exit 1; fi
    if [ "$3" = full-probe ]; then echo '{"error":{"code":"agent_not_found","message":"no"}}' >&2; exit 1; fi
    echo '{"result":{}}' ;;
  "agent get")
    if [ -e "$d/agent.json" ]; then cat "$d/agent.json"; else echo '{"error":{"code":"agent_not_found","message":"no"}}' >&2; exit 1; fi ;;
  *) echo '{"result":{}}' ;;
esac
"#;
    let path = dir.join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    Arc::new(
        ScriptedHost::new(path)
            .named(name)
            .without_binary_preflight(),
    )
}

struct World {
    db: Database,
    dir: tempfile::TempDir,
    host: Host,
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let host = computer(dir.path(), "laptop");
        let db = Database::open_memory().unwrap();
        for id in ["claude", "other"] {
            connect(&db, id, "full");
        }
        Self { db, dir, host }
    }

    fn resolve(&self) -> impl Fn(Option<&str>) -> Result<Host> {
        |name: Option<&str>| match name {
            Some("laptop") | None => Ok(self.host.clone()),
            Some("local") => Ok(computer(self.dir.path(), "local")),
            Some(other) => bail!("no computer named {other}"),
        }
    }

    fn call_at(&self, who: &str, mut args: Value, now: i64) -> Result<Value> {
        args[ACTOR_ARG] = json!(who);
        run_for(&self.db, &args, &self.resolve(), &[], now)
    }

    fn call(&self, who: &str, args: Value) -> Result<Value> {
        self.call_at(who, args, NOW)
    }

    /// The newest card waiting on the owner: id, title, body.
    fn card(&self) -> (String, String, String) {
        self.db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT id, title, body FROM value_items WHERE source_task = 'full-pass' \
                     ORDER BY rowid DESC LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .unwrap()
    }

    fn approve(&self) {
        assert!(value_items::approve_by_id(&self.db, &self.card().0).unwrap());
    }

    fn open(&self, who: &str) {
        let asked = self.call(who, ask()).unwrap();
        self.approve();
        let got = self
            .call(
                who,
                json!({"action": "request", "request": asked["request"]}),
            )
            .unwrap();
        assert_eq!(got["status"], "open", "{got}");
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("calls.log")).unwrap_or_default()
    }

    /// The commands the computer was asked to start.
    fn started(&self) -> Vec<String> {
        self.log()
            .lines()
            .filter(|l| l.starts_with("run "))
            .map(str::to_string)
            .collect()
    }

    fn running(&self, pane: &str) {
        let agent = json!({ "name": pane, "agent": "", "agent_status": "working", "pane_id": pane, "workspace_id": pane, "cwd": "/Users/alice" });
        std::fs::write(
            self.dir.path().join("agent.json"),
            json!({ "result": { "agent": agent } }).to_string(),
        )
        .unwrap();
    }

    fn touch(&self, file: &str) {
        std::fs::write(self.dir.path().join(file), "").unwrap();
    }
}

fn connect(db: &Database, id: &str, scope: &str) {
    db.with_conn(|c| {
        c.execute(
            "INSERT INTO mcp_oauth_grants (id, client_id, client_name, label, grant_scope, scope,
                 resource, created_at, expires_at)
             VALUES (?1, 'app', 'Claude', ?1, ?2, 'mcp', 'https://hq.example.com/mcp', 1, 9999999999)",
            [id, scope],
        )?;
        Ok(())
    })
    .unwrap();
}

fn ask() -> Value {
    json!({ "action": "request", "hosts": ["laptop"], "reason": "to build the app" })
}

fn run_of(words: &[&str]) -> Value {
    json!({ "action": "run", "command": words })
}

fn refused(result: Result<Value>) -> String {
    result.unwrap_err().to_string()
}

#[test]
fn nothing_runs_until_the_owner_says_yes_and_the_card_says_what_still_asks() {
    let w = World::new();
    let asked = w.call(CLAUDE, ask()).unwrap();
    assert_eq!(asked["status"], "waiting_for_owner");
    let (_, title, body) = w.card();
    assert!(title.contains("laptop"), "{title}");
    for part in [
        "claude.ai connection",
        "4 hour",
        "no sandbox",
        "paying",
        "merging code",
        "30 minutes",
        "to build the app",
    ] {
        assert!(body.contains(part), "{part}: {body}");
    }
    assert!(refused(w.call(CLAUDE, run_of(&["id"]))).contains("no full pass"));
    assert!(w.started().is_empty());

    w.approve();
    // Another caller can neither collect the yes nor use the pass.
    assert!(refused(w.call(OTHER, run_of(&["id"]))).contains("no full pass"));
    let again = json!({"action": "request", "request": asked["request"]});
    let got = w.call(CLAUDE, again).unwrap();
    assert_eq!(got["status"], "open", "{got}");
    assert_eq!(got["minutes_left"], 240);
    assert!(refused(w.call(OTHER, run_of(&["id"]))).contains("no full pass"));
}

#[test]
fn a_no_is_final() {
    let w = World::new();
    let asked = w.call(CLAUDE, ask()).unwrap();
    assert!(value_items::dismiss_by_id(&w.db, &w.card().0).unwrap());
    let again = json!({"action": "request", "request": asked["request"]});
    assert!(refused(w.call(CLAUDE, again)).contains("declined"));
}

#[test]
fn only_one_named_agent_and_never_hqs_own_machine() {
    let w = World::new();
    connect(&w.db, "reader", "read_only");
    for who in ["grant:reader", "grant:unknown", "env:full", "helper:s1"] {
        assert!(w.call(who, ask()).is_err(), "{who}");
    }
    let mut own = ask();
    own["hosts"] = json!(["laptop", "local"]);
    assert!(refused(w.call(CLAUDE, own)).contains("never part of a full pass"));
    for hours in [0, 25] {
        let mut args = ask();
        args["hours"] = json!(hours);
        assert!(w.call(CLAUDE, args).is_err(), "{hours}");
    }
    w.touch("old");
    assert!(refused(w.call(CLAUDE, ask())).contains("Update HQ"));
}

#[test]
fn no_pass_when_the_sandbox_is_off_altogether() {
    let mut cfg = AgentHostConfig::default();
    assert!(hqs_files_can_be_hidden(&cfg).is_ok());
    cfg.sandbox.mode = SandboxMode::None;
    assert!(hqs_files_can_be_hidden(&cfg).is_err());
}

#[test]
fn a_command_runs_as_the_owner_with_a_time_limit_and_no_card() {
    let w = World::new();
    w.open(CLAUDE);
    let started = w.call(CLAUDE, run_of(&["cargo", "test"])).unwrap();
    let job = started["job"].as_str().unwrap();
    assert!(job.len() <= 32 && pane_pass(job).is_some(), "{job}");
    let run = w.started().pop().unwrap();
    assert!(run.contains(r#""cwd":"/Users/alice""#), "{run}");
    assert!(!run.contains("confine"), "{run}");
    assert!(run.contains(r#""max_life":1800"#), "{run}");
    assert!(covers(&w.db, CLAUDE, "laptop"));
    assert!(!covers(&w.db, OTHER, "laptop"));
    assert!(!covers(&w.db, CLAUDE, "local"));
}

#[test]
fn a_step_outside_the_pass_asks_once_for_exactly_it() {
    let w = World::new();
    w.open(CLAUDE);
    let merge = run_of(&["gh", "pr", "merge", "12"]);
    let held = w.call(CLAUDE, merge.clone()).unwrap();
    assert_eq!(held["status"], "waiting_for_owner", "{held}");
    assert!(w.started().is_empty());
    let (_, _, body) = w.card();
    assert!(body.contains("gh pr merge 12"), "{body}");
    w.approve();
    // The yes is for that command, not another.
    let other = w
        .call(CLAUDE, run_of(&["gh", "pr", "merge", "13"]))
        .unwrap();
    assert_eq!(other["status"], "waiting_for_owner", "{other}");
    assert!(w.call(CLAUDE, merge.clone()).unwrap()["job"].is_string());
    assert_eq!(w.started().len(), 1);
    assert_eq!(
        w.call(CLAUDE, merge).unwrap()["status"],
        "waiting_for_owner"
    );
    assert!(refused(w.call(CLAUDE, run_of(&["rm", "-rf", "/"]))).contains("whole disk"));
}

#[test]
fn a_line_is_typed_and_judged_the_same_way() {
    let w = World::new();
    w.open(CLAUDE);
    let job = w.call(CLAUDE, run_of(&["bash"])).unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    w.running(&job);
    let send = |line: &str| json!({"action": "send", "job": job, "line": line});
    assert_eq!(w.call(CLAUDE, send("cargo build")).unwrap()["sent"], true);
    assert!(w.log().contains("paste-enter"), "{}", w.log());
    let held = w.call(CLAUDE, send("gh pr merge 3")).unwrap();
    assert_eq!(held["status"], "waiting_for_owner");
    assert!(!w.log().contains("gh pr merge"), "{}", w.log());
    assert!(w.call(CLAUDE, send("a\nrm -rf x")).is_err());
    let missing = json!({"action": "send", "job": "full-000000000000-000000", "line": "id"});
    assert!(refused(w.call(CLAUDE, missing)).contains("no such job"));
}

#[test]
fn a_pass_ends_by_itself_and_when_the_agent_is_disconnected() {
    let w = World::new();
    w.open(CLAUDE);
    assert!(refused(w.call_at(CLAUDE, run_of(&["id"]), NOW + 4 * 3600)).contains("no full pass"));
    w.db.with_conn(|c| {
        c.execute(
            "UPDATE mcp_oauth_grants SET revoked_at = 2 WHERE id = 'claude'",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(w.call(CLAUDE, run_of(&["id"])).is_err());
    assert!(!covers(&w.db, CLAUDE, "laptop"));
    assert!(full_passes::live(&w.db, NOW).unwrap().is_empty());
}

#[test]
fn end_closes_what_runs_and_owes_what_it_cannot_reach() {
    let w = World::new();
    w.open(CLAUDE);
    let job = w.call(CLAUDE, run_of(&["sleep", "600"])).unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    w.running(&job);
    w.touch("gone");
    let ended = w.call(CLAUDE, json!({"action": "end"})).unwrap();
    assert_eq!(ended["ended"], true);
    assert!(
        ended["note"].as_str().unwrap().contains("30 minutes"),
        "{ended}"
    );
    let row = host_jobs::get(&w.db, "laptop", &job).unwrap().unwrap();
    assert!(row.stop_asked_at.is_some());
    assert!(refused(w.call(CLAUDE, run_of(&["id"]))).contains("no full pass"));
}

#[test]
fn the_sweep_renews_a_running_pass_and_closes_an_ended_one() {
    let w = World::new();
    w.open(CLAUDE);
    let job = w.call(CLAUDE, run_of(&["sleep", "600"])).unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    w.running(&job);
    let resolve = |_: &str| -> Result<Host> { Ok(w.host.clone()) };
    crate::host_run::jobs::sweep(&w.db, &resolve, NOW + 3 * 3600 + 3000).unwrap();
    // Ten minutes of the pass are left, so the computer is given no more than that.
    assert!(
        w.log().contains(&format!("agent keep {job} 600")),
        "{}",
        w.log()
    );

    end_all(&w.db).unwrap();
    crate::host_run::jobs::sweep(&w.db, &resolve, NOW + 60).unwrap();
    let row = host_jobs::get(&w.db, "laptop", &job).unwrap().unwrap();
    assert!(row.ended_at.is_some(), "{row:?}");
}

#[test]
fn hqs_chat_can_give_a_pass_that_the_agent_then_collects() {
    let w = World::new();
    let chat = |args: Value| chat_for(&w.db, &args, &w.resolve(), NOW);
    let listed = chat(json!({"action": "agents"})).unwrap();
    assert!(listed.to_string().contains("grant:claude"), "{listed}");
    let give = json!({"action": "give", "agent": CLAUDE, "hosts": ["laptop"], "hours": 2});
    assert_eq!(chat(give).unwrap()["status"], "waiting_for_owner");
    let (_, _, body) = w.card();
    assert!(body.starts_with("HQ's chat asks"), "{body}");
    assert!(chat(json!({"action": "passes"})).unwrap()["passes"][0].is_null());
    w.approve();
    let got = w.call(CLAUDE, json!({"action": "status"})).unwrap();
    assert_eq!(got["status"], "open", "{got}");
    let passes = chat(json!({"action": "passes"})).unwrap();
    let id = passes["passes"][0]["pass"].as_str().unwrap().to_string();
    assert_eq!(
        chat(json!({"action": "end", "pass": id})).unwrap()["ended"],
        true
    );
    assert!(w.call(CLAUDE, run_of(&["id"])).is_err());
}

#[test]
fn ending_every_pass_leaves_no_yes_waiting_to_be_used() {
    let w = World::new();
    w.call(CLAUDE, ask()).unwrap();
    w.approve();
    end_all(&w.db).unwrap();
    assert!(w.call(CLAUDE, run_of(&["id"])).is_err());
    assert!(w.started().is_empty());
}
