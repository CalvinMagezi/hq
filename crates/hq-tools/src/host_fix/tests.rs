use super::*;
use std::sync::Mutex;

fn call(action: &str, extra: Value) -> Value {
    let mut a = json!({ "action": action, "host": "macbook" });
    for (k, v) in extra.as_object().unwrap() {
        a[k] = v.clone();
    }
    a
}

fn approved(mut a: Value) -> Value {
    a[MARKER_ARG] = json!(hq_core::approval_key::args_digest(&a));
    a
}

/// A computer that answers from a script and remembers what it was asked to do.
struct Fake {
    asked: Mutex<Vec<Value>>,
}

impl Fake {
    fn new() -> Self {
        Self {
            asked: Mutex::new(Vec::new()),
        }
    }
}

impl Link for Fake {
    fn name(&self) -> &str {
        "macbook"
    }
    fn look(&self) -> Result<Value, AgentHostError> {
        Ok(json!({
            "schema": 1, "taken_at": 1, "helpers_busy": 0,
            "services": [{ "id": "bridge", "running": false, "can_restart": true }],
            "processes": [{ "id": "node:41:9", "name": "node", "cpu_percent": 87.4,
                "memory_bytes": 209715200u64, "age_secs": 7200, "left_over": true, "from": "my-app/b-1" }],
            "power": { "sleep": { "allowed": true }, "restart": { "allowed": true },
                "comes_back": false, "comes_back_why_not": "its disk is encrypted" }
        }))
    }
    fn apply(&self, op: &Value) -> Result<Value, AgentHostError> {
        self.asked.lock().unwrap().push(op.clone());
        Ok(json!({ "schema": 1, "results": [{ "id": "bridge", "outcome": "scheduled" }] }))
    }
}

#[test]
fn a_look_says_what_is_wrong_and_needs_nothing() {
    assert!(!changes_computer(&json!({ "action": "look" })));
    assert_eq!(refusal(&json!({})), None);
    assert_eq!(describe(&json!({})), None);
    let reply = look(&Fake::new()).unwrap();
    assert_eq!(
        reply["summary"],
        "macbook: 1 service(s) down, 1 program(s) left over from finished helpers."
    );
    assert_eq!(reply["processes_hq_started"][0]["memory_mb"], 200);
    assert_eq!(reply["comes_back_after_a_restart"], false);
}

#[test]
fn nothing_changes_without_the_owners_approval_of_exactly_this_call() {
    let fake = Fake::new();
    let a = call("restart_service", json!({ "service": "bridge" }));
    assert!(apply(&fake, &a).is_err());
    let mut swapped = approved(a.clone());
    swapped["service"] = json!("host");
    assert!(apply(&fake, &swapped).is_err());
    assert!(fake.asked.lock().unwrap().is_empty());

    let reply = apply(&fake, &approved(a)).unwrap();
    assert_eq!(
        fake.asked.lock().unwrap()[0],
        json!({ "op": "restart_service", "service": "bridge", "even_if_busy": false })
    );
    assert!(
        reply["tell_the_owner"]
            .as_str()
            .unwrap()
            .contains("starting now")
    );
}

#[test]
fn a_bad_or_borrowed_call_is_refused_before_any_card() {
    for bad in [
        call("restart_service", json!({ "service": "sshd" })),
        call("stop_process", json!({ "ids": [] })),
        call("stop_process", json!({ "ids": ["4321"] })),
        call("reboot", json!({})),
        json!({ "action": "sleep" }),
        call(
            "sleep",
            json!({ crate::harness_session::CALLER_SESSION_ARG: "helper-1" }),
        ),
        call("sleep", json!({ "team": "t" })),
    ] {
        assert!(refusal(&bad).is_some(), "{bad}");
        assert!(
            apply(&Fake::new(), &approved(bad.clone())).is_err(),
            "{bad}"
        );
    }
}

#[test]
fn the_card_says_what_it_costs() {
    let stop = describe(&call("stop_process", json!({ "ids": ["node:41:9"] }))).unwrap();
    assert!(
        stop.contains("node (process 41)") && stop.contains("not saved"),
        "{stop}"
    );
    let sleep = describe(&call("sleep", json!({}))).unwrap();
    assert!(sleep.contains("cannot wake it"), "{sleep}");
    let safe = describe(&call("restart_computer", json!({}))).unwrap();
    assert!(safe.contains("refuses if it would not come back"), "{safe}");
    let risky = describe(&call(
        "restart_computer",
        json!({ "ok_if_it_stays_off": true, "even_if_busy": true }),
    ))
    .unwrap();
    assert!(risky.contains("may NOT be able to reach it"), "{risky}");
    assert!(risky.contains("are cut off"), "{risky}");
}
