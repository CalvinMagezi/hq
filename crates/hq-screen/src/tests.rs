//! The portable half against a screen that only writes down what it is told, plus one live run
//! against a real X display.

use base64::Engine;
use image::{Rgb, RgbImage};
use serde_json::{Value, json};

use std::sync::Mutex;
use std::sync::atomic::AtomicU32;
use std::time::{Duration, Instant};

use crate::elements::{self, Tree};
use crate::takeover::Watch;
use crate::unlock::{self, Lock};
use crate::{Adb, Button, Display, Element, Fail, Key, Modifier, Screen, call_phone, phones, run};

#[derive(Default)]
struct Fake {
    log: Vec<String>,
    /// The call, counted from the start, that fails.
    fail_at: Option<usize>,
    missing: Vec<&'static str>,
    shade: u8,
    elements: Vec<Element>,
    /// Whether it presses by itself, as a Mac and the app do.
    native: bool,
    pointer: Option<(i32, i32)>,
    watch: Option<&'static Mutex<Watch>>,
    lock: Option<&'static FakeLock>,
    /// How many times it is asked for its displays before it has any: asleep, then awake.
    dark: u32,
    windows: Vec<crate::private::Window>,
    /// The table of words reading a picture of it gives, where it reads pictures.
    reads: Option<String>,
    /// Whether it can bring a window to the front.
    raises: bool,
    /// What an app says is in it when asked itself, as a Mac can.
    own: Vec<Element>,
    /// The app it says it read.
    app: Option<&'static str>,
    /// What the next reads find, before `elements` is there; an empty entry fails the read.
    coming: Vec<Option<Vec<Element>>>,
}

/// A lock that says what it is told to, one answer per question; the last one stays.
#[derive(Default)]
struct FakeLock {
    locked: Mutex<Vec<bool>>,
    password: Mutex<Option<String>>,
}

impl FakeLock {
    fn says(locked: &[bool], password: Option<&str>) -> &'static Self {
        Box::leak(Box::new(Self {
            locked: Mutex::new(locked.to_vec()),
            password: Mutex::new(password.map(str::to_string)),
        }))
    }
}

impl Lock for FakeLock {
    fn locked(&self) -> Option<bool> {
        let mut answers = self.locked.lock().unwrap();
        if answers.len() > 1 {
            Some(answers.remove(0))
        } else {
            answers.first().copied()
        }
    }
    fn is_set(&self) -> bool {
        self.password.lock().unwrap().is_some()
    }
    fn password(&self) -> Option<String> {
        self.password.lock().unwrap().clone()
    }
    fn store(&self, password: &str) -> Result<(), Fail> {
        *self.password.lock().unwrap() = Some(password.into());
        Ok(())
    }
    fn forget(&self) -> Result<(), Fail> {
        *self.password.lock().unwrap() = None;
        Ok(())
    }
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
    fn asleep(&mut self) -> bool {
        self.dark > 0
    }
    fn displays(&mut self) -> Result<Vec<Display>, Fail> {
        if self.dark > 0 {
            self.dark -= 1;
            return Ok(Vec::new());
        }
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
    fn app_elements(&mut self, _: u32) -> Option<Result<Vec<Element>, Fail>> {
        (!self.own.is_empty()).then(|| Ok(self.own.clone()))
    }
    fn elements(&mut self, _: &Display) -> Result<Vec<Element>, Fail> {
        if self.reads.is_some() {
            return Err(("unsupported", "no names here".into()));
        }
        if !self.coming.is_empty() {
            return self
                .coming
                .remove(0)
                .ok_or(("screen_failed", "no app is in front".into()));
        }
        Ok(self.elements.clone())
    }
    fn front_app(&self) -> Option<&str> {
        self.app
    }
    fn read_picture(&mut self, _: &RgbImage) -> Option<Result<(String, u32), Fail>> {
        self.reads.clone().map(|tsv| Ok((tsv, 1)))
    }
    fn windows(&mut self) -> Result<Vec<crate::private::Window>, Fail> {
        Ok(self.windows.clone())
    }
    fn bring(&mut self, app: &str, window: Option<&crate::private::Window>) -> Result<(), Fail> {
        let at = window.and_then(|w| self.windows.iter().position(|o| o.id == w.id));
        match (self.raises, at) {
            (true, Some(at)) => {
                let front = self.windows.remove(at);
                self.windows.insert(0, front);
                self.note(format!("bring {app}"))
            }
            _ => Err(("unsupported", "this screen cannot".into())),
        }
    }
    fn press(&mut self, index: usize, _: &Element) -> Result<bool, Fail> {
        if self.native {
            self.note(format!("press {index}"))?;
        }
        Ok(self.native)
    }
    fn pointer_at(&mut self) -> Option<(i32, i32)> {
        self.pointer
    }
    fn watch(&mut self) -> Option<&'static Mutex<Watch>> {
        self.watch
    }
    fn pointer(&mut self, at: (i32, i32), held: Option<Button>) -> Result<(), Fail> {
        if self.pointer.is_some() {
            self.pointer = Some(at);
        }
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
    fn lock(&mut self) -> Option<&'static dyn Lock> {
        self.lock.map(|l| l as &dyn Lock)
    }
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
    let fix = status["fix"].as_str().unwrap();
    assert!(fix.contains("under Accessibility"), "{fix}");
    assert!(failed.1.contains("remove it with"), "{}", failed.1);
}

#[test]
fn a_status_says_locked_only_where_the_system_answers() {
    let mut fake = Fake {
        lock: Some(FakeLock::says(&[true], None)),
        ..Fake::default()
    };
    let status = run::call(&mut fake, "screen.status", &json!({})).unwrap();
    assert_eq!(status["locked"], true);
    let status = run::call(&mut Fake::default(), "screen.status", &json!({})).unwrap();
    assert!(status.get("locked").is_none());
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
    assert!(failed.1.contains("no display 7: it has 2"), "{}", failed.1);
}

#[test]
fn a_display_that_was_asleep_is_waited_for() {
    let mut fake = Fake {
        dark: 3,
        ..Fake::default()
    };
    let look = run::call(&mut fake, "screen.look", &json!({})).unwrap();
    assert_eq!(look["display"], 1);
}

#[test]
fn a_status_says_a_sleeping_display_can_be_looked_at_without_waking_it() {
    let mut fake = Fake {
        dark: 2,
        ..Fake::default()
    };
    let status = run::call(&mut fake, "screen.status", &json!({})).unwrap();
    assert_eq!(status["can_look"], true);
    assert_eq!(status["can_act"], true);
    assert!(status["note"].as_str().unwrap().contains("asleep"));
    // Only the status's own question was asked: nothing was woken or waited for.
    assert_eq!(fake.dark, 1);
}

#[test]
fn a_computer_with_no_display_says_why() {
    let mut fake = Fake {
        dark: u32::MAX,
        ..Fake::default()
    };
    let failed = run::call(&mut fake, "screen.look", &json!({})).unwrap_err();
    assert_eq!(failed.0, "display");
    assert!(failed.1.contains("no display"), "{}", failed.1);
}

fn typed(fake: &Fake) -> Vec<&str> {
    fake.log
        .iter()
        .filter(|l| l.starts_with("text ") || l.starts_with("Return"))
        .map(String::as_str)
        .collect()
}

#[test]
fn a_locked_computer_gets_the_stored_password_and_an_open_one_gets_nothing() {
    let strikes = AtomicU32::new(0);
    let mut fake = Fake {
        lock: Some(FakeLock::says(&[false], Some("open sesame"))),
        ..Fake::default()
    };
    let out = unlock::unlock(&mut fake, &strikes).unwrap();
    assert_eq!(out["was_locked"], false);
    assert!(fake.log.is_empty(), "{:?}", fake.log);

    // Locked when asked and after waking, open once it has been typed.
    fake.lock = Some(FakeLock::says(&[true, true, false], Some("open sesame")));
    let out = unlock::unlock(&mut fake, &strikes).unwrap();
    assert_eq!(out, json!({"locked": false, "was_locked": true}));
    assert_eq!(
        typed(&fake),
        ["text open sesame", "Return down", "Return up"]
    );

    // Opened by someone at the computer while the password box was coming up.
    fake.log.clear();
    fake.lock = Some(FakeLock::says(&[true, false], Some("open sesame")));
    unlock::unlock(&mut fake, &strikes).unwrap();
    assert!(typed(&fake).is_empty());
}

#[test]
fn a_password_that_does_not_work_is_tried_twice_and_then_left_alone() {
    let strikes = AtomicU32::new(0);
    let mut fake = Fake {
        lock: Some(FakeLock::says(&[true], Some("wrong"))),
        ..Fake::default()
    };
    for _ in 0..2 {
        assert_eq!(
            unlock::unlock(&mut fake, &strikes).unwrap_err().0,
            "unlock_failed"
        );
    }
    fake.log.clear();
    assert_eq!(
        unlock::unlock(&mut fake, &strikes).unwrap_err().0,
        "unlock_paused"
    );
    assert!(fake.log.is_empty());
    // Storing it again, which only the computer itself can, starts the count over.
    unlock::store(&mut fake, &json!({"password": "right"}), &strikes).unwrap();
    assert_eq!(
        unlock::unlock(&mut fake, &strikes).unwrap_err().0,
        "unlock_failed"
    );
}

#[test]
fn unlocking_needs_the_owner_a_mac_and_a_password_it_can_type() {
    let strikes = AtomicU32::new(0);
    let mut fake = Fake::default();
    assert_eq!(
        unlock::unlock(&mut fake, &strikes).unwrap_err().0,
        "unsupported"
    );
    fake.lock = Some(FakeLock::says(&[true], None));
    for method in ["screen.unlock", "screen.clipboard"] {
        let refused = run::call(&mut fake, method, &json!({"owner": false})).unwrap_err();
        assert_eq!(refused.0, "owner_only", "{method}");
    }
    assert_eq!(
        unlock::unlock(&mut fake, &strikes).unwrap_err().0,
        "unlock_not_set"
    );
    for bad in ["", "two\nlines"] {
        let refused = unlock::store(&mut fake, &json!({ "password": bad }), &strikes).unwrap_err();
        assert_eq!(refused.0, "invalid");
    }
    assert!(fake.log.is_empty());
    let status = run::call(&mut fake, "screen.status", &json!({})).unwrap();
    assert_eq!(status["unlock"], false);
}

/// Copies `text` on the test's own X connection, and answers whoever asks for it.
#[cfg(target_os = "linux")]
fn copy_on_x(text: &'static str) {
    use x11rb::connection::Connection;
    use x11rb::protocol::Event;
    use x11rb::protocol::xproto::{
        ConnectionExt as _, CreateWindowAux, EventMask, PropMode, SelectionNotifyEvent, WindowClass,
    };
    let (ready, started) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let (conn, screen) = x11rb::connect(None).unwrap();
        let root = conn.setup().roots[screen].root;
        let atom = |name: &str| {
            conn.intern_atom(false, name.as_bytes())
                .unwrap()
                .reply()
                .unwrap()
                .atom
        };
        let (clipboard, utf8) = (atom("CLIPBOARD"), atom("UTF8_STRING"));
        let window = conn.generate_id().unwrap();
        conn.create_window(
            0,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new(),
        )
        .unwrap();
        conn.set_selection_owner(window, clipboard, x11rb::CURRENT_TIME)
            .unwrap();
        conn.flush().unwrap();
        ready.send(()).unwrap();
        while let Ok(event) = conn.wait_for_event() {
            let Event::SelectionRequest(ask) = event else {
                continue;
            };
            conn.change_property(
                PropMode::REPLACE,
                ask.requestor,
                ask.property,
                utf8,
                8,
                text.len() as u32,
                text.as_bytes(),
            )
            .unwrap();
            let told = SelectionNotifyEvent {
                response_type: 31,
                sequence: 0,
                time: ask.time,
                requestor: ask.requestor,
                selection: ask.selection,
                target: ask.target,
                property: ask.property,
            };
            conn.send_event(false, ask.requestor, EventMask::NO_EVENT, told)
                .unwrap();
            conn.flush().unwrap();
        }
    });
    started.recv().unwrap();
}

/// The tests that put windows on the X server take turns: there is one screen and one pointer.
#[cfg(target_os = "linux")]
static X_DESK: Mutex<()> = Mutex::new(());

/// The whole road on a real X server: a terminal window is clicked, typed into and looked at.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs an X display and xterm: xvfb-run -a -s -noreset cargo test -p hq-screen -- --ignored"]
fn a_real_x_display_takes_a_click_and_typing() {
    use std::process::Command;
    use std::time::Duration;

    let _desk = X_DESK.lock().unwrap_or_else(|e| e.into_inner());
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
    assert_eq!(status["can_copy"], true, "{status}");
    let empty = crate::call("screen.clipboard", &json!({"owner": true})).unwrap();
    assert_eq!(empty["text"], "");
    copy_on_x("code 4821 ☃");
    let copied = crate::call("screen.clipboard", &json!({"owner": true})).unwrap();
    assert_eq!(copied["text"], "code 4821 ☃");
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
    // HQ's own pointer is where it left it; then a person moves it, and HQ stops.
    let at = |x: f64| json!({"actions": [{"type": "move", "x": x, "y": x}]});
    let again = crate::call("screen.act", &at(0.2));
    let mut theirs = at(0.7);
    theirs["owner"] = json!(true);
    let moved = crate::call("screen.act", &theirs);
    let stopped = crate::call("screen.act", &at(0.3));
    let _ = xterm.kill();
    let _ = xterm.wait();
    let typed = std::fs::read_to_string(&out);
    let _ = std::fs::remove_dir_all(&dir);

    assert_eq!(done.unwrap()["done"], 3);
    assert_eq!(typed.unwrap(), "Hello, HQ! {é ☃} 123\nsecond line\n");
    assert_eq!(after.unwrap()["unchanged"], false);
    again.unwrap();
    moved.unwrap();
    assert_eq!(stopped.unwrap_err().0, "taken_over");
}

/// One app on a real X server: two terminals on top of each other, and only one of them is
/// pictured, read, brought forward and typed into.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "needs an X display, xterm and tesseract, with or without a window manager: xvfb-run -a -s -noreset cargo test -p hq-screen one_app_on -- --ignored"]
fn one_app_on_a_real_x_display_shows_and_takes_only_itself() {
    use std::process::Command;
    use std::time::Duration;

    let _desk = X_DESK.lock().unwrap_or_else(|e| e.into_inner());
    // The other test ends with a person having taken the pointer, which this process remembers.
    *crate::takeover::COMPUTER
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Watch::new();
    let dir = std::env::temp_dir().join(format!("hq-screen-app-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("typed.txt");
    let terminal = |class: &str, geometry: &str, script: &str| {
        Command::new("xterm")
            .args([
                "-class",
                class,
                "-geometry",
                geometry,
                "-fa",
                "Mono",
                "-fs",
                "14",
            ])
            .args(["-bg", "white", "-fg", "black", "-e", "sh", "-c", script])
            .arg(&out)
            .spawn()
            .expect("xterm")
    };
    let mut wanted = terminal("Wanted", "40x12+0+0", "echo MINE; cat > \"$0\"");
    std::thread::sleep(Duration::from_secs(2));
    // Opened after it, so in front of it, over its right and lower part.
    let mut other = terminal("Other", "40x12+200+100", "echo SECRET; sleep 30");
    std::thread::sleep(Duration::from_secs(2));

    let app = json!({"app": "Wanted"});
    let whole = crate::call("screen.look", &json!({})).unwrap();
    let covered = crate::call("screen.app_look", &app);
    let read_covered = crate::call("screen.app_ui", &app);
    // Typing alone needs no place, so it goes ahead once the app is in front.
    let typed_call = crate::call(
        "screen.app_act",
        &json!({"app": "Wanted", "actions": [
            {"type": "type", "text": "only here\n"},
        ]}),
    );
    std::thread::sleep(Duration::from_secs(1));
    let in_front = crate::call("screen.app_look", &app);
    let missing = crate::call("screen.app_look", &json!({"app": "Nobody"}));
    let _ = (wanted.kill(), other.kill());
    let _ = (wanted.wait(), other.wait());
    let typed = std::fs::read_to_string(&out);
    let _ = std::fs::remove_dir_all(&dir);

    let dark = |shot: &Value| {
        let picture = picture_of(shot);
        let black = picture
            .pixels()
            .filter(|p| p.0.iter().all(|c| *c < 16))
            .count();
        black as f64 / f64::from(picture.width() * picture.height())
    };
    let covered = covered.unwrap();
    let in_front = in_front.unwrap();
    assert!(
        covered["width"].as_u64() < whole["width"].as_u64(),
        "{covered}"
    );
    assert!(
        dark(&covered) > 0.2,
        "the other terminal is black: {}",
        dark(&covered)
    );
    assert!(
        dark(&in_front) < 0.1,
        "nothing is over it now: {}",
        dark(&in_front)
    );
    let words = read_covered.unwrap()["elements"].to_string();
    assert!(words.contains("MINE"), "{words}");
    assert!(!words.contains("SECRET"), "{words}");
    typed_call.unwrap();
    assert_eq!(typed.unwrap(), "only here\n");
    let why = missing.unwrap_err().1;
    assert!(why.contains("Other"), "{why}");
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
            .map(|l| l.replace("input keyevent 224 >/dev/null 2>&1; ", ""))
            .filter_map(|l| l.strip_prefix("-s S1 shell input ").map(str::to_string))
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

#[test]
fn a_waiting_look_wakes_a_phone_once() {
    // Waking again while it waits would light a phone that was locked in the meantime.
    let adb = FakeAdb::default();
    let first = call_phone(
        &adb,
        "S1",
        "screen.phone_look",
        &json!({"patches": true}),
        None,
    )
    .unwrap();
    adb.asked.borrow_mut().clear();
    let ask = json!({"patches": true, "since": first["etag"], "wait_ms": 1500});
    let still = call_phone(&adb, "S1", "screen.phone_look", &ask, None).unwrap();
    assert_eq!(still["unchanged"], true);
    let asked = adb.asked.borrow();
    let count = |end: &str| asked.iter().filter(|l| l.ends_with(end)).count();
    assert!(count("screencap -p") > 1, "{asked:?}");
    let woken = asked.iter().filter(|l| l.contains("keyevent 224")).count();
    assert_eq!(woken, 1, "{asked:?}");
}

/// A phone whose `screencap | gzip` answers, with the dots of a small grey screen.
#[derive(Default)]
struct PackingAdb(std::cell::RefCell<Vec<String>>);

impl Adb for PackingAdb {
    fn run(&self, args: &[&str]) -> Result<Vec<u8>, Fail> {
        let line = args.join(" ");
        self.0.borrow_mut().push(line.clone());
        Ok(if line.ends_with("window displays") {
            b"cur=108x240".to_vec()
        } else if line.ends_with("screencap 2>/dev/null | gzip -1") {
            let mut raw: Vec<u8> = [108u32, 240, 1, 1]
                .iter()
                .flat_map(|w| w.to_le_bytes())
                .collect();
            raw.extend([90u8, 90, 90, 255].repeat(108 * 240));
            let mut packed = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
            std::io::Write::write_all(&mut packed, &raw).expect("packs");
            packed.finish().expect("packs")
        } else if line.ends_with("screencap -p") {
            let mut png = std::io::Cursor::new(Vec::new());
            RgbImage::from_pixel(108, 240, image::Rgb([90, 90, 90]))
                .write_to(&mut png, image::ImageFormat::Png)
                .expect("a small png");
            png.into_inner()
        } else {
            Vec::new()
        })
    }
}

#[test]
fn a_phones_packed_dots_are_its_picture_and_a_tap_then_goes_in_one_trip() {
    // A serial of its own: what is remembered of a phone lasts as long as the program.
    let adb = PackingAdb::default();
    let shot = call_phone(&adb, "PACKED1", "screen.phone_look", &json!({}), None).unwrap();
    assert_eq!(
        (shot["width"].as_u64(), shot["height"].as_u64()),
        (Some(108), Some(240))
    );
    assert!(!adb.0.borrow().iter().any(|l| l.ends_with("screencap -p")));
    adb.0.borrow_mut().clear();
    let tap = json!({"owner": true, "actions": [{"type": "click", "x": 0.5, "y": 0.5}]});
    call_phone(&adb, "PACKED1", "screen.phone_act", &tap, None).unwrap();
    assert_eq!(
        *adb.0.borrow(),
        ["-s PACKED1 shell input keyevent 224 >/dev/null 2>&1; input tap 54 120"]
    );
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
            Some("elements") => json!({ "windows": [
                { "id": 0, "role": "other", "name": "", "x": 0, "y": 0, "w": 1080, "h": 2400, "children": [
                    { "id": 1, "role": "button", "name": "", "x": 100, "y": 200, "w": 300, "h": 100, "children": [
                        { "id": 2, "role": "text", "name": "Allow", "x": 120, "y": 220, "w": 90, "h": 40 }
                    ]}
                ]}
            ]}),
            // The app could not press it itself.
            Some("press") => json!({ "done": false }),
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

fn thing(role: &str, name: &str, x: i32, y: i32) -> Element {
    Element {
        role: role.into(),
        name: name.into(),
        x,
        y,
        width: 100,
        height: 20,
        ..Element::default()
    }
}

/// On the main display, which starts at 101.
fn page() -> Vec<Element> {
    vec![
        thing("text", "Sign in", 300, 100),
        thing("button", "Authorize", 500, 300),
        thing("link", "Authorize", 500, 400),
        thing("field", "Email", 500, 200),
        thing("button", "Elsewhere", 0, 0),
    ]
}

#[test]
fn a_named_thing_is_clicked_in_its_middle_unless_the_screen_can_press_it() {
    let mut fake = Fake {
        elements: page(),
        ..Fake::default()
    };
    act(
        &mut fake,
        json!([{"type": "press", "name": " authorize ", "role": "button"}]),
    )
    .unwrap();
    assert_eq!(fake.log, ["move 550,310", "Left down 1", "Left up 1"]);
    fake.log.clear();
    fake.native = true;
    act(
        &mut fake,
        json!([{"type": "press", "name": "Authorize", "nth": 2}]),
    )
    .unwrap();
    assert_eq!(fake.log, ["press 2"]);
}

#[test]
fn a_name_that_is_shared_missing_or_on_another_display_presses_nothing() {
    let mut fake = Fake {
        elements: page(),
        ..Fake::default()
    };
    let why = |fake: &mut Fake, step: Value| act(fake, json!([step])).unwrap_err().1;
    let two = why(&mut fake, json!({"type": "press", "name": "Authorize"}));
    assert!(two.contains("button, link"), "{two}");
    // Part of a name is not the name.
    let part = why(&mut fake, json!({"type": "press", "name": "Author"}));
    assert!(part.contains("nothing on the screen is called"), "{part}");
    why(&mut fake, json!({"type": "press", "name": "Elsewhere"}));
    why(&mut fake, json!({"type": "press", "name": " "}));
    assert!(fake.log.is_empty(), "{:?}", fake.log);
}

#[test]
fn a_shared_name_means_the_control_and_nth_counts_as_the_list_numbers_it() {
    let mut fake = Fake {
        elements: vec![
            thing("text", "Save", 300, 100),
            thing("text", "Save", 300, 150),
            thing("button", "Save", 500, 300),
            thing("button", "Save", 500, 400),
            thing("text", "Sign in", 300, 500),
            thing("button", "Sign in", 500, 500),
        ],
        native: true,
        ..Fake::default()
    };
    act(
        &mut fake,
        json!([{"type": "press", "name": "Sign in"}, {"type": "press", "name": "Save", "role": "button", "nth": 2}]),
    )
    .unwrap();
    assert_eq!(fake.log, ["press 5", "press 3"]);
    // Both texts and buttons are numbered: without a role, a press means the buttons.
    fake.log.clear();
    act(
        &mut fake,
        json!([{"type": "press", "name": "Save", "nth": 2}]),
    )
    .unwrap();
    assert_eq!(fake.log, ["press 3"]);
    // Only the buttons are numbered.
    fake.elements.remove(1);
    fake.log.clear();
    act(
        &mut fake,
        json!([{"type": "press", "name": "Save", "nth": 1}]),
    )
    .unwrap();
    assert_eq!(fake.log, ["press 1"]);
}

#[test]
fn a_name_is_matched_as_a_keyboard_types_it_but_still_whole() {
    let mut fake = Fake {
        elements: vec![
            thing("button", "Don’t\u{200e} Allow", 500, 100),
            thing("menu", "Open…", 500, 200),
            thing("menu", "Open Recent", 500, 300),
        ],
        native: true,
        ..Fake::default()
    };
    act(
        &mut fake,
        json!([{"type": "press", "name": "don't allow"}, {"type": "press", "name": "Open..."}]),
    )
    .unwrap();
    assert_eq!(fake.log, ["press 0", "press 1"]);
    // A short name ending in dots is a whole name, not the start of one.
    fake.elements.remove(1);
    fake.log.clear();
    let why = act(&mut fake, json!([{"type": "press", "name": "Open…"}]))
        .unwrap_err()
        .1;
    assert!(why.contains("nothing on the screen is called"), "{why}");
    assert!(fake.log.is_empty(), "{:?}", fake.log);
}

#[test]
fn a_miss_says_what_is_close_in_another_role_or_on_another_display() {
    let mut fake = Fake {
        elements: page(),
        ..Fake::default()
    };
    let why = |fake: &mut Fake, step: Value| act(fake, json!([step])).unwrap_err().1;
    let near = why(&mut fake, json!({"type": "press", "name": "Author"}));
    assert!(near.contains("Close to it: \"Authorize\"."), "{near}");
    let role = why(
        &mut fake,
        json!({"type": "press", "name": "Sign in", "role": "button"}),
    );
    assert!(role.contains("it is there as text"), "{role}");
    let away = why(&mut fake, json!({"type": "press", "name": "Elsewhere"}));
    assert!(away.contains("pass display 0"), "{away}");
    assert!(fake.log.is_empty(), "{:?}", fake.log);
}

#[test]
fn a_step_by_name_waits_a_moment_for_what_it_names() {
    let button = thing("button", "Continue", 500, 300);
    let grey = Element {
        disabled: true,
        ..button.clone()
    };
    // Not there, then unreadable for a moment, then greyed out, then ready.
    let mut fake = Fake {
        coming: vec![Some(Vec::new()), None, Some(vec![grey.clone()])],
        elements: vec![button],
        native: true,
        ..Fake::default()
    };
    act(&mut fake, json!([{"type": "press", "name": "Continue"}])).unwrap();
    assert_eq!(fake.log, ["press 0"]);
    // What stays greyed out is still refused.
    let mut fake = Fake {
        elements: vec![grey],
        native: true,
        ..Fake::default()
    };
    let why = act(&mut fake, json!([{"type": "press", "name": "Continue"}]))
        .unwrap_err()
        .1;
    assert!(why.contains("greyed out"), "{why}");
}

#[test]
fn a_read_names_its_app_and_says_when_the_window_is_on_another_display() {
    let mut fake = Fake {
        elements: vec![
            thing("menu", "Apple", 101, 0),
            thing("button", "One", 0, 0),
            thing("button", "Two", 0, 50),
        ],
        app: Some("Safari"),
        ..Fake::default()
    };
    let out = run::call(&mut fake, "screen.ui", &json!({})).unwrap();
    assert_eq!(out["app"], "Safari");
    assert_eq!(out["elsewhere"], 0);
    let there = run::call(&mut fake, "screen.ui", &json!({"display": 0})).unwrap();
    assert!(there.get("elsewhere").is_none(), "{there}");
    // A password app read by mistake is still kept from HQ.
    fake.app = Some("1Password");
    let why = run::call(&mut fake, "screen.ui", &json!({})).unwrap_err();
    assert_eq!(why.0, "private_app");
    assert!(run::call(&mut fake, "screen.ui", &json!({"owner": true})).is_ok());
}

#[test]
fn filling_a_field_replaces_what_it_held() {
    let mut fake = Fake {
        elements: page(),
        ..Fake::default()
    };
    act(
        &mut fake,
        json!([{"type": "fill", "name": "Email", "text": "me@example.com"}]),
    )
    .unwrap();
    assert_eq!(
        fake.log,
        [
            "move 550,210",
            "Left down 1",
            "Left up 1",
            "Ctrl down",
            "Char('a') down",
            "Char('a') up",
            "Ctrl up",
            "text me@example.com",
        ]
    );
}

#[test]
fn the_list_names_what_is_on_the_display_and_numbers_what_shares_a_name() {
    let mut fake = Fake {
        elements: vec![
            thing("button", "Open", 101, 0),
            thing("button", "Open", 101, 500),
            thing("other", "", 200, 200),
            thing("button", "Off screen", -500, 0),
        ],
        ..Fake::default()
    };
    let out = run::call(&mut fake, "screen.ui", &json!({})).unwrap();
    let rows = out["elements"].as_array().unwrap();
    assert_eq!(rows.len(), 2, "{out}");
    assert_eq!(rows[0]["nth"], 1);
    assert_eq!(rows[1]["nth"], 2);
    assert_eq!(rows[1]["x"], json!(0.025));
    assert_eq!(out["more"], false);
}

#[test]
fn asked_about_a_place_the_list_holds_only_what_is_under_it() {
    let mut fake = Fake {
        elements: vec![
            thing("button", "Open", 101, 0),
            thing("button", "Send", 101, 500),
            // A pane over the whole display is not what a click presses.
            Element {
                width: 5_000,
                height: 5_000,
                ..thing("other", "Trash", 101, 0)
            },
        ],
        ..Fake::default()
    };
    let all = run::call(&mut fake, "screen.ui", &json!({})).unwrap();
    let send = &all["elements"][1];
    assert_eq!(send["name"], "Send");
    let under = |fake: &mut Fake, x: Value, y: Value| {
        let out = run::call(fake, "screen.ui", &json!({"at": {"x": x, "y": y}})).unwrap();
        assert_eq!(out["at"], true);
        out["elements"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["name"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        under(&mut fake, send["x"].clone(), send["y"].clone()),
        ["Send"]
    );
    assert!(under(&mut fake, json!(0.9), json!(0.9)).is_empty());
}

#[test]
fn a_control_is_named_by_the_words_inside_it_and_they_are_not_listed_twice() {
    let node = |role: &str, name: &str, children| Tree {
        element: thing(role, name, 200, 200),
        handle: name.to_string(),
        children,
    };
    let tree = node(
        "other",
        "",
        vec![
            node("button", "", vec![node("text", "Sign in", vec![])]),
            node("link", "Help", vec![node("text", "Help", vec![])]),
            node("text", "Welcome", vec![]),
        ],
    );
    let mut out = Vec::new();
    elements::flatten(tree, false, &mut out);
    let named: Vec<(&str, &str)> = out
        .iter()
        .map(|(e, _)| (e.role.as_str(), e.name.as_str()))
        .collect();
    assert_eq!(
        named,
        [("button", "Sign in"), ("link", "Help"), ("text", "Welcome")]
    );
}

#[test]
fn hq_stops_when_the_person_moves_the_pointer_and_stays_away_for_a_while() {
    let start = Instant::now();
    let later = |seconds| start + Duration::from_secs(seconds);
    let mut watch = Watch::new();
    assert!(watch.check((0, 0), start).is_ok());
    watch.left((100, 100), start);
    assert!(watch.check((102, 101), later(1)).is_ok());
    assert_eq!(
        watch.check((300, 100), later(2)).unwrap_err().0,
        "taken_over"
    );
    // Still theirs while they are moving, and for a minute after.
    assert!(watch.check((300, 100), later(30)).is_err());
    assert!(watch.check((400, 100), later(50)).is_err());
    assert!(watch.check((400, 100), later(100)).is_err());
    assert!(watch.check((400, 100), later(111)).is_ok());
    // A pointer moved long after HQ finished says nothing.
    watch.left((1, 1), later(120));
    assert!(watch.check((900, 900), later(120 + 3600)).is_ok());
}

#[test]
fn a_moved_pointer_stops_hqs_next_step_and_never_the_owners_own() {
    static WATCH: Mutex<Watch> = Mutex::new(Watch::new());
    let mut fake = Fake {
        pointer: Some((0, 0)),
        watch: Some(&WATCH),
        ..Fake::default()
    };
    let click = json!([{"type": "click", "x": 0.5, "y": 0.5}]);
    act(&mut fake, click.clone()).unwrap();
    fake.pointer = Some((5, 5));
    fake.log.clear();
    let (code, why) = act(&mut fake, click.clone()).unwrap_err();
    assert_eq!(code, "taken_over", "{why}");
    assert!(fake.log.is_empty(), "{:?}", fake.log);
    let owners = json!({ "actions": click, "owner": true });
    run::call(&mut fake, "screen.act", &owners).unwrap();
}

#[test]
fn a_phone_dump_lists_its_buttons_and_fields() {
    let dump = r#"<?xml version='1.0'?><hierarchy rotation="0"><node index="0" text="" class="android.widget.FrameLayout" content-desc="" bounds="[0,0][1000,2000]"><node text="" class="android.widget.LinearLayout" clickable="true" enabled="true" bounds="[0,100][1000,200]"><node text="Tom &amp; Jerry" class="android.widget.TextView" enabled="true" bounds="[10,110][500,190]" /></node><node text="secret" class="android.widget.EditText" content-desc="Password" password="true" enabled="true" bounds="[0,300][1000,400]" /><node text="Wi-Fi" class="android.widget.Switch" checkable="true" checked="true" enabled="false" bounds="[0,500][1000,600]" /></node></hierarchy>UI hierchary dumped to: /dev/tty"#;
    let found = crate::phone_ui::parse(dump);
    let rows: Vec<(&str, &str, &str, bool)> = found
        .iter()
        .map(|e| {
            (
                e.role.as_str(),
                e.name.as_str(),
                e.value.as_str(),
                e.disabled,
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("button", "Tom & Jerry", "", false),
            ("field", "Password", "", false),
            ("checkbox", "Wi-Fi", "on", true),
        ]
    );
    assert_eq!((found[0].y, found[0].height), (100, 100));
    // Rubbish and a cut dump do not panic.
    crate::phone_ui::parse("<node text=\"a\" bounds=\"[1][\"><node </node></node><");
}

#[test]
fn the_phone_apps_tree_is_listed_and_a_press_it_cannot_do_is_tapped() {
    let app = FakeApp::default();
    let listed = crate::call_app(&app, "screen.ui", &json!({}), false).unwrap();
    assert_eq!(listed["elements"].as_array().unwrap().len(), 1, "{listed}");
    assert_eq!(listed["elements"][0]["name"], "Allow");
    let press = json!({ "actions": [{ "type": "press", "name": "allow" }] });
    crate::call_app(&app, "screen.act", &press, false).unwrap();
    let did = app.did();
    let asked = &did[did.len() - 2..];
    assert_eq!(asked[0]["op"], "press");
    assert_eq!(asked[0]["id_on_screen"], 1);
    assert_eq!((&asked[0]["x"], &asked[0]["w"]), (&json!(100), &json!(300)));
    assert_eq!(asked[1]["op"], "tap");
    assert_eq!((&asked[1]["x"], &asked[1]["y"]), (&json!(250), &json!(250)));
}

/// A picture of one grey, with one square of it another.
fn shades(dot: Option<(u32, u32)>) -> RgbImage {
    RgbImage::from_fn(640, 384, |x, y| match dot {
        Some((dx, dy)) if x >= dx && x < dx + 8 && y >= dy && y < dy + 8 => Rgb([250, 0, 0]),
        _ => Rgb([90, 90, 90]),
    })
}

#[test]
fn only_the_squares_that_changed_are_listed_and_neighbours_are_joined() {
    let before = shades(None);
    assert!(crate::live::changed(&before, &before).is_empty());
    assert_eq!(
        crate::live::changed(&before, &shades(Some((70, 10)))),
        [(64, 0, 64, 64)]
    );
    // Over a corner: four squares, one rectangle.
    assert_eq!(
        crate::live::changed(&before, &shades(Some((124, 60)))),
        [(64, 0, 128, 128)]
    );
}

#[test]
fn a_live_look_sends_the_whole_picture_once_and_then_only_what_moved() {
    let first = crate::live::answer(shades(None), 60, None).unwrap();
    assert!(first["jpeg_b64"].is_string(), "{first}");
    let tag = first["etag"].as_str().unwrap();
    let same = crate::live::answer(shades(None), 60, Some(tag)).unwrap();
    assert_eq!(same["unchanged"], true);
    let moved = crate::live::answer(shades(Some((300, 200))), 60, Some(tag)).unwrap();
    assert_eq!(moved["patches"].as_array().unwrap().len(), 1, "{moved}");
    assert_eq!(moved["patches"][0]["x"], 256);
    assert_eq!(moved["patches"][0]["y"], 192);
    assert!(moved.get("jpeg_b64").is_none());
    // A picture this end no longer has: all of it again.
    let lost = crate::live::answer(shades(None), 60, Some("gone")).unwrap();
    assert!(lost["jpeg_b64"].is_string());
}

#[test]
fn a_look_that_waits_answers_when_something_changes_or_the_time_is_up() {
    let params = json!({ "patches": true, "wait_ms": 5000 });
    let mut looks = 0;
    let out = crate::live::waiting("screen.look", &params, || {
        looks += 1;
        Ok(json!({ "unchanged": looks < 3 }))
    })
    .unwrap();
    assert_eq!((looks, &out["unchanged"]), (3, &json!(false)));
    // An act never waits, and neither does a plain look.
    for (method, params) in [
        ("screen.act", params.clone()),
        ("screen.look", json!({ "wait_ms": 5000 })),
    ] {
        let mut looks = 0;
        crate::live::waiting(method, &params, || {
            looks += 1;
            Ok(json!({ "unchanged": true }))
        })
        .unwrap();
        assert_eq!(looks, 1);
    }
}

/// A password window over the middle of the main display (101..2102 across, 0..1001 down).
fn vault() -> crate::private::Window {
    crate::private::Window {
        app: "Bitwarden".into(),
        x: 601,
        y: 201,
        width: 600,
        height: 400,
        solid: true,
        ..crate::private::Window::default()
    }
}

#[test]
fn a_password_window_is_black_in_every_picture_but_the_owners() {
    let mut fake = Fake {
        shade: 200,
        windows: vec![vault()],
        ..Fake::default()
    };
    let middle = |fake: &mut Fake, params: Value| {
        let out = run::call(fake, "screen.look", &params).unwrap();
        let jpeg = base64::engine::general_purpose::STANDARD
            .decode(out["jpeg_b64"].as_str().unwrap())
            .unwrap();
        let picture = image::load_from_memory(&jpeg).unwrap().into_rgb8();
        picture.get_pixel(800, 400).0
    };
    let seen = middle(&mut fake, json!({"max_width": 2001}));
    assert!(seen.iter().all(|c| *c < 20), "{seen:?}");
    let owners = middle(&mut fake, json!({"max_width": 2001, "owner": true}));
    assert!(owners[0] > 150, "{owners:?}");
}

#[test]
fn hq_cannot_click_into_a_password_window_type_into_it_or_read_it() {
    let mut fake = Fake {
        windows: vec![vault()],
        ..Fake::default()
    };
    let refused = |fake: &mut Fake, params: Value, method: &str| {
        run::call(fake, method, &params).unwrap_err().0
    };
    let inside = json!({"actions": [{"type": "click", "x": 0.4, "y": 0.4}]});
    assert_eq!(
        refused(&mut fake, inside.clone(), "screen.act"),
        "private_app"
    );
    let typing = json!({"actions": [{"type": "type", "text": "x"}]});
    assert_eq!(refused(&mut fake, typing, "screen.act"), "private_app");
    assert_eq!(refused(&mut fake, json!({}), "screen.ui"), "private_app");
    assert!(
        fake.log.is_empty(),
        "nothing reached the computer: {:?}",
        fake.log
    );
    // It can still leave, and click beside it.
    let away = json!({"actions": [
        {"type": "key", "key": "tab", "mods": ["alt"]},
        {"type": "click", "x": 0.05, "y": 0.05},
    ]});
    run::call(&mut fake, "screen.act", &away).unwrap();
    // The owner is not kept out of anything.
    let mut owners = inside;
    owners["owner"] = json!(true);
    run::call(&mut fake, "screen.act", &owners).unwrap();
}

#[test]
fn a_screen_with_no_names_is_read_off_its_picture_but_not_filled() {
    let mut fake = Fake {
        reads: Some("5\t1\t1\t1\t1\t1\t100\t100\t80\t20\t96\tContinue".to_string()),
        ..Fake::default()
    };
    let list = run::call(&mut fake, "screen.ui", &json!({})).unwrap();
    assert_eq!(list["from_picture"], true);
    assert_eq!(list["elements"][0]["name"], "Continue");
    let press = json!({"actions": [{"type": "press", "name": "continue"}]});
    run::call(&mut fake, "screen.act", &press).unwrap();
    assert!(
        fake.log.iter().any(|l| l == "Left down 1"),
        "it is clicked, not asked to press itself: {:?}",
        fake.log
    );
    let fill = json!({"actions": [{"type": "fill", "name": "Continue", "text": "x"}]});
    let why = run::call(&mut fake, "screen.act", &fill).unwrap_err();
    assert_eq!(why.0, "unsupported", "{why:?}");
}

fn app_window(
    app: &str,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    id: u64,
) -> crate::private::Window {
    crate::private::Window {
        app: app.into(),
        x,
        y,
        width,
        height,
        solid: true,
        covers: true,
        id,
        ..crate::private::Window::default()
    }
}

/// On the main display (x 101, 2001 by 1001): a mail window over the right part of a browser.
fn desktop() -> Fake {
    Fake {
        shade: 200,
        windows: vec![
            app_window("Mail", 701, 101, 600, 400, 1),
            app_window("Web Browser", 201, 101, 800, 600, 2),
            app_window("Terminal", 1301, 501, 400, 300, 3),
        ],
        ..Fake::default()
    }
}

fn picture_of(out: &Value) -> RgbImage {
    let jpeg = base64::engine::general_purpose::STANDARD
        .decode(out["jpeg_b64"].as_str().unwrap())
        .unwrap();
    image::load_from_memory(&jpeg).unwrap().into_rgb8()
}

#[test]
fn a_look_at_one_app_is_cut_to_it_and_shows_nothing_else() {
    let mut fake = desktop();
    let out = run::call(&mut fake, "screen.app_look", &json!({"app": "web browser"})).unwrap();
    assert_eq!(
        (out["width"].as_u64(), out["height"].as_u64()),
        (Some(800), Some(600))
    );
    assert_eq!(out["app"], "web browser");
    assert_eq!(out["display"], 1);
    let picture = picture_of(&out);
    // Its own left side shows, and where Mail is over it is black.
    assert!(picture.get_pixel(100, 100).0[0] > 150);
    assert!(picture.get_pixel(700, 100).0.iter().all(|c| *c < 20));
    assert!(picture.get_pixel(700, 500).0[0] > 150);
}

#[test]
fn an_app_that_is_not_there_says_which_are_and_bad_names_are_refused() {
    let mut fake = desktop();
    fake.windows
        .push(app_window("1Password", 101, 0, 300, 300, 4));
    let why = run::call(&mut fake, "screen.app_look", &json!({"app": "Editor"})).unwrap_err();
    assert_eq!(why.0, "app_not_there");
    assert!(why.1.contains("Mail, Terminal, Web Browser."), "{}", why.1);
    for bad in ["", "  ", "-n", "/tmp/x.app", "..\\evil"] {
        let why = run::call(&mut fake, "screen.app_look", &json!({"app": bad})).unwrap_err();
        assert_eq!(why.0, "invalid", "{bad}");
    }
    let vault = run::call(&mut fake, "screen.app_look", &json!({"app": "1Password"}));
    assert_eq!(vault.unwrap_err().0, "private_app");
}

#[test]
fn a_dialog_brings_the_window_it_belongs_to_and_no_other() {
    let mut fake = desktop();
    fake.windows = vec![
        app_window("Editor", 601, 301, 200, 150, 1),
        app_window("Editor", 401, 101, 600, 500, 2),
        app_window("Editor", 1401, 101, 600, 500, 3),
    ];
    let out = run::call(&mut fake, "screen.app_look", &json!({"app": "Editor"})).unwrap();
    // The dialog and the window under it: the third one, off to the side, stays out.
    assert_eq!(
        (out["width"].as_u64(), out["height"].as_u64()),
        (Some(600), Some(500))
    );
}

#[test]
fn a_click_has_to_land_on_the_app_and_typing_has_to_go_to_it() {
    let click = |x: f64, y: f64| json!({"app": "Web Browser", "actions": [{"type": "click", "x": x, "y": y}]});
    let act = |fake: &mut Fake, params: Value| run::call(fake, "screen.app_act", &params);

    // In front, a click lands at the place as a fraction of the app's own picture.
    let mut fake = desktop();
    fake.windows.swap(0, 1);
    act(&mut fake, click(0.5, 0.5)).unwrap();
    assert!(
        fake.log.iter().any(|l| l == "move 601,401"),
        "{:?}",
        fake.log
    );

    let typing = json!({"app": "Web Browser", "actions": [{"type": "type", "text": "hi"}]});
    act(&mut fake, typing.clone()).unwrap();

    // A shortcut to another app is refused, one within it is not.
    for key in [
        json!({"type": "key", "key": "tab", "mods": ["alt"]}),
        json!({"type": "key", "key": "l", "mods": ["cmd"]}),
    ] {
        let why = act(&mut fake, json!({"app": "Web Browser", "actions": [key]})).unwrap_err();
        assert_eq!(why.0, "only_app", "{}", why.1);
    }
    let tab =
        json!({"app": "Web Browser", "actions": [{"type": "key", "key": "l", "mods": ["ctrl"]}]});
    act(&mut fake, tab).unwrap();

    // Behind another window, and this screen cannot bring it forward: nothing reaches it.
    let mut behind = desktop();
    let why = act(&mut behind, typing).unwrap_err();
    assert_eq!(why.0, "unsupported", "{}", why.1);
    assert!(behind.log.is_empty(), "{:?}", behind.log);
}

#[test]
fn a_click_where_another_app_is_does_not_happen() {
    let mut fake = desktop();
    // The browser has the keyboard, with a small palette of another app floating over it.
    fake.windows = vec![
        crate::private::Window {
            solid: false,
            ..app_window("Palette", 201, 101, 90, 90, 9)
        },
        app_window("Web Browser", 201, 101, 800, 600, 2),
    ];
    let click = json!({"app": "Web Browser", "actions": [{"type": "click", "x": 0.02, "y": 0.02}]});
    let why = run::call(&mut fake, "screen.app_act", &click).unwrap_err();
    assert_eq!(why.0, "only_app");
    assert!(why.1.contains("Palette"), "{}", why.1);
    assert!(fake.log.is_empty(), "{:?}", fake.log);
}

#[test]
fn names_outside_the_app_are_neither_listed_nor_pressed() {
    let button = |name: &str, x: i32, y: i32| Element {
        role: "button".into(),
        name: name.into(),
        x,
        y,
        width: 40,
        height: 20,
        ..Element::default()
    };
    let mut fake = desktop();
    fake.windows.swap(0, 1);
    fake.native = true;
    fake.elements = vec![button("Delete mail", 1100, 300), button("Reload", 300, 200)];
    let list = run::call(&mut fake, "screen.app_ui", &json!({"app": "Web Browser"})).unwrap();
    let names: Vec<&str> = list["elements"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["name"].as_str())
        .collect();
    assert_eq!(names, ["Reload"]);
    let press =
        |name: &str| json!({"app": "Web Browser", "actions": [{"type": "press", "name": name}]});
    let why = run::call(&mut fake, "screen.app_act", &press("Delete mail")).unwrap_err();
    assert_eq!(why.0, "invalid", "{}", why.1);
    // The second of the screen's list is still the one pressed.
    run::call(&mut fake, "screen.app_act", &press("Reload")).unwrap();
    assert!(fake.log.iter().any(|l| l == "press 1"), "{:?}", fake.log);
}

#[test]
fn a_named_button_under_another_window_is_not_clicked() {
    let mut fake = desktop();
    fake.windows = vec![
        crate::private::Window {
            solid: false,
            ..app_window("Notice", 291, 191, 90, 90, 9)
        },
        app_window("Web Browser", 201, 101, 800, 600, 2),
    ];
    // The app names it, and it cannot be pressed by name, so it would be clicked where it is.
    fake.own = vec![Element {
        role: "button".into(),
        name: "Reload".into(),
        x: 300,
        y: 200,
        width: 40,
        height: 20,
        ..Element::default()
    }];
    let press = json!({"app": "Web Browser", "actions": [{"type": "press", "name": "Reload"}]});
    let why = run::call(&mut fake, "screen.app_act", &press).unwrap_err();
    assert_eq!(why.0, "only_app", "{}", why.1);
    assert!(fake.log.is_empty(), "{:?}", fake.log);
}

#[test]
fn a_button_in_a_small_app_window_is_still_found_under_a_place() {
    let mut fake = Fake {
        windows: vec![app_window("Editor", 201, 101, 300, 120, 1)],
        elements: vec![Element {
            role: "button".into(),
            name: "Delete".into(),
            x: 301,
            y: 141,
            width: 100,
            height: 40,
            ..Element::default()
        }],
        ..Fake::default()
    };
    let at = json!({"app": "Editor", "at": {"x": 0.5, "y": 0.5}});
    let list = run::call(&mut fake, "screen.app_ui", &at).unwrap();
    assert_eq!(list["elements"][0]["name"], "Delete", "{list}");
}

#[test]
fn an_app_behind_others_is_brought_forward_and_clicked_only_once_it_was_seen() {
    let act = |action: Value| json!({"app": "Web Browser", "actions": [action]});
    let mut fake = desktop();
    fake.raises = true;
    // The covered part could not be seen, so a click waits for a new look.
    let click = act(json!({"type": "click", "x": 0.9, "y": 0.1}));
    let why = run::call(&mut fake, "screen.app_act", &click).unwrap_err();
    assert!(why.1.contains("brought it to the front"), "{}", why.1);
    assert_eq!(fake.log, ["bring Web Browser"]);
    run::call(&mut fake, "screen.app_act", &click).unwrap();

    // Typing needs no place, so it goes ahead at once.
    let mut fake = desktop();
    fake.raises = true;
    let typing = act(json!({"type": "type", "text": "hi"}));
    run::call(&mut fake, "screen.app_act", &typing).unwrap();
    assert_eq!(fake.log[0], "bring Web Browser");
}

#[test]
fn a_covered_app_with_the_keyboard_still_takes_typing_where_nothing_can_be_raised() {
    let mut fake = desktop();
    fake.windows[1].focused = true;
    let typing = json!({"app": "Web Browser", "actions": [{"type": "type", "text": "hi"}]});
    run::call(&mut fake, "screen.app_act", &typing).unwrap();
}
