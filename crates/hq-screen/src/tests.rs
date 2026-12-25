//! The portable half against a screen that only writes down what it is told, plus one live run
//! against a real X display.

use image::{Rgb, RgbImage};
use serde_json::{Value, json};

use crate::{Adb, Button, Display, Fail, Key, Modifier, Screen, call_phone, phones, run};

#[derive(Default)]
struct Fake {
    log: Vec<String>,
    /// The call, counted from the start, that fails.
    fail_at: Option<usize>,
    missing: Vec<&'static str>,
    shade: u8,
}

impl Fake {
    fn note(&mut self, line: String) -> Result<(), Fail> {
        self.log.push(line);
        if self.fail_at == Some(self.log.len()) {
            self.fail_at = None;
            return Err(("screen_failed", "told to fail".into()));
        }
        Ok(())
    }
}

impl Screen for Fake {
    fn platform(&self) -> &'static str {
        "fake"
    }
    fn displays(&mut self) -> Result<Vec<Display>, Fail> {
        Ok(vec![
            Display {
                index: 0,
                x: 0,
                y: 0,
                width: 101,
                height: 201,
                main: false,
            },
            Display {
                index: 1,
                x: 101,
                y: 0,
                width: 2001,
                height: 1001,
                main: true,
            },
        ])
    }
    fn missing(&mut self) -> Vec<&'static str> {
        self.missing.clone()
    }
    fn capture(&mut self, display: &Display) -> Result<RgbImage, Fail> {
        let shade = self.shade;
        Ok(RgbImage::from_fn(display.width, display.height, |x, _| {
            Rgb([shade, (x % 256) as u8, 0])
        }))
    }
    fn pointer(&mut self, at: (i32, i32), held: Option<Button>) -> Result<(), Fail> {
        let held = held.map_or("", |_| " dragging");
        self.note(format!("move {},{}{held}", at.0, at.1))
    }
    fn button(&mut self, _: (i32, i32), b: Button, down: bool, n: u8) -> Result<(), Fail> {
        self.note(format!("{b:?} {} {n}", if down { "down" } else { "up" }))
    }
    fn scroll(&mut self, _: (i32, i32), dx: i32, dy: i32) -> Result<(), Fail> {
        self.note(format!("scroll {dx},{dy}"))
    }
    fn modifier(&mut self, m: Modifier, down: bool) -> Result<(), Fail> {
        self.note(format!("{m:?} {}", if down { "down" } else { "up" }))
    }
    fn key(&mut self, key: Key, down: bool) -> Result<(), Fail> {
        self.note(format!("{key:?} {}", if down { "down" } else { "up" }))
    }
    fn text(&mut self, text: &str) -> Result<(), Fail> {
        self.note(format!("text {text}"))
    }
    fn pause(&mut self, _: u64) {}
}

fn act(fake: &mut Fake, actions: Value) -> Result<Value, Fail> {
    run::call(fake, "screen.act", &json!({ "actions": actions }))
}

#[test]
fn a_click_lands_on_the_main_display_and_holds_its_modifiers() {
    let mut fake = Fake::default();
    let done = act(
        &mut fake,
        json!([{"type": "click", "x": 0.5, "y": 1.0, "count": 2, "mods": ["cmd"]}]),
    )
    .unwrap();
    assert_eq!(done["done"], 1);
    assert_eq!(
        fake.log,
        [
            "move 1101,1000",
            "Cmd down",
            "Left down 1",
            "Left up 1",
            "Left down 2",
            "Left up 2",
            "Cmd up",
        ]
    );
}

#[test]
fn a_second_quick_tap_is_sent_as_the_second_click() {
    let mut fake = Fake::default();
    let click = json!([{"type": "click", "x": 0, "y": 0, "first": 2, "display": 0}]);
    run::call(
        &mut fake,
        "screen.act",
        &json!({ "display": 0, "actions": click }),
    )
    .unwrap();
    assert_eq!(fake.log[1..], ["Left down 2", "Left up 2"]);
}

#[test]
fn typed_lines_press_return_and_tab() {
    let mut fake = Fake::default();
    act(&mut fake, json!([{"type": "type", "text": "one\r\ntwo\t"}])).unwrap();
    assert_eq!(
        fake.log,
        [
            "text one",
            "Return down",
            "Return up",
            "text two",
            "Tab down",
            "Tab up",
        ]
    );
}

#[test]
fn a_failure_halfway_leaves_nothing_pressed() {
    let mut fake = Fake {
        // move, button down, first drag step: fail on the second step.
        fail_at: Some(4),
        ..Fake::default()
    };
    let failed = act(
        &mut fake,
        json!([{"type": "drag", "x": 0, "y": 0, "to_x": 1, "to_y": 1, "display": 0}]),
    )
    .unwrap_err();
    assert!(failed.1.contains("0 of 1"), "{}", failed.1);
    assert_eq!(fake.log.last().unwrap(), "Left up 1");

    let mut fake = Fake {
        // Ctrl down, Shift down, then the key itself fails.
        fail_at: Some(3),
        ..Fake::default()
    };
    act(
        &mut fake,
        json!([{"type": "key", "key": "t", "mods": ["ctrl", "shift"]}]),
    )
    .unwrap_err();
    assert_eq!(
        fake.log[3..],
        ["Char('t') up", "Shift up", "Ctrl up"],
        "{:?}",
        fake.log
    );
}

#[test]
fn one_bad_action_means_none_is_done() {
    for bad in [
        json!([{"type": "click", "x": 0.5, "y": 0.5}, {"type": "click", "x": 2, "y": 0}]),
        json!([{"type": "click", "x": 0.5}]),
        json!([{"type": "key", "key": "launch"}]),
        json!([{"type": "key", "key": "f13"}]),
        json!([{"type": "type", "text": "a\u{1b}b"}]),
        json!([{"type": "type", "text": "x".repeat(4001)}]),
        json!([{"type": "dance"}]),
        json!([]),
        json!(vec![json!({"type": "move", "x": 0, "y": 0}); 33]),
    ] {
        let mut fake = Fake::default();
        assert_eq!(
            act(&mut fake, bad.clone()).unwrap_err().0,
            "invalid",
            "{bad}"
        );
        assert!(fake.log.is_empty(), "{bad}");
    }
}

#[test]
fn without_the_permission_nothing_is_pressed() {
    let mut fake = Fake {
        missing: vec!["accessibility"],
        ..Fake::default()
    };
    let failed = act(&mut fake, json!([{"type": "move", "x": 0, "y": 0}])).unwrap_err();
    assert_eq!(failed.0, "accessibility_permission");
    assert!(fake.log.is_empty());
    let status = run::call(&mut fake, "screen.status", &json!({})).unwrap();
    assert_eq!(status["can_look"], true);
    assert_eq!(status["can_act"], false);
}

#[test]
fn an_unchanged_screen_sends_no_picture() {
    let mut fake = Fake::default();
    let look = |fake: &mut Fake, params: Value| run::call(fake, "screen.look", &params).unwrap();
    let first = look(&mut fake, json!({ "max_width": 500 }));
    assert_eq!(first["width"], 500);
    assert_eq!(first["display"], 1);
    assert!(first["jpeg_b64"].as_str().is_some_and(|s| !s.is_empty()));
    let again = look(
        &mut fake,
        json!({ "max_width": 500, "since": first["etag"] }),
    );
    assert_eq!(again["unchanged"], true);
    assert!(again.get("jpeg_b64").is_none());
    fake.shade = 200;
    let changed = look(
        &mut fake,
        json!({ "max_width": 500, "since": first["etag"] }),
    );
    assert_eq!(changed["unchanged"], false);
    assert_ne!(changed["etag"], first["etag"]);
}

#[test]
fn a_display_that_is_not_there_is_refused() {
    let mut fake = Fake::default();
    let failed = run::call(&mut fake, "screen.look", &json!({ "display": 7 })).unwrap_err();
    assert_eq!(failed.0, "invalid");
}

/// The whole road on a real X server: a terminal window is clicked, typed into and looked at.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs an X display and xterm: xvfb-run -a cargo test -p hq-screen -- --ignored"]
fn a_real_x_display_takes_a_click_and_typing() {
    use std::process::Command;
    use std::time::Duration;

    let dir = std::env::temp_dir().join(format!("hq-screen-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("typed.txt");
    let mut xterm = Command::new("xterm")
        .env("LANG", "C.UTF-8")
        .args(["-u8", "-geometry", "80x24+0+0", "-e", "sh", "-c"])
        .arg("cat > \"$0\"")
        .arg(&out)
        .spawn()
        .expect("xterm");
    std::thread::sleep(Duration::from_secs(2));

    let status = crate::call("screen.status", &json!({})).unwrap();
    assert_eq!(status["can_act"], true, "{status}");
    let before = crate::call("screen.look", &json!({})).unwrap();
    // Text with capitals, punctuation and characters no US keyboard has, then Ctrl D to end.
    let done = crate::call(
        "screen.act",
        &json!({"actions": [
            {"type": "click", "x": 0.1, "y": 0.1},
            {"type": "type", "text": "Hello, HQ! {é ☃} 123\nsecond line\n"},
            {"type": "key", "key": "d", "mods": ["ctrl"]},
        ]}),
    );
    std::thread::sleep(Duration::from_secs(1));
    let after = crate::call("screen.look", &json!({"since": before["etag"]}));
    let _ = xterm.kill();
    let _ = xterm.wait();
    let typed = std::fs::read_to_string(&out);
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(done.unwrap()["done"], 3);
    assert_eq!(typed.unwrap(), "Hello, HQ! {é ☃} 123\nsecond line\n");
    assert_eq!(after.unwrap()["unchanged"], false);
}

/// An `adb` that writes down what it is asked and answers from a script.
#[derive(Default)]
struct FakeAdb {
    asked: std::cell::RefCell<Vec<String>>,
    front: String,
}

impl Adb for FakeAdb {
    fn run(&self, args: &[&str]) -> Result<Vec<u8>, Fail> {
        let line = args.join(" ");
        self.asked.borrow_mut().push(line.clone());
        Ok(if line.ends_with("window displays") {
            b"  init=1080x2400 420dpi cur=1081x2401 app=1081x2300\n".to_vec()
        } else if line.ends_with("screencap -p") {
            let mut png = std::io::Cursor::new(Vec::new());
            RgbImage::new(108, 240)
                .write_to(&mut png, image::ImageFormat::Png)
                .expect("a small png");
            png.into_inner()
        } else if line.contains("mCurrentFocus") {
            self.front.clone().into_bytes()
        } else if line.starts_with("devices") {
            b"List of devices attached\nR58AB12 device usb:1-1 product:x model:SM_N975F\n\
              192.0.2.7:5555 unauthorized\n-rf device\n"
                .to_vec()
        } else {
            Vec::new()
        })
    }
}

impl FakeAdb {
    /// What was typed or tapped, without the looks at the screen.
    fn inputs(&self) -> Vec<String> {
        let asked = self.asked.borrow();
        asked
            .iter()
            .filter_map(|l| l.strip_prefix("-s S1 shell input ").map(str::to_string))
            .filter(|l| l != "keyevent 224")
            .collect()
    }
}

fn on_phone(adb: &FakeAdb, actions: Value) -> Result<Value, Fail> {
    call_phone(
        adb,
        "S1",
        "screen.phone_act",
        &json!({ "actions": actions }),
        None,
    )
}

#[test]
fn a_tap_a_hold_a_drag_and_a_scroll_become_the_phones_own_gestures() {
    let adb = FakeAdb::default();
    on_phone(
        &adb,
        json!([
            {"type": "click", "x": 0.5, "y": 0.5},
            {"type": "click", "x": 0.0, "y": 0.0, "button": "right"},
            {"type": "drag", "x": 0.0, "y": 0.0, "to_x": 1.0, "to_y": 1.0},
            {"type": "scroll", "x": 0.5, "y": 0.5, "dx": 0, "dy": 3},
        ]),
    )
    .unwrap();
    assert_eq!(
        adb.inputs(),
        [
            "tap 540 1200",
            "swipe 0 0 0 0 700",
            "draganddrop 0 0 1080 2400 700",
            // Down the page is a finger going up.
            "swipe 540 1200 540 960 300",
        ]
    );
}

#[test]
fn typed_words_reach_the_phones_shell_as_one_word_whatever_they_hold() {
    let adb = FakeAdb::default();
    let text = "it's 50%s off; $(reboot) `x` \"y\"";
    on_phone(&adb, json!([{"type": "type", "text": text}])).unwrap();
    let mut typed = String::new();
    for command in adb.inputs() {
        let word = command.strip_prefix("text ").expect("only typing");
        // A real shell reads the word back, and `input` turns %s into a space.
        let out = std::process::Command::new("sh")
            .args(["-c", &format!("printf '%s' {word}")])
            .output()
            .unwrap();
        typed.push_str(&String::from_utf8(out.stdout).unwrap().replace("%s", " "));
    }
    assert_eq!(typed, text);
    let refused = on_phone(&adb, json!([{"type": "type", "text": "né"}]));
    assert!(refused.unwrap_err().1.contains("plain English"));
}

#[test]
fn a_phones_keys_and_copy_and_paste_work_and_other_combinations_are_refused() {
    let adb = FakeAdb::default();
    on_phone(
        &adb,
        json!([
            {"type": "key", "key": "back"},
            {"type": "key", "key": "homescreen"},
            {"type": "key", "key": "enter"},
            {"type": "key", "key": "v", "mods": ["cmd"]},
        ]),
    )
    .unwrap();
    assert_eq!(
        adb.inputs(),
        ["keyevent 4", "keyevent 3", "keyevent 66", "keyevent 279"]
    );
    assert!(
        on_phone(
            &adb,
            json!([{"type": "key", "key": "tab", "mods": ["alt"]}])
        )
        .is_err()
    );
    // And a computer has no Back key.
    let mut computer = Fake::default();
    let back = json!({"actions": [{"type": "key", "key": "back"}]});
    assert_eq!(
        run::call(&mut computer, "screen.act", &back).unwrap_err().0,
        "invalid"
    );
    assert!(computer.log.is_empty());
}

#[test]
fn a_guarded_app_is_neither_seen_nor_touched_but_can_be_left() {
    let adb = FakeAdb {
        front: "bank".into(),
        ..FakeAdb::default()
    };
    let guard = |front: &str| {
        if front == "bank" {
            Err("not this app".to_string())
        } else {
            Ok(())
        }
    };
    let ask = |method: &str, params: Value| call_phone(&adb, "S1", method, &params, Some(&guard));
    assert_eq!(
        ask("screen.phone_look", json!({})).unwrap_err().0,
        "screen_denied"
    );
    let tap = json!({"actions": [{"type": "click", "x": 0.5, "y": 0.5}]});
    assert_eq!(ask("screen.phone_act", tap).unwrap_err().0, "screen_denied");
    assert!(adb.inputs().is_empty());
    assert!(!adb.asked.borrow().iter().any(|l| l.contains("screencap")));
    let leave = json!({"actions": [{"type": "key", "key": "homescreen"}]});
    ask("screen.phone_act", leave).unwrap();
    assert_eq!(adb.inputs(), ["keyevent 3"]);
}

#[test]
fn a_phone_is_pictured_and_listed() {
    let adb = FakeAdb::default();
    let shot = call_phone(&adb, "S1", "screen.phone_look", &json!({}), None).unwrap();
    assert_eq!(
        (shot["width"].as_u64(), shot["height"].as_u64()),
        (Some(108), Some(240))
    );
    assert!(shot["jpeg_b64"].is_string());
    let listed = phones(&adb);
    assert_eq!(listed.len(), 2, "{listed:?}");
    assert_eq!(
        listed[0],
        json!({"serial": "R58AB12", "model": "SM N975F", "state": "ready"})
    );
    assert_eq!(listed[1]["state"], "unauthorized");
}

/// Stands in for the HQ app on a phone: keeps what it was asked.
#[derive(Default)]
struct FakeApp {
    asked: std::cell::RefCell<Vec<Value>>,
}

impl crate::AppLink for FakeApp {
    fn ask(&self, request: Value) -> Result<Value, Fail> {
        self.asked.borrow_mut().push(request.clone());
        Ok(match request["op"].as_str() {
            Some("status") => json!({ "width": 1080, "height": 2400 }),
            Some("screenshot") => {
                use base64::Engine;
                let jpeg = base64::engine::general_purpose::STANDARD.encode([0xff, 0xd8, 7, 7]);
                json!({ "jpeg_b64": jpeg, "width": 576, "height": 1280 })
            }
            _ => json!({}),
        })
    }
}

impl FakeApp {
    fn did(&self) -> Vec<Value> {
        let mut asked = self.asked.borrow().clone();
        asked.retain(|r| !matches!(r["op"].as_str(), Some("status" | "wake")));
        asked
    }
}

#[test]
fn the_phone_app_is_asked_for_gestures_and_told_who_is_asking() {
    let app = FakeApp::default();
    let steps = json!({ "actions": [
        { "type": "click", "x": 0.0, "y": 0.0 },
        { "type": "click", "x": 0.5, "y": 0.5, "button": "right" },
        { "type": "type", "text": "héllo\n" },
        { "type": "key", "key": "back" },
        { "type": "key", "key": "v", "mods": ["ctrl"] },
    ]});
    crate::call_app(&app, "screen.act", &steps, false).unwrap();
    let did = app.did();
    let ops: Vec<&str> = did.iter().filter_map(|r| r["op"].as_str()).collect();
    assert_eq!(ops, ["tap", "hold", "text", "key", "key", "key"]);
    assert_eq!(did[0]["x"], json!(0));
    // Any language: the app puts the words in the field itself.
    assert_eq!(did[2]["text"], json!("héllo"));
    assert_eq!(did[3]["key"], json!("return"));
    assert_eq!(did[4]["key"], json!("back"));
    assert_eq!(did[5]["key"], json!("paste"));
    assert!(
        app.asked
            .borrow()
            .iter()
            .all(|r| r["owner"] == json!(false))
    );
}

#[test]
fn the_phone_apps_picture_passes_through_and_is_not_sent_twice() {
    let app = FakeApp::default();
    let first = crate::call_app(&app, "screen.look", &json!({ "max_width": 576 }), true).unwrap();
    assert_eq!(
        (first["width"].clone(), first["height"].clone()),
        (json!(576), json!(1280))
    );
    assert!(first["jpeg_b64"].is_string());
    let asked = app.did();
    assert_eq!(asked[0]["max_width"], json!(576));
    assert_eq!(asked[0]["owner"], json!(true));
    let again = json!({ "since": first["etag"] });
    let second = crate::call_app(&app, "screen.look", &again, true).unwrap();
    assert_eq!(second["unchanged"], json!(true));
    assert!(second.get("jpeg_b64").is_none());
}
