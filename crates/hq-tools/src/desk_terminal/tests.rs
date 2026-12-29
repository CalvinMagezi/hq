use std::cell::RefCell;
use std::collections::HashMap;

use super::*;
use crate::agent_host::test_computer::Computer;

const CLAUDE: &str = "grant:claude";
const OTHER: &str = "grant:other";
const NOW: i64 = 1_800_000_000;

/// One computer called `laptop` whose desktop app has a terminal `t1` running `sh`.
struct World {
    db: Database,
    computer: Computer,
    opened: RefCell<Vec<String>>,
    seen: Seen,
    /// What each computer's desktop app says of its floors.
    floors: RefCell<HashMap<String, Value>>,
    /// A second computer, whose pane names are the same.
    air: Option<Computer>,
    /// Programs the shells of this computer find before any other.
    bin: tempfile::TempDir,
}

impl World {
    fn new() -> Self {
        let computer = Computer::desktop();
        computer.shell("t1", computer.path());
        Self {
            db: Database::open_memory().unwrap(),
            computer,
            opened: RefCell::new(Vec::new()),
            seen: Seen::default(),
            floors: RefCell::default(),
            air: None,
            bin: tempfile::tempdir().unwrap(),
        }
    }

    fn pass(&self, who: &str, args: Value) -> Result<Pass> {
        let desk = |name: &str| -> Result<Host> {
            match (name, &self.air) {
                ("laptop", _) => Ok(self.computer.host()),
                ("air", Some(air)) => Ok(air.host()),
                _ => bail!("{name} does not answer"),
            }
        };
        let look = |name: &str| {
            let floors = self.floors.borrow();
            floors.get(name).cloned().unwrap_or_default()
        };
        let open = |name: &str, pane: &str, _: Option<&str>, check: bool| -> Result<String> {
            if name != "laptop" {
                bail!("{name} does not answer");
            }
            if check {
                return Ok(String::new());
            }
            self.computer
                .shell_finding(pane, self.computer.path(), self.bin.path());
            self.opened.borrow_mut().push(pane.to_string());
            let info = self.computer.host().agent(pane)?.expect("just opened");
            Ok(info.cwd)
        };
        let computers = || {
            let air = self.air.as_ref().map(|_| "air".to_string());
            let mut all: Vec<String> = air.into_iter().collect();
            all.extend(["laptop".to_string(), "server".to_string()]);
            Ok(all)
        };
        let has = |_: &str, program: &str| Some(program != "copilot");
        let files_in = self.computer.path().display().to_string();
        let reach = Reach {
            desk: &desk,
            machine: &desk,
            open: &open,
            look: &look,
            has: &has,
            files_in: &files_in,
            computers: &computers,
        };
        Call {
            db: &self.db,
            who,
            name: "Claude".to_string(),
            reach: &reach,
            now: NOW,
            seen: &self.seen,
        }
        .run(&args)
    }

    fn call(&self, who: &str, args: Value) -> Result<Value> {
        match self.pass(who, args)? {
            Pass::Done(out) => Ok(out),
            Pass::Waits(_) => Ok(waiting()),
        }
    }

    /// The newest card: id, body.
    fn card(&self) -> (String, String) {
        self.db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT id, body FROM value_items WHERE source_task = 'desk-terminal' \
                     ORDER BY rowid DESC LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .unwrap()
    }

    fn cards(&self) -> i64 {
        self.db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT COUNT(*) FROM value_items WHERE source_task = 'desk-terminal'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .unwrap()
    }

    fn yes(&self) {
        let (id, _) = self.card();
        assert!(value_items::approve_by_id(&self.db, &id).unwrap());
    }
}

fn on(action: &str, pane: &str) -> Value {
    json!({ "action": action, "host": "laptop", "pane": pane, "reason": "Check the build." })
}

fn typed(pane: &str, text: &str) -> Value {
    let mut args = on("type", pane);
    args["text"] = json!(text);
    args
}

#[test]
fn one_yes_gives_one_agent_one_terminal_until_it_closes() {
    let w = World::new();
    let refused = w.call(CLAUDE, typed("t1", "echo early")).unwrap_err();
    assert!(refused.to_string().contains("no access"), "{refused}");
    assert_eq!(w.cards(), 0);

    let asked = w.call(CLAUDE, on("take", "t1")).unwrap();
    assert_eq!(asked["status"], "waiting_for_owner");
    let (_, body) = w.card();
    for said in [
        "t1",
        "laptop",
        "Check the build.",
        "will not be asked again",
    ] {
        assert!(body.contains(said), "{said} is not on the card: {body}");
    }
    assert!(w.call(CLAUDE, on("read", "t1")).is_err());

    w.yes();
    w.call(CLAUDE, on("take", "t1")).unwrap();
    for n in 1..4 {
        let out = w
            .call(CLAUDE, typed("t1", &format!("echo line-$(({n}+40))")))
            .unwrap();
        assert!(
            out["output"]
                .as_str()
                .unwrap()
                .contains(&format!("line-4{n}")),
            "{out}"
        );
    }
    let read = w.call(CLAUDE, on("read", "t1")).unwrap();
    assert!(
        read["output"].as_str().unwrap().contains("line-41"),
        "{read}"
    );
    assert_eq!(w.cards(), 1, "no card after the first");

    let other = w.call(OTHER, on("read", "t1")).unwrap_err();
    assert!(other.to_string().contains("no access"), "{other}");

    w.call(CLAUDE, typed("t1", "exit")).unwrap();
    let gone = w.call(CLAUDE, on("read", "t1")).unwrap_err();
    assert!(gone.to_string().contains("closed"), "{gone}");
    // A new terminal of the same name is another one.
    w.computer.shell("t1", w.computer.path());
    assert!(w.call(CLAUDE, on("read", "t1")).is_err());
}

#[test]
fn a_new_terminal_opens_only_after_the_yes_and_one_yes_opens_one() {
    let w = World::new();
    let start = json!({
        "action": "start", "host": "laptop", "command": "echo began-$((2+3))",
        "reason": "Run the tests."
    });
    assert_eq!(
        w.call(CLAUDE, start.clone()).unwrap()["status"],
        "waiting_for_owner"
    );
    assert!(w.opened.borrow().is_empty());
    let (_, body) = w.card();
    assert!(body.contains("echo began-$((2+3))"), "{body}");
    assert!(body.contains("your home folder"), "{body}");

    w.yes();
    let out = w.call(CLAUDE, start.clone()).unwrap();
    let pane = out["pane"].as_str().unwrap().to_string();
    assert!(pane.starts_with(hq_host::DESK_OPENED_PREFIX), "{out}");
    let read = w.call(CLAUDE, on("read", &pane)).unwrap();
    assert!(
        read["output"].as_str().unwrap().contains("echo began"),
        "{read}"
    );
    w.call(CLAUDE, typed(&pane, "echo more")).unwrap();
    assert_eq!(w.cards(), 1);

    let again = w.call(CLAUDE, start).unwrap();
    assert_eq!(again["status"], "waiting_for_owner");
    assert_eq!(w.opened.borrow().len(), 1);
    assert_eq!(w.cards(), 2);
}

#[test]
fn a_no_stands_and_taking_all_grants_back_voids_a_yes_that_was_not_used() {
    let w = World::new();
    w.call(CLAUDE, on("take", "t1")).unwrap();
    let (id, _) = w.card();
    assert!(value_items::dismiss_by_id(&w.db, &id).unwrap());
    let declined = w.call(CLAUDE, on("take", "t1")).unwrap_err();
    assert!(declined.to_string().contains("declined"), "{declined}");

    w.call(OTHER, on("take", "t1")).unwrap();
    w.yes();
    assert_eq!(end_all(&w.db).unwrap(), 0);
    let asked = w.call(OTHER, on("take", "t1")).unwrap();
    assert_eq!(asked["status"], "waiting_for_owner", "the old yes is void");

    w.yes();
    w.call(OTHER, on("take", "t1")).unwrap();
    assert_eq!(end_all(&w.db).unwrap(), 1);
    assert!(w.call(OTHER, on("read", "t1")).is_err());
}

#[test]
fn a_password_prompt_gets_no_typed_text_and_a_release_gives_the_terminal_back() {
    let w = World::new();
    w.call(CLAUDE, on("take", "t1")).unwrap();
    w.yes();
    w.call(CLAUDE, on("take", "t1")).unwrap();
    w.call(
        CLAUDE,
        typed("t1", "printf 'Password: '; read secret; echo done"),
    )
    .unwrap();
    let refused = w.call(CLAUDE, typed("t1", "guess")).unwrap_err();
    assert!(refused.to_string().contains("password"), "{refused}");
    let mut stop = on("keys", "t1");
    stop["keys"] = json!(["ctrl+c"]);
    w.call(CLAUDE, stop).unwrap();

    assert_eq!(
        w.call(CLAUDE, on("release", "t1")).unwrap()["released"],
        true
    );
    assert!(w.call(CLAUDE, on("read", "t1")).is_err());
}

#[test]
fn list_shows_what_is_allowed_and_bad_calls_file_no_card() {
    let w = World::new();
    let list = w.call(CLAUDE, json!({ "action": "list" })).unwrap();
    assert_eq!(list["terminals"][0]["pane"], "t1", "{list}");
    assert_eq!(list["terminals"][0]["allowed"], false);
    assert_eq!(list["did_not_answer"][0]["host"], "server");
    assert_eq!(
        list["did_not_answer"][0]["why"], "server does not answer",
        "{list}"
    );

    for bad in [
        on("take", "t9"),
        json!({ "action": "take", "host": "laptop", "pane": "t1" }),
        json!({ "action": "start", "host": "server", "reason": "r" }),
        json!({ "action": "start", "host": "laptop", "folder": "relative", "reason": "r" }),
        json!({ "action": "start", "host": "laptop", "command": "a\nb", "reason": "r" }),
    ] {
        assert!(w.call(CLAUDE, bad.clone()).is_err(), "{bad}");
    }
    assert_eq!(w.cards(), 0);
}

fn floor(name: &str, stale: bool, panes: Value) -> Value {
    json!({ "name": name, "stale": stale, "panes": panes, "panes_left_out": 0 })
}

/// Two computers that both have a `t1`, and a shell on the laptop that is on no floor.
fn two_computers() -> World {
    let mut w = World::new();
    let air = Computer::desktop();
    air.shell("t1", air.path());
    w.air = Some(air);
    w.computer.shell("t4", w.computer.path());
    let pane = |program: Value| json!([{ "pane": "t1", "tab": "b7", "agent": null, "state": "unknown", "for": "2m", "program": program }]);
    let mut floors = w.floors.borrow_mut();
    floors.insert(
        "laptop".into(),
        json!({ "spaces": [floor("billing", false, pane(json!("npm")))], "spaces_left_out": 0 }),
    );
    floors.insert(
        "air".into(),
        json!({ "spaces": [floor("notes", true, pane(Value::Null))], "spaces_left_out": 0 }),
    );
    drop(floors);
    w
}

#[test]
fn list_says_which_computer_and_floor_each_terminal_is_on() {
    let w = two_computers();
    let out = w.call(CLAUDE, json!({ "action": "list" })).unwrap();
    let rows = out["terminals"].as_array().unwrap();
    let ids: Vec<&str> = rows.iter().map(|r| r["id"].as_str().unwrap()).collect();
    // The computer in use first, and the shell nobody sees after what is on screen.
    assert_eq!(ids, ["laptop/t1", "laptop/t4", "air/t1"], "{out}");
    assert_eq!(rows[0]["floor"], "billing", "{out}");
    assert_eq!(rows[0]["tab"], 1, "{out}");
    assert_eq!(rows[0]["running"], "npm", "{out}");
    assert!(rows[0]["on_a_floor"].is_null(), "{out}");
    assert_eq!(rows[1]["on_a_floor"], false, "{out}");
    assert_eq!(rows[2]["floor"], "notes", "{out}");

    let laptop = &out["computers"][0];
    assert_eq!(laptop["host"], "laptop", "{out}");
    assert_eq!(laptop["desktop_app"], "open", "{out}");
    assert_eq!(laptop["floors"], 1, "{out}");
    assert_eq!(laptop["running_another_program"], 1, "{out}");
    assert_eq!(laptop["hidden_shells_on_no_floor"], 1, "{out}");
    assert_eq!(laptop["plain_shells"], 0, "{out}");
    let air = &out["computers"][1];
    assert!(
        air["desktop_app"].as_str().unwrap().starts_with("closed"),
        "{out}"
    );

    let found = w
        .call(CLAUDE, json!({ "action": "list", "find": "Billing NPM" }))
        .unwrap();
    assert_eq!(found["terminals"].as_array().unwrap().len(), 1, "{found}");
    assert_eq!(found["terminals"][0]["id"], "laptop/t1", "{found}");
}

#[test]
fn a_terminal_is_never_taken_on_a_guess_at_its_computer() {
    let w = two_computers();
    let take = |extra: Value| {
        let mut args = json!({ "action": "take", "reason": "Check the build." });
        for (k, v) in extra.as_object().unwrap() {
            args[k] = v.clone();
        }
        w.call(CLAUDE, args)
    };
    let both = take(json!({ "find": "t1" })).unwrap_err().to_string();
    assert!(
        both.contains("laptop/t1") && both.contains("air/t1"),
        "{both}"
    );
    let torn = take(json!({ "host": "laptop", "pane": "air/t1" })).unwrap_err();
    assert!(torn.to_string().contains("which you mean"), "{torn}");
    let wrong = take(json!({ "host": "air", "pane": "t1", "find": "billing" })).unwrap_err();
    assert!(wrong.to_string().contains("laptop/t1"), "{wrong}");
    assert_eq!(w.cards(), 0);

    let asked = take(json!({ "find": "billing" })).unwrap();
    assert_eq!(asked["status"], "waiting_for_owner");
    let (_, body) = w.card();
    for said in ["on laptop", "Floor \"billing\", tab 1 (t1)", "Running: npm"] {
        assert!(body.contains(said), "{said} is not on the card: {body}");
    }
    w.yes();
    let taken = take(json!({ "find": "billing" })).unwrap();
    assert_eq!(taken["id"], "laptop/t1", "{taken}");
    assert_eq!(taken["floor"], "billing", "{taken}");
    // The id alone says the computer.
    let out = w
        .call(
            CLAUDE,
            json!({ "action": "type", "pane": "laptop/t1", "text": "echo by-id" }),
        )
        .unwrap();
    assert_eq!(out["host"], "laptop", "{out}");

    take(json!({ "pane": "laptop/t4" })).unwrap();
    let (_, body) = w.card();
    assert!(body.contains("on no floor"), "{body}");
}

#[test]
fn helpers_and_unnamed_callers_are_refused_and_chat_needs_no_actor() {
    let db = Arc::new(Database::open_memory().unwrap());
    let outside = DeskTerminalTool::outside(db.clone());
    assert!(outside.caller(&json!({})).is_err());
    assert!(outside.caller(&json!({ ACTOR_ARG: "helper:abc" })).is_err());
    assert!(outside.caller(&json!({ ACTOR_ARG: CLAUDE })).is_ok());
    let chat = DeskTerminalTool::chat(db);
    assert_eq!(chat.caller(&json!({})).unwrap().0, "owner-chat");
    assert!(chat.requires_live_user_turn());
}

impl World {
    /// A stand-in for a coding tool: it reads the task it is given and writes the answer file.
    fn tool(&self, name: &str) {
        use std::os::unix::fs::PermissionsExt;
        let script = r#"#!/bin/sh
for a; do last="$a"; done
task=$(printf '%s' "$last" | sed 's/^Read the file \(.*\) and do the task in it\.$/\1/')
answer=$(printf '%s' "$task" | sed 's/desk-task-/desk-answer-/')
{ printf 'answer to: '; head -n 1 "$task"; } > "$answer"
"#;
        let path = self.bin.path().join(name);
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
}

fn task(tool: &str, task: &str) -> Value {
    json!({
        "action": "delegate", "host": "laptop", "tool": tool, "task": task,
        "reason": "Fix the build.",
    })
}

fn result_of(out: &Value) -> Value {
    json!({
        "action": "result", "host": "laptop", "pane": out["pane"], "task_id": out["task_id"],
        "wait_secs": 20,
    })
}

#[test]
fn one_yes_hands_a_task_over_and_brings_the_answer_back() {
    let w = World::new();
    w.tool("claude");
    let brief = "Count the tests.\n\nIt's the whole workspace; say `how many`.";
    let asked = w.call(CLAUDE, task("claude", brief)).unwrap();
    assert_eq!(asked["status"], "waiting_for_owner");
    let (_, body) = w.card();
    for said in [
        "claude",
        "Count the tests.",
        "say `how many`",
        "Fix the build.",
        "permission prompts off",
        "will not be asked again",
    ] {
        assert!(body.contains(said), "{said} is not on the card: {body}");
    }
    assert!(w.opened.borrow().is_empty());

    w.yes();
    let out = w.call(CLAUDE, task("claude", brief)).unwrap();
    assert_eq!(out["status"], "started");
    assert_eq!(w.opened.borrow().len(), 1);
    let done = w.call(CLAUDE, result_of(&out)).unwrap();
    assert_eq!(done["status"], "done", "{done}");
    assert_eq!(done["answer"], "answer to: Count the tests.\n");

    // The same terminal takes the next task with no card.
    let mut next = task("claude", "Now lint it.");
    next["pane"] = out["pane"].clone();
    let again = w.call(CLAUDE, next).unwrap();
    assert_eq!(again["status"], "started");
    assert_ne!(again["task_id"], out["task_id"]);
    let done = w.call(CLAUDE, result_of(&again)).unwrap();
    assert_eq!(done["answer"], "answer to: Now lint it.\n");
    assert_eq!(w.cards(), 1);

    // Another agent gets neither the answer nor the terminal, and Stop everything ends it.
    assert!(w.call(OTHER, result_of(&again)).is_err());
    end_all(&w.db).unwrap();
    assert!(w.call(CLAUDE, result_of(&again)).is_err());
}

#[test]
fn a_task_that_cannot_run_asks_nobody() {
    let w = World::new();
    let absent = w.call(CLAUDE, task("copilot", "Do it.")).unwrap_err();
    assert!(absent.to_string().contains("not installed"), "{absent}");
    assert!(w.call(CLAUDE, task("bash", "Do it.")).is_err());
    let secret = "Use the key sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF."; // gitleaks:allow
    let refused = w.call(CLAUDE, task("claude", secret)).unwrap_err();
    assert!(refused.to_string().contains("token"), "{refused}");
    let mut odd = task("claude", "Do it.");
    odd["model"] = json!("x; rm -rf ~");
    assert!(w.call(CLAUDE, odd).is_err());
    assert_eq!(w.cards(), 0);
    assert!(w.opened.borrow().is_empty());
}

#[test]
fn a_task_with_no_answer_yet_shows_the_screen() {
    let w = World::new();
    w.call(CLAUDE, on("take", "t1")).unwrap();
    w.yes();
    w.call(CLAUDE, on("take", "t1")).unwrap();
    let out = w
        .call(
            CLAUDE,
            json!({
                "action": "result", "host": "laptop", "pane": "t1",
                "task_id": "0123456789ab", "wait_secs": 0,
            }),
        )
        .unwrap();
    assert_eq!(out["status"], "working", "{out}");
    assert!(out["screen"].as_str().unwrap().contains("ready>"), "{out}");
}

#[test]
fn read_since_gives_only_what_changed() {
    let w = World::new();
    w.call(CLAUDE, on("take", "t1")).unwrap();
    w.yes();
    w.call(CLAUDE, on("take", "t1")).unwrap();
    w.call(CLAUDE, typed("t1", "echo first-$((40+1))")).unwrap();
    let first = w.call(CLAUDE, on("read", "t1")).unwrap();
    assert!(first["output"].as_str().unwrap().contains("first-41"));

    let mut again = on("read", "t1");
    again["since"] = first["next"].clone();
    let nothing = w.call(CLAUDE, again.clone()).unwrap();
    assert_eq!(nothing["output"], "", "{nothing}");

    w.computer
        .host()
        .paste_enter("t1", "echo later-$((40+2))")
        .unwrap();
    again["wait_secs"] = json!(10);
    again["since"] = nothing["next"].clone();
    std::thread::sleep(Duration::from_millis(500));
    let news = w.call(CLAUDE, again).unwrap();
    let out = news["output"].as_str().unwrap();
    assert!(
        out.contains("later-42") && !out.contains("first-41"),
        "{out}"
    );
}

#[test]
fn only_calls_that_change_nothing_only_look() {
    for action in ["list", "read", "result"] {
        assert!(only_looks(&json!({ "action": action })), "{action}");
    }
    for action in ["take", "start", "delegate", "type", "keys", "release", ""] {
        assert!(!only_looks(&json!({ "action": action })), "{action}");
    }
}

#[test]
fn stop_interrupts_the_terminals_opened_for_agents_and_no_others() {
    let w = World::new();
    w.tool("claude");
    w.call(CLAUDE, task("claude", "Wait.")).unwrap();
    w.yes();
    let out = w.call(CLAUDE, task("claude", "Wait.")).unwrap();
    let pane = out["pane"].as_str().unwrap().to_string();
    w.call(CLAUDE, on("take", "t1")).unwrap();
    w.yes();
    w.call(CLAUDE, on("take", "t1")).unwrap();

    let granted = desk_grants::granted(&w.db).unwrap();
    assert_eq!(granted.len(), 2, "{granted:?}");
    let asked = RefCell::new(Vec::new());
    let desk = |name: &str| -> Result<Host> {
        asked.borrow_mut().push(name.to_string());
        Ok(w.computer.host())
    };
    assert!(interrupt_on(&granted, &desk).is_empty());
    // Only the opened one is touched.
    assert_eq!(asked.borrow().len(), 1, "{pane}");

    let away = |_: &str| -> Result<Host> { bail!("asleep") };
    let failed = interrupt_on(&granted, &away);
    assert!(failed[0].contains("may still be running"), "{failed:?}");
}
