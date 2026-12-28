//! Where to go when a command was the wrong way there. A failed run often says so in its own
//! words: it wants a live terminal, a sign-in page, another computer's cable or a dialog on the
//! screen. The result then names the tool that does that, so the chat takes it instead of
//! reporting the failure or running the same command again.
//!
//! The words are fixed here. The output only picks which of them, and every tool they name asks
//! the owner what it always asks.

const SIGN_IN: &str = "It was waiting for a sign-in in a browser, which a one-off command cannot sit through. Run it again in host_terminal, which stays open, finish the sign-in page yourself with `browser` or `computer_screen`, and give the owner only a number or code to approve on their phone.";

const TERMINAL: &str = "It wants a live terminal. Run it with host_terminal (open, then type) on the same computer. A password there is the owner's to type.";

const NOT_HERE: &str = "This computer does not see that board or phone. device_state with host \"all\" and groups [\"attached\"] shows which computer has it: run it there.";

const DIALOG: &str = "macOS is holding it behind a permission. `computer_screen` (read) shows the dialog or setting on that computer; if only the owner can allow it, say which one.";

const TOO_LONG: &str = "It was stopped at the time limit. If it just takes long, make the same call with background: true. If it was waiting for an answer, run it in host_terminal.";

const SIGN_IN_WORDS: &[&str] = &[
    "devicelogin",
    "/login/device",
    "open the following url",
    "open this url",
    "go to the following link",
    "visit this url",
    "waiting for authentication",
    "waiting for authorization",
];

const TERMINAL_WORDS: &[&str] = &[
    "not a tty",
    "not a terminal",
    "a terminal is required",
    "no tty present",
    "inappropriate ioctl for device",
    "input device is not a tty",
    "raw mode is not supported",
];

const NOT_HERE_WORDS: &[&str] = &[
    "no devices/emulators found",
    "adb: no devices",
    "could not open port",
    "no serial ports found",
    "serial port not found",
    "no esp32 found",
];

const DIALOG_WORDS: &[&str] = &[
    "not authorized to send apple events",
    "not allowed assistive access",
    "(-1743)",
    "(-25211)",
];

/// The other route for a run that did not succeed. `None` when its words name none: an ordinary
/// failure is the model's to read.
pub(super) fn next_route(stdout: &str, stderr: &str, timed_out: bool) -> Option<&'static str> {
    let said = format!("{stdout}\n{stderr}").to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| said.contains(w));
    if says(SIGN_IN_WORDS) {
        Some(SIGN_IN)
    } else if says(TERMINAL_WORDS) {
        Some(TERMINAL)
    } else if says(NOT_HERE_WORDS) {
        Some(NOT_HERE)
    } else if says(DIALOG_WORDS) {
        Some(DIALOG)
    } else {
        timed_out.then_some(TOO_LONG)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_dead_end_names_its_route() {
        let az = "To sign in, use a web browser to open the page https://microsoft.com/devicelogin";
        assert_eq!(next_route("", az, true), Some(SIGN_IN));
        assert_eq!(
            next_route("", "Error: the input device is not a TTY", false),
            Some(TERMINAL)
        );
        assert_eq!(
            next_route("", "adb: no devices/emulators found", false),
            Some(NOT_HERE)
        );
        assert_eq!(
            next_route(
                "",
                "execution error: Not authorized to send Apple events to Finder. (-1743)",
                false
            ),
            Some(DIALOG)
        );
        assert_eq!(next_route("compiling", "", true), Some(TOO_LONG));
    }

    #[test]
    fn an_ordinary_failure_names_nothing() {
        for stderr in [
            "error[E0308]: mismatched types",
            "cat: notes.txt: No such file or directory",
            "fatal: not a git repository",
            "test result: FAILED. 1 passed; 1 failed",
            "",
        ] {
            assert_eq!(next_route("", stderr, false), None, "{stderr}");
        }
    }
}
