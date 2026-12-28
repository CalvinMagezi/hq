use std::cell::RefCell;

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
}

impl World {
    fn new() -> Self {
        let computer = Computer::desktop();
        computer.shell("t1", computer.path());
        Self {
            db: Database::open_memory().unwrap(),
            computer,
            opened: RefCell::new(Vec::new()),
        }
    }

    fn pass(&self, who: &str, args: Value) -> Result<Pass> {
        let desk = |name: &str| -> Result<Host> {
            if name != "laptop" {
                bail!("{name} does not answer");
            }
            Ok(self.computer.host())
        };
        let open = |name: &str, pane: &str, _: Option<&str>, check: bool| -> Result<String> {
            if name != "laptop" {
                bail!("{name} does not answer");
            }
            if check {
                return Ok(String::new());
            }
            self.computer.shell(pane, self.computer.path());
            self.opened.borrow_mut().push(pane.to_string());
            let info = self.computer.host().agent(pane)?.expect("just opened");
            Ok(info.cwd)
        };
        let computers = || Ok(vec!["laptop".to_string(), "server".to_string()]);
        let reach = Reach {
            desk: &desk,
            open: &open,
            computers: &computers,
        };
        Call {
            db: &self.db,
            who,
            name: "Claude".to_string(),
            reach: &reach,
            now: NOW,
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
    assert_eq!(list["did_not_answer"][0], "server");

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
