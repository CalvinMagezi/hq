//! Testers against an in-memory database and a throwaway vault.

use super::*;
use hq_core::types::ValueState;
use hq_db::value_items;

const T0: i64 = 1_800_000_000;

struct Rig {
    tool: AppTestTool,
    dir: tempfile::TempDir,
    run: String,
}

/// A call from an outside agent known by `actor`.
fn by(actor: &str, mut args: Value) -> Value {
    args[actors::ACTOR_ARG] = json!(actor);
    args[actors::MCP_ARG] = json!(true);
    args
}

fn rig(areas: &[&str]) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Database::open_memory().unwrap());
    let tool = AppTestTool::new(db, dir.path().to_path_buf());
    let started = tool
        .call(
            &json!({
                "action": "start", "title": "Sample shop checkout",
                "target": "https://app.example.com/cart", "areas": areas,
            }),
            T0,
        )
        .unwrap();
    let run = started["run"].as_str().unwrap().to_string();
    Rig { tool, dir, run }
}

impl Rig {
    fn call(&self, actor: &str, mut args: Value, at: i64) -> Result<Value> {
        args["run"] = json!(self.run);
        self.tool.call(&by(actor, args), T0 + at)
    }

    fn ok(&self, actor: &str, args: Value, at: i64) -> Value {
        self.call(actor, args, at).unwrap()
    }

    fn report(&self) -> Value {
        self.tool
            .call(&json!({"action": "report", "run": self.run}), T0 + 100)
            .unwrap()
    }
}

fn next() -> Value {
    json!({"action": "next"})
}

fn explored() -> Value {
    json!({"action": "done", "result": "explored", "note": "tried empty and long input"})
}

fn bug(title: &str, place: &str, actual: &str) -> Value {
    json!({
        "action": "bug", "title": title, "where": place,
        "steps": ["Open the cart", "Press Pay twice"],
        "expected": "one order", "actual": actual,
    })
}

#[test]
fn two_testers_share_the_areas_and_confirm_each_other() {
    let r = rig(&["Cart", "Account"]);
    let a = r.ok("a", next(), 1);
    let b = r.ok("b", next(), 2);
    assert_eq!(
        (a["area_name"].as_str(), b["area_name"].as_str()),
        (Some("Cart"), Some("Account"))
    );
    assert!(a["how"].as_str().unwrap().contains("test_browser"));
    // Asking again gives the same area, not another one.
    assert_eq!(r.ok("a", next(), 3)["area"], a["area"]);

    let filed = r.ok(
        "a",
        bug(
            "Pay twice makes two orders",
            "/cart/41",
            "two orders appear",
        ),
        4,
    );
    assert_eq!(filed["bug"], 1);
    r.ok("a", explored(), 5);
    r.ok("b", explored(), 6);

    let check = r.ok("b", next(), 7);
    assert_eq!(
        (check["do"].as_str(), check["bug"].as_i64()),
        (Some("repeat"), Some(1))
    );
    let answered = r.ok(
        "b",
        json!({"action": "check", "bug": 1, "result": "repeated"}),
        8,
    );
    assert_eq!(answered["test_complete"], true);

    let report = r.report();
    assert_eq!(report["state"], "finished");
    let text = report["report"].as_str().unwrap();
    assert!(text.contains("## Repeated by a second tester"), "{text}");
    assert!(
        text.contains("Found by tester 1. Repeated by tester 2."),
        "{text}"
    );

    let saved = report["saved_as"].as_str().unwrap();
    assert!(
        saved.starts_with("Notebooks/Projects/App tests/"),
        "{saved}"
    );
    assert!(r.dir.path().join(saved).is_file());
    let items = value_items::list_by_state(&r.tool.db, ValueState::Pending).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].title,
        "App test of Sample shop checkout: 1 bug confirmed"
    );
    assert!(
        r.call("b", next(), 9).is_err(),
        "a finished test takes no work"
    );
}

#[test]
fn the_same_fault_is_filed_once() {
    let r = rig(&["Cart", "Account"]);
    r.ok("a", next(), 1);
    r.ok("b", next(), 2);
    r.ok(
        "a",
        bug(
            "Pay twice makes two orders",
            "/cart/41",
            "two orders appear",
        ),
        3,
    );

    // Word for word, on the same screen with another record id: it counts as a second sighting.
    let again = r.ok(
        "b",
        bug(
            "Pay twice makes two orders",
            "https://app.example.com/cart/7?x=1",
            "two orders appear",
        ),
        4,
    );
    assert_eq!(
        (again["bug"].as_i64(), again["already_filed"].as_bool()),
        (Some(1), Some(true))
    );
    assert!(
        r.report()["report"]
            .as_str()
            .unwrap()
            .contains("Repeated by tester 2")
    );

    // Close but not the same words: nothing is filed until the tester says which it is.
    let close = bug(
        "Paying twice creates two orders",
        "/cart/3",
        "two orders show",
    );
    let asked = r.ok("b", close.clone(), 5);
    assert_eq!(asked["filed"], false);
    assert_eq!(asked["looks_like"][0]["bug"], 1);
    let mut insisted = close;
    insisted["new"] = json!(true);
    assert_eq!(r.ok("b", insisted, 6)["bug"], 2);

    // And it can still be folded in later.
    r.ok("a", json!({"action": "check", "bug": 2, "same_as": 1}), 7);
    let text = r.report()["report"].as_str().unwrap().to_string();
    assert!(
        text.contains("### 1.") && !text.contains("### 2."),
        "{text}"
    );
}

#[test]
fn folding_two_testers_finds_into_one_confirms_it() {
    let r = rig(&["Cart", "Account"]);
    r.ok("a", next(), 1);
    r.ok("b", next(), 2);
    r.ok(
        "a",
        bug("Cart total is wrong", "/cart", "total stays at zero"),
        3,
    );
    r.ok(
        "b",
        bug("Sum never updates", "/basket", "amount shows nothing"),
        4,
    );
    r.ok(
        "a",
        json!({"action": "check", "bug": "2", "same_as": "1"}),
        5,
    );
    let report = r.report();
    let text = report["report"].as_str().unwrap();
    assert!(
        text.contains("Repeated by tester 2 (found it separately)."),
        "{text}"
    );
    assert!(
        report["summary"]
            .as_str()
            .unwrap()
            .starts_with("1 repeated")
    );
}

#[test]
fn a_helper_cannot_end_the_whole_test() {
    let r = rig(&["Cart"]);
    let mut stop = by("helper:s1", json!({"action": "stop", "run": r.run}));
    stop[crate::harness_session::CALLER_SESSION_ARG] = json!("s1");
    assert!(r.tool.call(&stop, T0 + 1).is_err());
    let ended = r
        .tool
        .call(&json!({"action": "stop", "run": r.run}), T0 + 2)
        .unwrap();
    assert_eq!(ended["state"], "finished");
}

#[test]
fn a_lone_tester_repeats_its_own_bug_and_the_report_says_so() {
    let r = rig(&["Cart"]);
    r.ok("a", next(), 1);
    r.ok(
        "a",
        bug("Cart total is wrong", "/cart", "total stays at zero"),
        2,
    );
    r.ok("a", explored(), 3);
    let own = r.ok("a", next(), 4);
    assert_eq!(own["bug"], 1);
    r.ok(
        "a",
        json!({"action": "check", "bug": 1, "result": "repeated"}),
        5,
    );
    let report = r.report();
    assert_eq!(report["state"], "finished");
    let text = report["report"].as_str().unwrap();
    assert!(
        text.contains("## Repeated only by the tester who found it"),
        "{text}"
    );
    assert!(
        report["summary"]
            .as_str()
            .unwrap()
            .starts_with("0 repeated by a second tester, 1 not confirmed")
    );
}

#[test]
fn work_held_by_a_tester_that_vanished_is_handed_on() {
    let r = rig(&["Cart"]);
    r.ok("a", next(), 1);
    assert_eq!(r.ok("b", next(), 2)["do"], "wait");
    let later = r.ok("b", next(), GONE_SECONDS + 10);
    assert_eq!(later["area_name"], "Cart");
    assert!(
        r.call(
            "a",
            json!({"action": "done", "area": 1, "result": "explored", "note": "x"}),
            GONE_SECONDS + 11
        )
        .is_err(),
        "the area moved on"
    );
}

#[test]
fn a_test_left_alone_is_closed_with_what_it_has() {
    let r = rig(&["Cart", "Account"]);
    r.ok("a", next(), 1);
    r.ok(
        "a",
        bug("Cart total is wrong", "/cart", "total stays at zero"),
        2,
    );
    let listed = r
        .tool
        .call(&json!({"action": "list"}), T0 + QUIET_SECONDS + 10)
        .unwrap();
    assert_eq!(listed["tests"][0]["state"], "finished");
    let report = r.report();
    let text = report["report"].as_str().unwrap();
    assert!(text.contains("## Not tried a second time"), "{text}");
    assert!(text.contains("Account: not tested"), "{text}");
}

#[test]
fn a_secret_a_tester_read_never_reaches_the_report() {
    let r = rig(&["Cart"]);
    r.ok("a", next(), 1);
    let key = format!("sk-{}", "a1B2c3D4".repeat(5));
    r.ok(
        "a",
        bug(
            "Key shown on the cart page",
            "/cart",
            &format!("the page shows {key}"),
        ),
        2,
    );
    assert!(!r.report()["report"].as_str().unwrap().contains(&key));
}

#[test]
fn start_says_what_is_missing() {
    let r = rig(&["Cart"]);
    for args in [
        json!({"action": "start", "target": "https://app.example.com"}),
        json!({"action": "start", "title": "x"}),
        json!({"action": "start", "title": "x", "target": "not an address"}),
    ] {
        assert!(r.tool.call(&args, T0).is_err(), "{args}");
    }
    assert!(!output_taints(&json!({"action": "start"})));
    assert!(output_taints(&json!({"action": "report"})));
}

#[test]
fn hq_chat_is_told_to_use_its_own_browser_tool() {
    let r = rig(&["Cart"]);
    let work = r
        .tool
        .call(&json!({"action": "next", "run": r.run}), T0 + 1)
        .unwrap();
    assert!(work["how"].as_str().unwrap().contains("with e2e `start`"));
}
