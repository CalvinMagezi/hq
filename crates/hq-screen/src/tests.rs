//! The portable half against a screen that only writes down what it is told, plus one live run
//! against a real X display.

use image::{Rgb, RgbImage};
use serde_json::{Value, json};

use crate::{Button, Display, Fail, Key, Modifier, Screen, run};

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
