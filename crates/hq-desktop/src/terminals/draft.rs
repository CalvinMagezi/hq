//! Whether the person has words in a pane that they have not sent. HQ types a line into an idle agent
//! now and then (`unhooked`) and presses Enter; into a half-written prompt that would send the
//! person's words, unfinished, with HQ's after them.
//!
//! Only what the window sends to a pane is looked at, only for its ends, and nothing of it is kept.

use std::collections::HashSet;

const ENTER: u8 = b'\r';
const CTRL_C: u8 = 0x03;
const CTRL_U: u8 = 0x15;
const ESC: u8 = 0x1b;
/// What a terminal puts before pasted text.
const PASTE: &[u8] = b"\x1b[200~";

/// The panes with unsent words in them.
#[derive(Debug, Default)]
pub struct Drafts(HashSet<String>);

impl Drafts {
    /// `bytes` went from the person to `pane`.
    pub fn typed(&mut self, pane: &str, bytes: &[u8]) {
        match unsent(bytes) {
            Some(true) => {
                self.0.insert(pane.to_string());
            }
            Some(false) => {
                self.0.remove(pane);
            }
            None => {}
        }
    }

    pub fn has(&self, pane: &str) -> bool {
        self.0.contains(pane)
    }

    /// Forgets the panes that are gone.
    pub fn keep(&mut self, live: impl Fn(&str) -> bool) {
        self.0.retain(|p| live(p));
    }
}

/// Whether this leaves words unsent, or none when it says nothing about that: a key that only
/// moves, or a terminal's own answer to a program. Rubbing out may leave an empty line or not, so a
/// line stays unsent until it is sent or cleared.
fn unsent(bytes: &[u8]) -> Option<bool> {
    match bytes {
        [] => None,
        // Escape before Enter is a new line in the same prompt.
        [ESC, ENTER] => Some(true),
        [ESC, ..] if !bytes.starts_with(PASTE) => None,
        [.., ENTER | CTRL_C | CTRL_U] => Some(false),
        _ => Some(true),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_unsent_until_enter_or_a_cleared_line() {
        let mut d = Drafts::default();
        for end in [&b"\r"[..], b"\x03", b"\x15", b"ls\r"] {
            d.typed("t1", b"fix the");
            assert!(d.has("t1"));
            d.typed("t1", end);
            assert!(!d.has("t1"), "{end:?}");
        }
    }

    #[test]
    fn a_new_line_and_a_paste_keep_the_prompt_open() {
        let mut d = Drafts::default();
        d.typed("t1", b"\x1b[200~one\rtwo\r\x1b[201~");
        assert!(d.has("t1"), "a paste is not sent by itself");
        d.typed("t1", b"\x1b\r");
        assert!(d.has("t1"));
    }

    #[test]
    fn moving_about_and_a_terminals_own_answers_are_not_words() {
        let mut d = Drafts::default();
        for report in [&b"\x1b[I"[..], b"\x1b[?1;2c", b"\x1b[A", b"\x1bb", b""] {
            d.typed("t1", report);
            assert!(!d.has("t1"), "{report:?}");
        }
        d.typed("t1", b"x");
        d.typed("t1", b"\x1b[O");
        assert!(d.has("t1"), "nor do they send any");
    }

    #[test]
    fn a_closed_pane_is_forgotten() {
        let mut d = Drafts::default();
        d.typed("t1", b"x");
        d.typed("t2", b"x");
        d.keep(|p| p == "t2");
        assert!(!d.has("t1") && d.has("t2"));
    }
}
