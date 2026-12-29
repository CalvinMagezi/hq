use super::*;
use std::cell::RefCell;

const TARGET: &str = "http://localhost:3000";

fn in_temp_dir() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    TEST_DIR.with(|d| *d.borrow_mut() = Some(dir.path().to_path_buf()));
    dir
}

/// A three-page app behind a host: home, a form, and "sent". `broken` makes the Help button dead,
/// and `renamed` takes the Send button away.
#[derive(Default)]
struct App {
    page: &'static str,
    typed: String,
    sent: Vec<String>,
    broken: bool,
    renamed: bool,
    /// The sent page arrives only after this many waits.
    late: usize,
    closed: Vec<String>,
}

impl App {
    fn text(&self) -> String {
        let shown = if self.page == "/sent" && self.late > 0 {
            "/loading"
        } else {
            self.page
        };
        let body = match shown {
            "/loading" => "- paragraph [ref=e8]: Loading".to_string(),
            "/" => "- link \"Messages\" [ref=e2] [cursor=pointer]:\n  - /url: /messages\n- button \"Help\" [ref=e3]".to_string(),
            "/messages" => {
                let send = if self.renamed { "Post" } else { "Send" };
                format!(
                    "- textbox \"Message\" [ref=e4]: {}\n- button \"{send}\" [ref=e5]",
                    self.typed
                )
            }
            _ => format!(
                "- heading \"Sent\" [level=1] [ref=e6]\n- paragraph [ref=e7]: {}",
                self.sent.join(", ")
            ),
        };
        format!("page \"App\" {TARGET}{} [epoch 1]\n{body}\n", self.page)
    }

    fn answer(&mut self, method: &str, params: &Value) -> Value {
        if method == "e2e.close" {
            self.closed
                .push(params["outcome"].as_str().unwrap().to_string());
            return json!({ "outcome": params["outcome"] });
        }
        let request = &params["request"];
        let result = match request["op"].as_str().unwrap() {
            "open" => {
                self.page = "/";
                json!({ "navigated": true, "status": 200, "url": TARGET })
            }
            "snapshot" => json!({ "text": self.text() }),
            "wait" => {
                self.late = self.late.saturating_sub(1);
                json!({})
            }
            "act" => {
                let act = &request["action"];
                let (kind, reference) = (
                    act["type"].as_str().unwrap(),
                    act["reference"].as_str().unwrap_or(""),
                );
                let mut changed = true;
                match (kind, reference) {
                    ("click", "e2") => self.page = "/messages",
                    ("fill", "e4") => self.typed = act["text"].as_str().unwrap().to_string(),
                    ("click", "e5") => {
                        self.sent.push(std::mem::take(&mut self.typed));
                        self.page = "/sent";
                    }
                    _ => changed = !self.broken,
                }
                json!({ "changed": changed, "navigated": false, "url": format!("{TARGET}{}", self.page), "data_kb": 40 })
            }
            other => panic!("unexpected op {other}"),
        };
        json!({ "ok": true, "result": result })
    }
}

fn start(extra: Value) -> Value {
    let mut args = json!({
        "action": "start", "target": TARGET, "title": "Send a message",
        "goal": "send the message 'harvest is in'", "done_when": ["harvest is in", "/sent"]
    });
    for (k, v) in extra.as_object().unwrap() {
        args[k] = v.clone();
    }
    args
}

/// Runs calls the way the tool does: through `e2e::act`'s hooks.
struct Run {
    app: RefCell<App>,
    lane: &'static str,
}

impl Run {
    fn new(lane: &'static str, app: App, args: &Value, owner: bool) -> Self {
        assert!(trouble(args, owner).is_none(), "{:?}", trouble(args, owner));
        let plan = plan(args, owner).unwrap();
        begin("mac", lane, plan).expect("a walk");
        Self {
            app: RefCell::new(app),
            lane,
        }
    }

    fn call(&self, action: &str, args: Value) -> Value {
        let request = request_for(action, &args);
        let reply = self
            .app
            .borrow_mut()
            .answer("e2e.call", &json!({ "request": request }));
        record("mac", self.lane, action, &args, &reply);
        reply
    }

    fn open(&self) {
        self.call("open", json!({ "url": TARGET }));
        self.call("look", json!({}));
    }

    fn act(&self, kind: &str, reference: &str, text: &str) {
        let mut act = json!({ "type": kind, "reference": reference });
        if !text.is_empty() {
            act["text"] = json!(text);
        }
        self.call("act", json!({ "act": act }));
        self.call("look", json!({}));
    }

    fn end(&self, claimed: &str) -> (String, Value) {
        let ask = |m: &str, p: Value| Ok(self.app.borrow_mut().answer(m, &p));
        finish(
            &ask,
            "mac",
            self.lane,
            claimed,
            "the Help button did nothing",
        )
        .unwrap()
    }

    fn replay(&self) -> (String, Value) {
        let ask = |m: &str, p: Value| Ok(self.app.borrow_mut().answer(m, &p));
        replay(&ask, "mac", self.lane).unwrap()
    }
}

#[test]
fn a_walk_is_judged_by_the_page_and_its_friction_is_counted() {
    let _dir = in_temp_dir();
    let run = Run::new(
        "l1",
        App {
            broken: true,
            ..App::default()
        },
        &start(json!({})),
        true,
    );
    run.open();
    // Starting the app over is not friction. Jumping to a page by its address is.
    run.open();
    run.call("open", json!({ "url": format!("{TARGET}/messages") }));
    run.call("open", json!({ "url": TARGET }));
    run.call("look", json!({}));
    run.act("click", "e3", "");
    run.act("click", "e2", "");
    run.act("fill", "e4", "harvest is in");
    // Typed and not sent: the app has not shown it, whatever the tester says.
    run.act("click", "e2", "");
    let (outcome, report) = run.end("passed");
    assert_eq!(outcome, "failed", "{report}");
    assert_eq!(report["goal_met"], false);
    let friction = report["friction"].to_string();
    assert!(
        friction.contains("pressing the button \\\"Help\\\" changed nothing"),
        "{friction}"
    );
    assert!(friction.contains("believed the goal was met"), "{friction}");
    assert!(
        friction.contains("type the address /messages:"),
        "{friction}"
    );
    assert!(!friction.contains("type the address /:"), "{friction}");
    assert_eq!(report["tester_said"], "the Help button did nothing");
    assert_eq!(report["data_kb"], 40);
    assert!(!walking_lanes().contains(&key_of("mac", "l1")));
    assert!(
        saved()[0]["can_replay"] == false,
        "a failed walk saves no way"
    );
}

#[test]
fn a_way_that_worked_is_walked_again_with_no_model_and_shows_what_is_fixed() {
    let dir = in_temp_dir();
    let run = Run::new(
        "l2",
        App {
            broken: true,
            ..App::default()
        },
        &start(json!({})),
        true,
    );
    run.open();
    run.act("click", "e3", "");
    run.act("click", "e2", "");
    run.act("fill", "e4", "harvest is in");
    run.act("click", "e5", "");
    let (outcome, report) = run.end("passed");
    assert_eq!(outcome, "passed", "{report}");
    assert_eq!(report["steps"], 5);
    let listed = saved();
    assert_eq!(listed[0]["journey"], "send-a-message");
    assert_eq!(listed[0]["can_replay"], true);
    assert_eq!(listed[0]["friction_last_time"], 1);
    let file = dir.path().join("send-a-message.json");
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("\"url\": \"/\""), "kept as a path: {text}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    // The same app: the fault is seen a second time.
    let args = json!({ "action": "start", "target": TARGET, "title": "again", "journey": "send-a-message" });
    let again = Run::new(
        "l3",
        App {
            broken: true,
            ..App::default()
        },
        &args,
        true,
    );
    let (outcome, report) = again.replay();
    assert_eq!(outcome, "passed", "{report}");
    assert_eq!(report["seen_again"].as_array().unwrap().len(), 1);
    assert_eq!(report["gone"].as_array().unwrap().len(), 0);
    assert_eq!(again.app.borrow().sent, ["harvest is in"]);

    // The fixed app: it is gone.
    let fixed = Run::new("l4", App::default(), &args, true);
    let (outcome, report) = fixed.replay();
    assert_eq!(outcome, "passed", "{report}");
    assert_eq!(report["gone"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(report["friction"].as_array().unwrap().len(), 0);

    // An app that lost the button: the way stops there and says where.
    let renamed = Run::new(
        "l5",
        App {
            renamed: true,
            ..App::default()
        },
        &args,
        true,
    );
    let (outcome, report) = renamed.replay();
    assert_eq!(outcome, "failed", "{report}");
    assert!(
        report["friction"]
            .to_string()
            .contains("the button \\\"Send\\\" is no longer there"),
        "{report}"
    );
    assert_eq!(
        report["gone"].as_array().unwrap().len(),
        0,
        "it never got there"
    );
    assert!(saved()[0]["can_replay"] == true, "the good way is kept");
}

#[test]
fn a_check_that_is_true_at_the_start_proves_nothing() {
    let _dir = in_temp_dir();
    let run = Run::new(
        "l6",
        App::default(),
        &start(json!({ "done_when": ["Messages"] })),
        true,
    );
    run.open();
    let (outcome, report) = run.end("passed");
    assert_eq!(outcome, "failed", "{report}");
    assert!(
        report["warning"]
            .as_str()
            .unwrap()
            .contains("proves nothing")
    );
}

#[test]
fn only_the_owner_changes_what_an_owners_journey_checks() {
    let _dir = in_temp_dir();
    let run = Run::new("l7", App::default(), &start(json!({})), true);
    run.open();
    run.end("stopped");
    let weaker = start(json!({ "done_when": ["App"] }));
    assert!(trouble(&weaker, false).unwrap().contains("saved already"));
    assert!(trouble(&weaker, true).is_none());
    assert!(
        trouble(&start(json!({})), false).is_some(),
        "the owner's, as it is, too"
    );
    let by_name = json!({ "action": "start", "journey": "send-a-message" });
    assert!(trouble(&by_name, false).is_none());
}

#[test]
fn a_journey_needs_a_check_and_a_real_name() {
    let _dir = in_temp_dir();
    for bad in [
        start(json!({ "done_when": [] })),
        start(json!({ "done_when": [""] })),
        start(json!({ "journey": "send-a-message" })),
        start(json!({ "title": "!!" })),
        json!({ "action": "start", "journey": "nobody" }),
        json!({ "action": "start", "journey": "../etc" }),
        json!({ "action": "start", "done_when": ["x"] }),
    ] {
        assert!(trouble(&bad, true).is_some(), "{bad}");
    }
    assert_eq!(slug("  Send an invoice, on 3G! "), "send-an-invoice-on-3g");
}

#[test]
fn both_engines_lines_are_read() {
    let chromium = "page \"T: \\\"x\\\"\" http://a.example/inbox?[query] [epoch 2]
- generic [ref=e1]:
  - 'button \"Reply: all\" [ref=e2] [cursor=pointer]'
  - 'link \"a: b\" [ref=e3]':
    - /url: /a
  - textbox \"Note\" [active] [ref=e4]: draft words
  - generic [ref=e5] [cursor=pointer]: Open
  - button [expanded] [ref=e6]
  - paragraph [ref=e7]: Total [net] 5,000
  - button \"Reply: all\" [ref=e8]";
    let found = controls(chromium);
    let named: Vec<(&str, &str, &str, usize)> = found
        .iter()
        .map(|(r, c)| (r.as_str(), c.role.as_str(), c.name.as_str(), c.nth))
        .collect();
    assert!(
        named.contains(&("e2", "button", "Reply: all", 0)),
        "{named:?}"
    );
    assert!(
        named.contains(&("e8", "button", "Reply: all", 1)),
        "{named:?}"
    );
    assert!(named.contains(&("e3", "link", "a: b", 0)), "{named:?}");
    assert!(named.contains(&("e4", "textbox", "Note", 0)), "{named:?}");
    assert!(named.contains(&("e5", "generic", "Open", 0)), "{named:?}");
    assert!(named.contains(&("e6", "button", "", 0)), "{named:?}");
    let want = |w: &str| shows(chromium, &[w.to_string()]);
    assert!(want("total [net] 5,000") && want("/inbox") && want("reply: all"));
    assert!(!want("draft words"), "typed words are not shown by the app");
    assert!(!want("/in"), "a path is matched whole");

    let ekyuma = "page \"T\" http://a.example/sent [epoch 1]
visibility: stylesheets
- heading \"Done\" level=1
  - link \"Back to inbox\" -> /inbox [e1-a1b2c3]
- textbox \"Note\" value=\"secret words\" [e1-d4e5f6]";
    let found = controls(ekyuma);
    assert_eq!(found[0].0, "e1-a1b2c3");
    assert_eq!(found[0].1.name, "Back to inbox");
    assert_eq!(found[1].0, "e1-d4e5f6");
    assert!(shows(
        ekyuma,
        &["done".into(), "back to inbox".into(), "/sent".into()]
    ));
    assert!(!shows(ekyuma, &["secret words".into()]));

    let counted = Control {
        role: "link".into(),
        name: "Inbox 3".into(),
        nth: 0,
    };
    assert_eq!(
        find("- link \"Inbox 12\" [ref=e9]", &counted).as_deref(),
        Some("e9")
    );
}

#[test]
fn a_last_page_still_arriving_is_waited_for() {
    let _dir = in_temp_dir();
    let slow = App {
        late: 2,
        ..App::default()
    };
    let run = Run::new("l8", slow, &start(json!({})), true);
    run.open();
    run.act("click", "e2", "");
    run.act("fill", "e4", "harvest is in");
    run.act("click", "e5", "");
    let (outcome, report) = run.end("passed");
    assert_eq!(outcome, "passed", "{report}");
}

#[test]
fn only_this_apps_walks_that_can_be_walked_again_are_offered() {
    let saved = vec![
        json!({ "journey": "add-item", "target": "https://app.example.com", "can_replay": true }),
        json!({ "journey": "never-finished", "target": "https://app.example.com", "can_replay": false }),
        json!({ "journey": "other-app", "target": "https://other.example.com", "can_replay": true }),
    ];
    assert_eq!(
        replayable(&saved, "https://app.example.com"),
        vec!["add-item"]
    );
    assert!(replayable(&saved, "https://new.example.com").is_empty());
}
