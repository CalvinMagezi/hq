//! `hq host reload` end to end: the real host binary replaces itself and the programs in its
//! terminals keep running, with their screen, their input and their way to report.
#![cfg(unix)]

use hq_host::Client;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(60);
const POLL: Duration = Duration::from_millis(50);

struct Served {
    child: Child,
    dir: PathBuf,
    log: PathBuf,
    _home: tempfile::TempDir,
}

impl Drop for Served {
    fn drop(&mut self) {
        // SIGTERM, so the host takes its terminals down with it.
        let _ = Command::new("kill")
            .arg(self.child.id().to_string())
            .status();
        let _ = self.child.wait();
    }
}

fn hq() -> &'static str {
    env!("CARGO_BIN_EXE_hq")
}

/// Waits until `check` answers, and fails with `what` when it never does.
fn until<T>(what: &str, mut check: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + WAIT;
    loop {
        if let Some(found) = check() {
            return found;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(POLL);
    }
}

fn serve() -> Served {
    let home = tempfile::tempdir().unwrap();
    let dir = home.path().join("run");
    let log = home.path().join("host.log");
    let out = std::fs::File::create(&log).unwrap();
    let child = Command::new(hq())
        .args(["host", "serve", "--allow-unsandboxed", "--dir"])
        .arg(&dir)
        .env("HOME", home.path())
        .env_remove("HQ_CONFIG_PATH")
        .env_remove("HQ_VAULT_PATH")
        .stdin(Stdio::null())
        .stdout(out.try_clone().unwrap())
        .stderr(out)
        .spawn()
        .unwrap();
    let served = Served {
        child,
        dir,
        log,
        _home: home,
    };
    until("the host", || Client::connect(&served.dir).ok());
    served
}

fn call(dir: &Path, method: &str, params: Value) -> Value {
    Client::connect(dir)
        .unwrap()
        .call(method, params)
        .unwrap_or_else(|e| panic!("{method}: {e:?}"))
}

fn screen(dir: &Path, name: &str) -> String {
    let read = call(
        dir,
        "agent.read",
        json!({ "name": name, "source": "recent" }),
    );
    read["text"].as_str().unwrap().to_string()
}

fn wait_for_text(dir: &Path, name: &str, wanted: &str) -> String {
    until(wanted, || {
        Some(screen(dir, name)).filter(|s| s.contains(wanted))
    })
}

fn type_line(dir: &Path, name: &str, line: &str) {
    call(
        dir,
        "agent.send_text",
        json!({ "name": name, "text": format!("{line}\r") }),
    );
}

/// Reloads and waits for the new image to say what it kept.
fn reload(served: &Served, times_before: usize) {
    let answer = call(&served.dir, "host.reload", json!({}));
    assert_eq!(answer["reloading"], true, "{answer}");
    until("the new image", || {
        let log = std::fs::read_to_string(&served.log).unwrap_or_default();
        (log.matches("running terminals").count() > times_before).then_some(())
    });
    until("the new socket", || Client::connect(&served.dir).ok());
}

#[test]
fn terminals_keep_running_while_the_host_replaces_itself() {
    let served = serve();
    let dir = served.dir.clone();
    // A loop that answers lines, and on `report` runs the hook a coding agent would.
    let payload = r#"{"hook_event_name":"UserPromptSubmit","session_id":"after-reload"}"#;
    let script = format!(
        "i=0; while [ $i -lt 100 ]; do echo history-$i; i=$((i+1)); done; echo pid=$$; \
         while IFS= read -r line; do case \"$line\" in \
         report) printf '%s' '{payload}' | '{}' host report; echo reported;; \
         quit) exit 7;; *) echo \"got-$line\";; esac; done",
        hq()
    );
    let spawned = call(
        &dir,
        "agent.spawn",
        json!({ "name": "helper", "argv": ["sh", "-c", script], "cwd": std::env::temp_dir(),
                "agent": "claude", "resume_argv": ["sh", "-c", "echo started-again; sleep 60"],
                "rows": 24, "cols": 80 }),
    );
    let pid = spawned["pid"].as_u64().unwrap();
    wait_for_text(&dir, "helper", &format!("pid={pid}"));
    // One that ended before the reload stays readable after it.
    call(
        &dir,
        "agent.spawn",
        json!({ "name": "finished", "argv": ["sh", "-c", "echo all-done"],
                "cwd": std::env::temp_dir() }),
    );
    call(
        &dir,
        "agent.wait",
        json!({ "name": "finished", "until": "exit" }),
    );
    let host_pid = call(&dir, "host.status", json!({}))["pid"].clone();

    for round in 0..2 {
        reload(&served, round);
        assert_eq!(call(&dir, "host.status", json!({}))["pid"], host_pid);
        let info = call(&dir, "agent.get", json!({ "name": "helper" }));
        assert_eq!(info["pid"].as_u64(), Some(pid), "{info}");
        assert_eq!(info["status"], "running", "{info}");
        assert_eq!(info["resumable"], true, "{info}");
        let text = screen(&dir, "helper");
        assert!(text.contains("history-0"), "scrollback kept: {text}");
        assert!(!text.contains("started-again"), "{text}");
        type_line(&dir, "helper", &format!("round{round}"));
        wait_for_text(&dir, "helper", &format!("got-round{round}"));
    }

    // The pane's own token still reaches the host.
    type_line(&dir, "helper", "report");
    until("the hook's report", || {
        let info = call(&dir, "agent.get", json!({ "name": "helper" }));
        (info["agent_session_id"] == "after-reload").then_some(())
    });
    assert!(screen(&dir, "finished").contains("all-done"));

    // The new image still learns that its programs end, and with what.
    type_line(&dir, "helper", "quit");
    let ended = call(
        &dir,
        "agent.wait",
        json!({ "name": "helper", "until": "exit" }),
    );
    assert_eq!(ended["exit_code"], 7, "{ended}");
}
