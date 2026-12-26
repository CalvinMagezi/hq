//! A whole call, waits included, against a screen the test answers for.

use std::sync::Arc;

use super::*;

/// A screen that lists the next of `lists` at each read, and keeps what it was asked. `on_read`
/// runs at each read.
struct Desk {
    asked: Arc<Mutex<Vec<String>>>,
    target: Target,
}

fn desk(lists: &[&str], on_read: impl Fn() + 'static) -> Desk {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    let lists: Vec<String> = lists.iter().map(|l| l.to_string()).collect();
    let reads = std::cell::Cell::new(0usize);
    let target = Target::Scripted(Box::new(move |method, params| {
        log.lock().unwrap().push(match method {
            "screen.act" => format!(
                "act {}",
                params["actions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|a| a["type"].as_str().unwrap())
                    .collect::<Vec<_>>()
                    .join("+")
            ),
            other => other.trim_start_matches("screen.").to_string(),
        });
        Ok(match method {
            "screen.ui" => {
                on_read();
                let at = reads.replace(reads.get() + 1).min(lists.len() - 1);
                json!({"elements": [{"role": "text", "name": lists[at]}], "more": false})
            }
            "screen.look" => json!({"jpeg_b64": "aGk=", "width": 2, "height": 2, "display": 0}),
            _ => json!({"done": true}),
        })
    }));
    Desk { asked, target }
}

fn flow(host: &str) -> Value {
    json!({"action": "act", "host": host, "read": true, "actions": [
        {"type": "click", "x": 0.5, "y": 0.5},
        {"type": "wait", "name": "dashboard", "seconds": 3},
        {"type": "type", "text": "hello"},
        {"type": "key", "key": "return"},
    ]})
}

fn drive_on(desk: &Desk, args: &Value, holder: &Holder) -> Value {
    let dir = tempfile::tempdir().unwrap();
    drive(&desk.target, args, dir.path(), holder).unwrap()
}

#[test]
fn one_call_carries_a_flow_across_a_wait_and_reads_the_result() {
    let _turn = my_turn();
    open(OWN, "flow");
    let desk = desk(&["Signing in", "Dashboard"], || {});
    let out = drive_on(&desk, &flow("flow"), &Holder::new(OWN, "HQ", false));
    assert_eq!(out["done"], 4);
    assert!(out.get("wait_failed").is_none());
    assert_eq!(out["elements"][0]["name"], "Dashboard");
    assert_eq!(
        *desk.asked.lock().unwrap(),
        ["act click", "ui", "ui", "act type+key", "look", "ui"]
    );
    watch::forget(|_, w| w.host == "flow");
}

#[test]
fn steps_after_a_wait_that_never_came_true_do_not_run() {
    let _turn = my_turn();
    open(OWN, "stuck");
    let desk = desk(&["Signing in"], || {});
    let out = drive_on(&desk, &flow("stuck"), &Holder::new(OWN, "HQ", false));
    assert_eq!(out["done"], 1);
    let why = out["wait_failed"].as_str().unwrap();
    assert!(why.contains("had not appeared"), "{why}");
    let asked = desk.asked.lock().unwrap();
    assert_eq!(asked.iter().filter(|a| a.starts_with("act")).count(), 1);
    watch::forget(|_, w| w.host == "stuck");
}

#[test]
fn stop_in_the_middle_of_a_wait_ends_the_call_there() {
    let _turn = my_turn();
    open(OWN, "halt-mid-wait");
    let desk = desk(&["Signing in"], || stop_screen("halt-mid-wait"));
    let out = drive_on(
        &desk,
        &flow("halt-mid-wait"),
        &Holder::new(OWN, "HQ", false),
    );
    assert_eq!(out["done"], 1);
    assert!(out["stopped"].as_str().unwrap().contains("stopped you"));
    // Nothing after the Stop: no more typing, and no picture either.
    assert_eq!(*desk.asked.lock().unwrap(), ["act click", "ui"]);
}

#[test]
fn taking_back_every_screen_ends_a_call_skip_permissions_let_through() {
    let _turn = my_turn();
    let desk = desk(&["Signing in"], || {
        end_all();
    });
    let out = drive_on(&desk, &flow("skipped"), &Holder::new(OWN, "HQ", true));
    assert_eq!(out["done"], 1);
    assert!(out["stopped"].as_str().unwrap().contains("has ended"));
    assert_eq!(*desk.asked.lock().unwrap(), ["act click", "ui"]);
}

#[test]
fn a_wait_that_cannot_be_is_turned_down_before_the_owner_is_asked() {
    let act = |actions: Value| json!({"action": "act", "host": "desk", "actions": actions});
    let why = refusal(&act(json!([{"type": "wait"}]))).unwrap();
    assert!(why.contains("`name`"), "{why}");
    let long = json!({"type": "wait", "seconds": 40});
    assert!(refusal(&act(json!([long, long]))).is_none());
    let why = refusal(&act(json!([long, long, long]))).unwrap();
    assert!(why.contains("add up to at most 90 s"), "{why}");
    let card = describe(&flow("desk"));
    assert!(
        card.contains("then wait for \"dashboard\", then type"),
        "{card}"
    );
}
