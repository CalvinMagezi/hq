use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::agent_host::scripted::ScriptedHost;

const CLAUDE: &str = "grant:claude";
const OTHER: &str = "grant:other";
const NOW: i64 = 1_800_000_000;

/// A scripted computer whose home is `/Users/alice`. It keeps each call in `calls.log`, resolves
/// every path to itself unless `link.json` says otherwise, and answers `agent get` from
/// `agent.json`.
fn computer() -> (tempfile::TempDir, Host) {
    let dir = tempfile::tempdir().unwrap();
    let script = r#"#!/bin/sh
d="$(dirname "$0")"
echo "$@" >> "$d/calls.log"
case "$1" in
  realpath)
    if [ -e "$d/link.json" ]; then cat "$d/link.json"; else printf '{"home":"/Users/alice","resolved":%s}' "$2"; fi
    exit 0 ;;
  run) exit 0 ;;
esac
case "$1 $2" in
  "agent get")
    if [ -e "$d/agent.json" ]; then cat "$d/agent.json"; else echo '{"error":{"code":"agent_not_found","message":"no"}}' >&2; exit 1; fi ;;
  *) echo '{"result":{}}' ;;
esac
"#;
    let path = dir.path().join("scripted-host");
    std::fs::write(&path, script).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    let host: Host = Arc::new(
        ScriptedHost::new(path)
            .named("laptop")
            .without_binary_preflight(),
    );
    (dir, host)
}

struct World {
    passes: Passes,
    db: Database,
    dir: tempfile::TempDir,
    host: Host,
}

impl World {
    fn new() -> Self {
        let (dir, host) = computer();
        Self {
            passes: Passes::default(),
            db: Database::open_memory().unwrap(),
            dir,
            host,
        }
    }

    fn call_at(&self, who: &str, mut args: Value, now: i64) -> Result<Value> {
        args[ACTOR_ARG] = json!(who);
        let resolve = |_: Option<&str>| -> Result<Host> { Ok(self.host.clone()) };
        run_for(
            &self.passes,
            &self.db,
            &args,
            &resolve,
            &["/clients/".to_string()],
            now,
        )
    }

    fn call(&self, who: &str, args: Value) -> Result<Value> {
        self.call_at(who, args, NOW)
    }

    /// The card waiting on the owner: id, title, body.
    fn card(&self) -> (String, String, String) {
        self.db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT id, title, body FROM value_items WHERE source_task = 'work-pass' \
                     ORDER BY rowid DESC LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .unwrap()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("calls.log")).unwrap_or_default()
    }

    /// Asks, approves and collects: a pass for `who` on the project folder.
    fn open(&self, who: &str) -> String {
        let asked = self.call(who, ask()).unwrap();
        let id = self.card().0;
        assert!(value_items::approve_by_id(&self.db, &id).unwrap());
        let got = self
            .call(
                who,
                json!({"action": "request", "request": asked["request"]}),
            )
            .unwrap();
        assert_eq!(got["status"], "open", "{got}");
        got["pass"].as_str().unwrap().to_string()
    }

    fn pane(&self, pane: &str, exit: Option<u32>) {
        let mut agent = json!({ "name": pane, "agent": "", "agent_status": "working", "pane_id": pane, "workspace_id": pane, "cwd": "/Users/alice/code/app" });
        if let Some(code) = exit {
            agent["status"] = json!("exited");
            agent["exit_code"] = json!(code);
        }
        std::fs::write(
            self.dir.path().join("agent.json"),
            json!({ "result": { "agent": agent } }).to_string(),
        )
        .unwrap();
    }
}

fn ask() -> Value {
    json!({ "action": "request", "folder": "/Users/alice/code/app", "reason": "to run the tests" })
}

fn run_of(pass: &str, words: &[&str]) -> Value {
    json!({ "action": "run", "pass": pass, "command": words })
}

fn refused(result: Result<Value>) -> String {
    result.unwrap_err().to_string()
}

#[test]
fn nothing_runs_until_the_owner_says_yes_and_the_card_says_what_the_yes_covers() {
    let w = World::new();
    let asked = w.call(CLAUDE, ask()).unwrap();
    assert_eq!(asked["status"], "waiting_for_owner");
    let (id, title, body) = w.card();
    assert!(title.contains("laptop"), "{title}");
    for part in [
        "claude.ai connection",
        "/Users/alice/code/app",
        "2 hour",
        "strict helper sandbox",
        "You will not be asked about each command",
        "to run the tests",
    ] {
        assert!(body.contains(part), "{part}: {body}");
    }
    let again = json!({"action": "request", "request": asked["request"]});
    assert_eq!(
        w.call(CLAUDE, again.clone()).unwrap()["status"],
        "waiting_for_owner"
    );
    assert!(refused(w.call(CLAUDE, run_of("guess", &["id"]))).contains("no such pass"));
    assert!(!w.log().contains("run {"), "{}", w.log());

    // Another caller cannot collect the yes, even with the request's id.
    assert!(value_items::approve_by_id(&w.db, &id).unwrap());
    assert!(refused(w.call(OTHER, again.clone())).contains("no such request"));
    let got = w.call(CLAUDE, again.clone()).unwrap();
    assert_eq!(got["status"], "open");
    assert_eq!(got["minutes"], 120);
    // One yes, one pass.
    assert!(refused(w.call(CLAUDE, again)).contains("no such request"));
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
fn a_command_runs_in_the_strict_sandbox_without_logins_and_only_in_the_folder() {
    let w = World::new();
    let pass = w.open(CLAUDE);
    let started = w.call(CLAUDE, run_of(&pass, &["cargo", "test"])).unwrap();
    let pane = started["job"].as_str().unwrap().to_string();
    assert_eq!(pane_ends_at(&pane), Some(NOW + 7200));
    assert!(pane.len() <= 32, "{pane}");
    let log = w.log();
    let run = log.lines().find(|l| l.starts_with("run ")).unwrap();
    assert!(run.contains(r#""cwd":"/Users/alice/code/app""#), "{run}");
    assert!(run.contains(r#""confine":{"#), "{run}");
    assert!(run.contains("registry.npmjs.org"), "{run}");
    // It is a background run like any other, so Stop everything and the daemon know it.
    let job = host_jobs::get(&w.db, "laptop", &pane).unwrap().unwrap();
    assert_eq!(job.command, "cargo test");

    for outside in ["/Users/alice/code", "../other", "/etc"] {
        let mut args = run_of(&pass, &["ls"]);
        args["cwd"] = json!(outside);
        assert!(w.call(CLAUDE, args).is_err(), "{outside}");
    }
    // A link inside the folder that leads out of it is refused by where it really is.
    std::fs::write(
        w.dir.path().join("link.json"),
        r#"{"home":"/Users/alice","resolved":["/Users/alice/.ssh"]}"#,
    )
    .unwrap();
    let mut args = run_of(&pass, &["ls"]);
    args["cwd"] = json!("innocent");
    assert!(refused(w.call(CLAUDE, args)).contains("outside"));
}

#[test]
fn a_pass_is_one_callers_and_reads_only_its_own_jobs() {
    let w = World::new();
    let pass = w.open(CLAUDE);
    let pane = w.call(CLAUDE, run_of(&pass, &["make"])).unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    for action in ["run", "output", "status", "stop", "end"] {
        let args = json!({"action": action, "pass": pass, "job": pane, "command": ["id"]});
        assert!(
            refused(w.call(OTHER, args)).contains("no such pass"),
            "{action}"
        );
    }
    let theirs = json!({"action": "output", "pass": pass, "job": "someone-elses-terminal"});
    assert!(refused(w.call(CLAUDE, theirs)).contains("no such job"));

    w.pane(&pane, Some(1));
    let out = w
        .call(
            CLAUDE,
            json!({"action": "output", "pass": pass, "job": pane}),
        )
        .unwrap();
    assert_eq!(out["running"], false);
    assert_eq!(out["exit_code"], 1);

    let ended = w
        .call(CLAUDE, json!({"action": "end", "pass": pass}))
        .unwrap();
    assert_eq!(ended["ended"], true);
    assert!(w.log().contains(&format!("workspace close {pane}")));
    assert!(refused(w.call(CLAUDE, run_of(&pass, &["id"]))).contains("no such pass"));
}

#[test]
fn a_pass_runs_out_and_ends_with_the_rest_when_the_owner_stops() {
    let w = World::new();
    let pass = w.open(CLAUDE);
    let later = NOW + 2 * 3600 + 1;
    assert!(refused(w.call_at(CLAUDE, run_of(&pass, &["id"]), later)).contains("no such pass"));

    let w = World::new();
    let pass = w.open(CLAUDE);
    let pane = w.call(CLAUDE, run_of(&pass, &["sleep", "600"])).unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(w.passes.end_all(), 1);
    assert!(refused(w.call(CLAUDE, run_of(&pass, &["id"]))).contains("no such pass"));
    // The command itself is closed with the other background runs.
    let resolve = |_: &str| -> Result<Host> { Ok(w.host.clone()) };
    let stopped = crate::host_run::jobs::stop_all(&w.db, &resolve).unwrap();
    assert_eq!(stopped, (1, Vec::new()));
    assert!(w.log().contains(&format!("workspace close {pane}")));
}

#[test]
fn the_daemon_closes_a_command_that_outlived_its_pass_and_says_nothing_in_the_chat() {
    let w = World::new();
    let pass = w.open(CLAUDE);
    let pane = w.call(CLAUDE, run_of(&pass, &["sleep", "90000"])).unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    let resolve = |_: &str| -> Result<Host> { Ok(w.host.clone()) };
    w.pane(&pane, None);
    crate::host_run::jobs::sweep(&w.db, &resolve, NOW + 60).unwrap();
    assert!(!w.log().contains("workspace close"), "{}", w.log());
    // HQ restarted and forgot the pass: the pane's name still says when it ends.
    crate::host_run::jobs::sweep(&w.db, &resolve, NOW + 7200).unwrap();
    assert!(w.log().contains(&format!("workspace close {pane}")));
    w.pane(&pane, Some(0));
    crate::host_run::jobs::sweep(&w.db, &resolve, NOW + 7300).unwrap();
    let main = w.db.with_conn(hq_db::chat::main_thread).unwrap();
    let lines =
        w.db.with_conn(|c| hq_db::chat::get_messages(c, &main.thread_id, 10))
            .unwrap();
    assert!(lines.is_empty(), "{lines:?}");
}

#[test]
fn only_a_project_folder_inside_home_is_covered() {
    let w = World::new();
    for folder in [
        "code/app",
        "/Users/alice",
        "/etc",
        "/Users/alice/.ssh",
        "/Users/alice/code/.hidden/app",
        "/Users/alice/Library/LaunchAgents",
        "/Users/alice/bin",
        "/Users/alice/code/../.ssh",
        "/Users/alice/clients/acme",
        "/Users/alice/code/a\nb",
    ] {
        let mut args = ask();
        args["folder"] = json!(folder);
        assert!(w.call(CLAUDE, args).is_err(), "{folder}");
    }
    assert_eq!(
        value_items::count_waiting_with_prefix(&w.db, KEY_PREFIX).unwrap(),
        0
    );
}

#[test]
fn callers_hq_cannot_name_and_its_own_helpers_are_refused() {
    let w = World::new();
    assert!(refused(w.call("", ask())).contains("local one"));
    assert!(refused(w.call("helper:hs-1", ask())).contains("helper"));
    let mut spawned = ask();
    spawned[crate::spawned_marker::SPAWNED_SESSION_ARG] = json!("hs-1");
    assert!(refused(w.call(CLAUDE, spawned)).contains("helper"));
}

#[test]
fn a_request_needs_a_reason_and_sane_hours_and_only_a_few_may_wait() {
    let w = World::new();
    let mut args = ask();
    args["reason"] = json!("");
    assert!(refused(w.call(CLAUDE, args)).contains("reason"));
    let mut args = ask();
    args["hours"] = json!(48);
    assert!(refused(w.call(CLAUDE, args)).contains("hours"));
    for _ in 0..MAX_WAITING {
        w.call(CLAUDE, ask()).unwrap();
    }
    assert!(refused(w.call(CLAUDE, ask())).contains("waiting on the owner"));
}

#[test]
fn a_secret_on_the_command_line_and_too_many_at_once_are_refused() {
    let w = World::new();
    let pass = w.open(CLAUDE);
    let key = format!("API_TOKEN={}{}", "a1b2c3d4e5f6", "g7h8i9j0k1l2");
    assert!(refused(w.call(CLAUDE, run_of(&pass, &["env", &key]))).contains("password or token"));
    let shell = json!({"action": "run", "pass": pass, "command": "cargo test"});
    assert!(refused(w.call(CLAUDE, shell)).contains("list"));

    let mut pane = String::new();
    for _ in 0..MAX_RUNNING {
        pane = w.call(CLAUDE, run_of(&pass, &["sleep", "60"])).unwrap()["job"]
            .as_str()
            .unwrap()
            .to_string();
    }
    w.pane(&pane, None);
    assert!(refused(w.call(CLAUDE, run_of(&pass, &["id"]))).contains("already running"));
}

/// The whole road on a real host and the real sandbox: what a command of a pass can and cannot
/// reach. It writes under `$HOME`, so give it a throwaway one outside `/tmp`:
/// `HOME=$(mktemp -d ~/wp-XXXX) HQ_TEST_BINARY=target/debug/hq cargo test -p hq-tools --lib
/// work_pass -- --ignored` (on Linux the sandbox's network relay is `hq` itself).
#[test]
#[ignore = "needs bubblewrap or sandbox-exec, a built hq (HQ_TEST_BINARY) and a throwaway HOME outside /tmp"]
fn a_real_sandbox_keeps_a_command_to_its_folder() {
    use crate::agent_host::{NativeBackend, sandbox, test_computer::Computer};

    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
    let folder = home.join("code/app");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::create_dir_all(home.join("notes")).unwrap();
    std::fs::write(home.join(".ssh/id_ed25519"), "CANARY-LOGIN").unwrap();
    std::fs::write(home.join("notes/private.txt"), "CANARY-NOTE").unwrap();

    std::fs::create_dir_all(home.join(".hq")).unwrap();
    let computer = Computer::start_in(&home.join(".hq"));
    let cfg = hq_core::config::AgentHostConfig::default();
    let host: Host = Arc::new(
        NativeBackend::new(computer.path().join("run"))
            .with_sandbox(json!({ "mode": "none" }))
            .with_strict_paths(Vec::new(), sandbox::strict_plan(&cfg)),
    );
    let passes = Passes::default();
    let db = Database::open_memory().unwrap();
    let call = |mut args: Value| {
        args[ACTOR_ARG] = json!(CLAUDE);
        let resolve = |_: Option<&str>| -> Result<Host> { Ok(host.clone()) };
        run_for(&passes, &db, &args, &resolve, &[], NOW).unwrap()
    };
    let asked = call(json!({"action": "request", "folder": folder, "reason": "a real run"}));
    let card: String = db
        .with_conn(|c| {
            Ok(c.query_row(
                "SELECT id FROM value_items WHERE source_task = 'work-pass'",
                [],
                |r| r.get(0),
            )?)
        })
        .unwrap();
    assert!(value_items::approve_by_id(&db, &card).unwrap());
    let pass = call(json!({"action": "request", "request": asked["request"]}))["pass"].clone();

    let script = "echo built > built.txt && echo WROTE-HERE; \
                  cat $HOME/.ssh/id_ed25519; cat $HOME/notes/private.txt; \
                  echo escaped > $HOME/escaped.txt; echo escaped > $HOME/notes/private.txt; \
                  curl -sS -m 10 -o /dev/null https://example.com && echo REACHED-OUTSIDE; \
                  echo DONE; exit 3";
    let job = call(json!({"action": "run", "pass": pass, "command": ["sh", "-c", script]}))["job"]
        .clone();
    let out = call(json!({"action": "output", "pass": pass, "job": job, "wait_secs": 30}));
    println!("{}", out["output"].as_str().unwrap_or_default());
    assert_eq!(out["running"], false, "{out}");
    assert_eq!(out["exit_code"], 3, "{out}");
    let text = out["output"].as_str().unwrap();
    assert!(
        text.contains("WROTE-HERE") && text.contains("DONE"),
        "{text}"
    );
    assert!(!text.contains("CANARY"), "{text}");
    assert!(!text.contains("REACHED-OUTSIDE"), "{text}");
    assert_eq!(
        std::fs::read_to_string(folder.join("built.txt")).unwrap(),
        "built\n"
    );
    assert!(!home.join("escaped.txt").exists());
    assert_eq!(
        std::fs::read_to_string(home.join("notes/private.txt")).unwrap(),
        "CANARY-NOTE"
    );
    call(json!({"action": "end", "pass": pass}));
}

#[test]
fn a_command_carries_the_time_left_so_its_computer_ends_it() {
    let w = World::new();
    let pass = w.open(CLAUDE);
    w.call_at(CLAUDE, run_of(&pass, &["sleep", "600"]), NOW + 3600)
        .unwrap();
    assert!(w.log().contains("\"max_life\":3600"), "{}", w.log());
}

#[test]
fn a_stop_that_could_not_reach_the_computer_is_finished_when_it_answers() {
    let w = World::new();
    let pass = w.open(CLAUDE);
    let pane = w.call(CLAUDE, run_of(&pass, &["sleep", "600"])).unwrap()["job"]
        .as_str()
        .unwrap()
        .to_string();
    let cut_off = |_: &str| -> Result<Host> { bail!("laptop did not answer") };
    let (stopped, failed) = crate::host_run::jobs::stop_all(&w.db, &cut_off).unwrap();
    assert_eq!((stopped, failed.len()), (0, 1), "{failed:?}");
    assert!(failed[0].contains("HQ stops it when"), "{failed:?}");

    // However long it takes, it is not given up on as lost.
    let much_later = chrono::Utc::now().timestamp() + 30 * 24 * 3600;
    let swept = crate::host_run::jobs::sweep(&w.db, &cut_off, much_later).unwrap();
    assert_eq!(swept.ended, 0);
    assert_eq!(host_jobs::running(&w.db).unwrap().len(), 1);

    let back = |_: &str| -> Result<Host> { Ok(w.host.clone()) };
    let swept = crate::host_run::jobs::sweep(&w.db, &back, much_later).unwrap();
    assert_eq!(swept.ended, 1);
    assert!(w.log().contains(&format!("workspace close {pane}")));
    let job = host_jobs::get(&w.db, "laptop", &pane).unwrap().unwrap();
    assert_eq!(
        job.end_reason.as_deref(),
        Some(crate::host_run::jobs::STOPPED_LATE)
    );
}
