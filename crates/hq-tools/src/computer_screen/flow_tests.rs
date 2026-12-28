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
    open(OWN, "flow", "");
    let desk = desk(&["Signing in", "Signing in", "Dashboard"], || {});
    let out = drive_on(&desk, &flow("flow"), &Holder::new(OWN, "HQ", false));
    assert_eq!(out["done"], 4);
    assert!(out.get("wait_failed").is_none());
    assert_eq!(out["elements"][0]["name"], "Dashboard");
    assert_eq!(
        *desk.asked.lock().unwrap(),
        ["ui", "act click", "ui", "ui", "act type+key", "look", "ui"]
    );
    watch::forget(|_, w| w.host == "flow");
}

#[test]
fn steps_after_a_wait_that_never_came_true_do_not_run() {
    let _turn = my_turn();
    open(OWN, "stuck", "");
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
    open(OWN, "halt-mid-wait", "");
    // The first read is the look under the click; the second is the wait's.
    let reads = std::cell::Cell::new(0);
    let desk = desk(&["Signing in"], move || {
        reads.set(reads.get() + 1);
        if reads.get() == 2 {
            stop_screen("halt-mid-wait");
        }
    });
    let out = drive_on(
        &desk,
        &flow("halt-mid-wait"),
        &Holder::new(OWN, "HQ", false),
    );
    assert_eq!(out["done"], 1);
    assert!(out["stopped"].as_str().unwrap().contains("stopped you"));
    // Nothing after the Stop: no more typing, and no picture either.
    assert_eq!(*desk.asked.lock().unwrap(), ["ui", "act click", "ui"]);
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

/// A white picture, or one with a dark box in the middle, as a computer sends it.
fn jpeg(dialog: bool) -> String {
    let mut picture = image::RgbImage::from_pixel(1280, 800, image::Rgb([240, 240, 240]));
    if dialog {
        for y in 300..500 {
            for x in 480..800 {
                picture.put_pixel(x, y, image::Rgb([30, 30, 30]));
            }
        }
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, image::ImageFormat::Jpeg)
        .unwrap();
    base64::engine::general_purpose::STANDARD.encode(bytes.into_inner())
}

/// A screen where a dialog can open between a look and a click.
fn changing(dialog: Arc<std::sync::atomic::AtomicBool>) -> Desk {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    let target = Target::Scripted(Box::new(move |method, params| {
        let open = dialog.load(Ordering::SeqCst);
        let tag = if open { "with-dialog" } else { "plain" };
        let same = params["since"] == tag;
        log.lock().unwrap().push(match method {
            "screen.act" => "act".to_string(),
            "screen.ui" => "ui".to_string(),
            _ if same => "look, unchanged".to_string(),
            _ => "look".to_string(),
        });
        Ok(match method {
            "screen.look" if same => json!({"unchanged": true, "etag": tag}),
            "screen.look" => {
                json!({"jpeg_b64": jpeg(open), "etag": tag, "width": 1280, "height": 800, "display": 0})
            }
            _ => json!({"done": true}),
        })
    }));
    Desk { asked, target }
}

#[test]
fn a_click_is_held_back_when_its_spot_changed_since_the_picture() {
    let _turn = my_turn();
    open(OWN, "popup", "");
    let dialog = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let desk = changing(dialog.clone());
    let holder = Holder::new(OWN, "HQ", false);
    let dir = tempfile::tempdir().unwrap();
    let args = |x: f64, y: f64| json!({"action": "act", "host": "popup", "actions": [{"type": "click", "x": x, "y": y}]});
    look(&desk.target, &args(0.5, 0.5), dir.path(), OWN).unwrap();

    // Nothing changed: the check costs no picture and the click lands.
    assert_eq!(drive_on(&desk, &args(0.5, 0.5), &holder)["done"], 1);
    assert_eq!(
        *desk.asked.lock().unwrap(),
        ["look", "look, unchanged", "ui", "act", "look"]
    );

    dialog.store(true, Ordering::SeqCst);
    desk.asked.lock().unwrap().clear();
    let out = drive_on(&desk, &args(0.5, 0.5), &holder);
    assert_eq!(out["done"], 0);
    assert!(
        out["screen_changed"]
            .as_str()
            .unwrap()
            .starts_with("Nothing was done")
    );
    assert!(out.get(hq_tool_api::pictures::KEY).is_some());
    assert_eq!(*desk.asked.lock().unwrap(), ["look"]);
    // Sent again, it is meant.
    assert_eq!(drive_on(&desk, &args(0.5, 0.5), &holder)["done"], 1);

    // A change far from the click does not hold it back.
    dialog.store(false, Ordering::SeqCst);
    assert_eq!(drive_on(&desk, &args(0.05, 0.05), &holder)["done"], 1);
    watch::forget(|_, w| w.host == "popup");
}

/// A screen with one button at the middle, listed as a current computer lists what is under a place.
fn button(name: &'static str) -> Desk {
    let asked: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = asked.clone();
    let target = Target::Scripted(Box::new(move |method, params| {
        log.lock()
            .unwrap()
            .push(method.trim_start_matches("screen.").to_string());
        Ok(match method {
            "screen.ui" if params["at"]["x"] == 0.5 => {
                json!({"at": true, "elements": [{"role": "button", "name": name, "x": 0.5, "y": 0.5}]})
            }
            "screen.ui" => json!({"at": true, "elements": []}),
            "screen.look" => json!({"jpeg_b64": "aGk=", "width": 2, "height": 2, "display": 0}),
            _ => json!({"done": true}),
        })
    }));
    Desk { asked, target }
}

#[test]
fn a_plain_click_on_a_send_button_is_held_for_the_owner() {
    let _turn = my_turn();
    open(OWN, "mail", "");
    let desk = button("Send now");
    let args = json!({"action": "act", "host": "mail", "actions": [
        {"type": "click", "x": 0.1, "y": 0.1},
        {"type": "click", "x": 0.5, "y": 0.5},
        {"type": "type", "text": "after"},
    ]});
    // The card for the call does not see it: only the screen says what is under the point.
    assert!(!needs_owner_card(&args));
    let out = drive_on(&desk, &args, &Holder::new(OWN, "HQ", false));
    assert_eq!(out["done"], 1);
    assert!(
        out["held"].as_str().unwrap().contains("\"Send now\""),
        "{out}"
    );
    assert_eq!(*desk.asked.lock().unwrap(), ["ui", "act", "ui", "look"]);
}

#[test]
fn a_marked_click_goes_in_once_it_was_asked_about_and_skipping_reads_nothing() {
    let _turn = my_turn();
    open(OWN, "sent", "");
    let desk = button("Send");
    let marked = json!({"action": "act", "host": "sent", "actions": [
        {"type": "click", "x": 0.5, "y": 0.5, "effect": "send"},
    ]});
    assert!(needs_owner_card(&marked));
    assert_eq!(
        drive_on(&desk, &marked, &Holder::new(OWN, "HQ", false))["done"],
        1
    );
    assert_eq!(*desk.asked.lock().unwrap(), ["act", "look"]);
    desk.asked.lock().unwrap().clear();
    let plain = json!({"action": "act", "host": "sent", "actions": [{"type": "click", "x": 0.5, "y": 0.5}]});
    assert_eq!(
        drive_on(&desk, &plain, &Holder::new(OWN, "HQ", true))["done"],
        1
    );
    assert_eq!(*desk.asked.lock().unwrap(), ["act", "look"]);
}

#[test]
fn only_a_short_button_name_under_the_click_counts() {
    let at = (0.5, 0.5);
    let under = |name: &str| json!({"at": true, "elements": [{"name": name}]});
    assert_eq!(
        risky_under(&under("Delete"), at),
        Some(("Delete", "delete"))
    );
    assert_eq!(
        risky_under(&under("Place order"), at),
        Some(("Place order", "pay"))
    );
    assert_eq!(risky_under(&under("Open"), at), None);
    assert_eq!(
        risky_under(
            &under("Re: the order of speakers for the Friday meeting"),
            at
        ),
        None
    );
    // An older computer lists everything, so only what is near the point counts.
    let old = |y: f64| json!({"elements": [{"name": "Send", "x": 0.5, "y": y}]});
    assert!(risky_under(&old(0.51), at).is_some());
    assert!(risky_under(&old(0.6), at).is_none());
}
