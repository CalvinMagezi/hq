//! Unlocking the phone this host runs on. A lock screen that asks for nothing is just opened. One
//! that asks for a PIN gets the one the owner stored there. The PIN is set only
//! on that phone (`hq host phone-pin`), is never returned or logged, and is typed only into that
//! phone, only while it says it is locked. It is kept in a file only this user can read: anything
//! else running as this user can read it too.

use std::io::Write;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

use hq_screen::Adb;
use serde_json::{Value, json};

use crate::phone_adb::{PhoneScreen, lock_asks_nothing, phone_screen};
use crate::screen_phone::{self_dir, self_serial};

type Fail = (&'static str, String);

/// Wrong tries in a row before the host stops typing. Android locks the phone after a few more.
const STRIKES: u32 = 2;
const SETTLE: Duration = Duration::from_millis(900);
const POLL: Duration = Duration::from_millis(400);
const POLLS: u32 = 15;

const PIN_FILE: &str = "pin";
const FAILURES_FILE: &str = "pin-failures";

/// One unlock at a time, so two callers never type over each other.
static TURN: Mutex<()> = Mutex::new(());

/// An Android PIN: digits only, so nothing in it means anything to the phone's shell.
fn is_pin(pin: &str) -> bool {
    (4..=16).contains(&pin.len()) && pin.bytes().all(|b| b.is_ascii_digit())
}

fn read_pin(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(PIN_FILE)).ok()?;
    Some(text.trim().to_string()).filter(|p| is_pin(p))
}

fn write_private(file: &Path, text: &str) -> std::io::Result<()> {
    let _ = std::fs::remove_file(file);
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    open.open(file)?.write_all(text.as_bytes())
}

/// Keeps the PIN for the phone this host runs on, and names the port `adb` listens on there when
/// nothing does yet. For the owner, at that phone: no remote caller reaches this.
pub fn store_phone_pin(pin: &str) -> std::io::Result<()> {
    store_in(&self_dir(), pin)
}

fn store_in(dir: &Path, pin: &str) -> std::io::Result<()> {
    if !is_pin(pin) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "a PIN is 4 to 16 digits",
        ));
    }
    std::fs::create_dir_all(dir)?;
    write_private(&dir.join(PIN_FILE), pin)?;
    let _ = std::fs::remove_file(dir.join(FAILURES_FILE));
    let marker = dir.join("self");
    if !marker.exists() {
        std::fs::write(marker, "5555\n")?;
    }
    Ok(())
}

/// Drops the PIN. The host can then no longer unlock the phone.
pub fn forget_phone_pin() -> std::io::Result<()> {
    let dir = self_dir();
    for name in [PIN_FILE, FAILURES_FILE] {
        match std::fs::remove_file(dir.join(name)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    Ok(())
}

/// Whether Unlock is offered for the phone with `serial`: this host runs on it, and either a PIN
/// is stored for it or its lock screen asks for none.
pub(crate) fn can_unlock(adb: &dyn Adb, serial: &str, dir: &Path) -> bool {
    self_serial(dir).is_some_and(|own| own == serial)
        && (read_pin(dir).is_some() || asks_nothing(adb, serial))
}

fn asks_nothing(adb: &dyn Adb, serial: &str) -> bool {
    shell(adb, serial, &["dumpsys", "window", "policy"])
        .is_ok_and(|policy| lock_asks_nothing(&policy))
}

/// A finger drawn up the middle of the screen, which is what opens a swipe-only lock screen.
fn swipe_up(adb: &dyn Adb, serial: &str) -> Result<(), Fail> {
    let windows = shell(adb, serial, &["dumpsys", "window", "displays"])?;
    // `cur=1080x2400`: the screen as it is turned now, which is what `input` uses.
    let size = windows
        .split_whitespace()
        .filter_map(|w| w.strip_prefix("cur=")?.split_once('x'))
        .find_map(|(w, h)| Some((w.parse::<u16>().ok()?, h.parse::<u16>().ok()?)));
    let Some((width, height)) = size else {
        return Ok(());
    };
    let x = (width / 2).to_string();
    let (from, to) = (height / 5 * 4, height / 5);
    let (from, to) = (from.to_string(), to.to_string());
    shell(adb, serial, &["input", "swipe", &x, &from, &x, &to, "200"])?;
    Ok(())
}

fn shell(adb: &dyn Adb, serial: &str, words: &[&str]) -> Result<String, Fail> {
    let mut args = vec!["-s", serial, "shell"];
    args.extend_from_slice(words);
    Ok(String::from_utf8_lossy(&adb.run(&args)?).into_owned())
}

fn look(adb: &dyn Adb, serial: &str) -> Result<PhoneScreen, Fail> {
    let power = shell(adb, serial, &["dumpsys", "power"])?;
    let policy = shell(adb, serial, &["dumpsys", "window", "policy"])?;
    Ok(phone_screen(&power, &policy))
}

fn done(was_locked: bool) -> Value {
    json!({ "locked": false, "was_locked": was_locked })
}

/// Wakes the phone and opens it if it is locked, typing the stored PIN only when it stays locked.
pub(crate) fn unlock(
    adb: &dyn Adb,
    serial: &str,
    dir: &Path,
    pause: &dyn Fn(Duration),
) -> Result<Value, Fail> {
    if self_serial(dir).is_none_or(|own| own != serial) {
        return Err((
            "unsupported",
            "HQ can only unlock a phone that runs its own host".into(),
        ));
    }
    let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
    if look(adb, serial)? == PhoneScreen::Open {
        return Ok(done(false));
    }
    // A screen that is off reads as locked whether or not it is, so wake it and look again.
    shell(adb, serial, &["input", "keyevent", "KEYCODE_WAKEUP"])?;
    pause(SETTLE);
    let unsure = (
        "unsupported",
        "HQ cannot tell whether this phone is locked, so it types nothing".to_string(),
    );
    match look(adb, serial)? {
        PhoneScreen::Open => return Ok(done(true)),
        PhoneScreen::Unknown => return Err(unsure),
        PhoneScreen::Locked => {}
    }
    // Opens a lock screen that asks for nothing, and brings up the PIN box on one that does.
    shell(adb, serial, &["wm", "dismiss-keyguard"])?;
    pause(SETTLE);
    match look(adb, serial)? {
        PhoneScreen::Open => return Ok(done(true)),
        PhoneScreen::Unknown => return Err(unsure),
        PhoneScreen::Locked => {}
    }
    let open_to_all = asks_nothing(adb, serial);
    if open_to_all {
        // Some phones keep a swipe-only lock screen up through `dismiss-keyguard`.
        swipe_up(adb, serial)?;
        pause(SETTLE);
        match look(adb, serial)? {
            PhoneScreen::Open => return Ok(done(true)),
            PhoneScreen::Unknown => return Err(unsure),
            PhoneScreen::Locked => {}
        }
    }
    let Some(pin) = read_pin(dir) else {
        return Err(if open_to_all {
            (
                "unlock_failed",
                "The phone did not open. Its lock screen asks for no PIN, so open it by hand"
                    .into(),
            )
        } else {
            (
                "unlock_not_set",
                "No PIN is stored for this phone. On the phone, run: hq host phone-pin".into(),
            )
        });
    };
    let failures: u32 = std::fs::read_to_string(dir.join(FAILURES_FILE))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0);
    if failures >= STRIKES {
        return Err((
            "unlock_paused",
            "The stored PIN did not work twice, so HQ stopped trying. Store it again on the phone: hq host phone-pin".into(),
        ));
    }
    // Counted before it is typed, so a try that is cut off still counts.
    write_private(&dir.join(FAILURES_FILE), &(failures + 1).to_string()).map_err(|_| {
        (
            "screen_failed",
            "HQ could not count the try, so it did not make it".to_string(),
        )
    })?;
    shell(adb, serial, &["input", "text", &pin])?;
    shell(adb, serial, &["input", "keyevent", "KEYCODE_ENTER"])?;
    for _ in 0..POLLS {
        pause(POLL);
        if look(adb, serial)? == PhoneScreen::Open {
            let _ = std::fs::remove_file(dir.join(FAILURES_FILE));
            return Ok(done(true));
        }
    }
    Err((
        "unlock_failed",
        "The phone did not unlock. The stored PIN may be wrong".into(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    const SERIAL: &str = "127.0.0.1:5555";

    /// A phone that opens when it is given its PIN.
    struct Phone {
        pin: &'static str,
        awake: Cell<bool>,
        locked: Cell<bool>,
        /// Whether the lock screen asks for a PIN.
        secure: Cell<bool>,
        /// What opens a lock screen that asks for nothing.
        opens_on: Cell<&'static str>,
        asked: RefCell<Vec<String>>,
    }

    impl Phone {
        fn with(pin: &'static str, locked: bool) -> Self {
            Phone {
                pin,
                awake: Cell::new(false),
                locked: Cell::new(locked),
                secure: Cell::new(true),
                opens_on: Cell::new("wm dismiss-keyguard"),
                asked: RefCell::default(),
            }
        }

        fn swipe_only(opens_on: &'static str) -> Self {
            let phone = Phone::with("2468", true);
            phone.secure.set(false);
            phone.opens_on.set(opens_on);
            phone
        }

        fn did(&self, what: &str) -> bool {
            self.asked.borrow().iter().any(|c| c.starts_with(what))
        }

        fn typed(&self) -> usize {
            let asked = self.asked.borrow();
            asked.iter().filter(|c| c.contains("input text")).count()
        }
    }

    impl Adb for Phone {
        fn run(&self, args: &[&str]) -> Result<Vec<u8>, Fail> {
            assert_eq!(args[..3], ["-s", SERIAL, "shell"]);
            let words = args[3..].join(" ");
            self.asked.borrow_mut().push(words.clone());
            let out = match words.as_str() {
                "dumpsys power" => format!(
                    "  mWakefulness={}\n",
                    if self.awake.get() { "Awake" } else { "Asleep" }
                ),
                "dumpsys window policy" => format!(
                    "    showing={}\n    secure={}\n",
                    self.locked.get(),
                    self.secure.get()
                ),
                "dumpsys window displays" => "  init=1600x2560 cur=2560x1600\n".to_string(),
                w if !self.secure.get() && w.starts_with(self.opens_on.get()) => {
                    self.locked.set(false);
                    String::new()
                }
                "input keyevent KEYCODE_WAKEUP" => {
                    self.awake.set(true);
                    String::new()
                }
                w if w == format!("input text {}", self.pin) => {
                    self.locked.set(false);
                    String::new()
                }
                _ => String::new(),
            };
            Ok(out.into_bytes())
        }
    }

    fn stored(pin: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        store_in(dir.path(), pin).unwrap();
        dir
    }

    fn open(phone: &Phone, dir: &Path) -> Result<Value, Fail> {
        unlock(phone, SERIAL, dir, &|_| {})
    }

    #[test]
    fn a_locked_phone_gets_its_pin_and_an_open_one_gets_nothing() {
        let dir = stored("2468");
        let phone = Phone::with("2468", true);
        assert_eq!(open(&phone, dir.path()).unwrap()["was_locked"], true);
        assert_eq!(phone.typed(), 1);
        assert_eq!(open(&phone, dir.path()).unwrap()["was_locked"], false);
        assert_eq!(phone.typed(), 1);
        // Asleep and not locked: woken, nothing typed.
        let loose = Phone::with("2468", false);
        open(&loose, dir.path()).unwrap();
        assert_eq!(loose.typed(), 0);
    }

    #[test]
    fn a_wrong_pin_is_tried_twice_and_no_more() {
        let dir = stored("1111");
        let phone = Phone::with("2468", true);
        for _ in 0..2 {
            assert_eq!(open(&phone, dir.path()).unwrap_err().0, "unlock_failed");
        }
        assert_eq!(open(&phone, dir.path()).unwrap_err().0, "unlock_paused");
        assert_eq!(phone.typed(), 2);
        // Storing it again starts over.
        store_in(dir.path(), "2468").unwrap();
        open(&phone, dir.path()).unwrap();
        assert!(!phone.locked.get());
    }

    #[test]
    fn the_pin_goes_to_no_other_phone_and_nowhere_without_one() {
        let dir = stored("2468");
        let other = unlock(&Phone::with("2468", true), "R58AB12", dir.path(), &|_| {});
        assert_eq!(other.unwrap_err().0, "unsupported");
        let phone = Phone::with("2468", true);
        assert!(can_unlock(&phone, SERIAL, dir.path()));
        assert!(!can_unlock(&phone, "R58AB12", dir.path()));
        std::fs::remove_file(dir.path().join(PIN_FILE)).unwrap();
        assert!(!can_unlock(&phone, SERIAL, dir.path()));
        assert_eq!(open(&phone, dir.path()).unwrap_err().0, "unlock_not_set");
        assert_eq!(phone.typed(), 0);
        assert!(!phone.did("input swipe"));
        assert!(!dir.path().join(FAILURES_FILE).exists());
    }

    #[test]
    fn a_lock_screen_with_no_pin_opens_without_one() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("self"), "5555\n").unwrap();
        for (opens_on, swiped) in [("wm dismiss-keyguard", false), ("input swipe", true)] {
            let phone = Phone::swipe_only(opens_on);
            assert!(can_unlock(&phone, SERIAL, dir.path()));
            assert!(!can_unlock(&phone, "R58AB12", dir.path()));
            assert_eq!(open(&phone, dir.path()).unwrap()["was_locked"], true);
            assert!(!phone.locked.get());
            assert_eq!(phone.did("input swipe"), swiped, "{opens_on}");
            assert_eq!(phone.typed(), 0);
        }
        // Turned on its side, the finger still goes up the middle of what is shown.
        let phone = Phone::swipe_only("input swipe");
        open(&phone, dir.path()).unwrap();
        assert!(phone.did("input swipe 1280 1280 1280 320 200"));
        let stuck = Phone::swipe_only("nothing opens this");
        assert_eq!(open(&stuck, dir.path()).unwrap_err().0, "unlock_failed");
        assert_eq!(stuck.typed(), 0);
        assert!(!dir.path().join(FAILURES_FILE).exists());
    }

    #[test]
    fn a_pin_is_digits_only_and_only_its_user_can_read_the_file() {
        let dir = tempfile::tempdir().unwrap();
        for bad in ["", "123", "12 34", "12;reboot", "abcd", "12345678901234567"] {
            assert!(store_in(dir.path(), bad).is_err(), "{bad:?}");
        }
        store_in(dir.path(), "2468").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.path().join(PIN_FILE))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(self_serial(dir.path()).as_deref(), Some(SERIAL));
    }
}
