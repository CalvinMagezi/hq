//! A mod's key: Cmd with Shift, Option or both, and one letter or digit. Never one the window or
//! macOS already uses.

use std::fmt;

/// Keys a mod may not take, as menu accelerators. The window's own (`crates/hq-desktop` menus) and
/// the macOS ones that work in every app. A test in `hq-desktop` keeps the window's list in step.
pub const RESERVED: &[&str] = &[
    // The window
    "Alt+CmdOrCtrl+0",
    "Alt+CmdOrCtrl+1",
    "Alt+CmdOrCtrl+2",
    "Alt+CmdOrCtrl+3",
    "Alt+CmdOrCtrl+4",
    "Alt+CmdOrCtrl+N",
    "Alt+CmdOrCtrl+R",
    "Alt+Shift+CmdOrCtrl+R",
    "Shift+CmdOrCtrl+D",
    "Shift+CmdOrCtrl+F",
    "Shift+CmdOrCtrl+O",
    "Shift+CmdOrCtrl+R",
    "Shift+CmdOrCtrl+T",
    // macOS
    "Shift+CmdOrCtrl+3",
    "Shift+CmdOrCtrl+4",
    "Shift+CmdOrCtrl+5",
    "Shift+CmdOrCtrl+6",
    "Shift+CmdOrCtrl+Q",
    "Shift+CmdOrCtrl+Z",
    "Alt+CmdOrCtrl+D",
    "Alt+CmdOrCtrl+H",
    "Alt+CmdOrCtrl+M",
    "Alt+CmdOrCtrl+W",
    "Alt+CmdOrCtrl+Q",
    "Alt+Shift+CmdOrCtrl+Q",
    "Alt+Shift+CmdOrCtrl+V",
];

/// A parsed key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub shift: bool,
    pub option: bool,
    /// Upper-case `A`-`Z` or `0`-`9`.
    pub key: char,
}

impl Key {
    /// Reads `cmd+shift+u`, `Shift+Cmd+U`, `cmd+option+3` and the like. Case and order of the
    /// modifiers do not matter; `alt` and `opt` mean Option. Cmd is required, Ctrl is refused, and
    /// at least one of Shift and Option must be there (Cmd alone belongs to the window).
    pub fn parse(text: &str) -> Result<Key, &'static str> {
        if text.len() > 40 {
            return Err("is too long");
        }
        let (mut cmd, mut shift, mut option, mut key) = (false, false, false, None);
        for part in text.split('+') {
            let part = part.trim().to_ascii_lowercase();
            let seen = match part.as_str() {
                "cmd" | "command" | "cmdorctrl" | "super" => std::mem::replace(&mut cmd, true),
                "shift" => std::mem::replace(&mut shift, true),
                "option" | "opt" | "alt" => std::mem::replace(&mut option, true),
                "ctrl" | "control" => return Err("uses Ctrl, which a mod may not"),
                p if p.len() == 1 && p.as_bytes()[0].is_ascii_alphanumeric() => {
                    if key.is_some() {
                        return Err("names more than one key");
                    }
                    key = Some(p.as_bytes()[0].to_ascii_uppercase() as char);
                    false
                }
                _ => return Err("is not Cmd with Shift or Option and one letter or digit"),
            };
            if seen {
                return Err("names a modifier twice");
            }
        }
        let Some(key) = key else {
            return Err("has no letter or digit");
        };
        if !cmd {
            return Err("has no Cmd");
        }
        if !shift && !option {
            return Err("needs Shift or Option with Cmd");
        }
        let parsed = Key { shift, option, key };
        if RESERVED.contains(&parsed.accelerator().as_str()) {
            return Err("is already used by the window or macOS");
        }
        Ok(parsed)
    }

    /// The menu accelerator, in the order Tauri's menus are written here (`Alt+Shift+CmdOrCtrl+K`).
    pub fn accelerator(&self) -> String {
        let mut s = String::new();
        if self.option {
            s.push_str("Alt+");
        }
        if self.shift {
            s.push_str("Shift+");
        }
        s.push_str("CmdOrCtrl+");
        s.push(self.key);
        s
    }
}

/// How the key reads on a card: `Shift Cmd U`, `Option Cmd 3`.
impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.shift {
            f.write_str("Shift ")?;
        }
        if self.option {
            f.write_str("Option ")?;
        }
        write!(f, "Cmd {}", self.key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_usual_spellings() {
        let k = Key::parse("cmd+shift+u").unwrap();
        assert_eq!(
            k,
            Key {
                shift: true,
                option: false,
                key: 'U'
            }
        );
        assert_eq!(k.accelerator(), "Shift+CmdOrCtrl+U");
        assert_eq!(k.to_string(), "Shift Cmd U");
        assert_eq!(
            Key::parse(" Option + CMD + 7 ").unwrap().accelerator(),
            "Alt+CmdOrCtrl+7"
        );
        assert_eq!(
            Key::parse("alt+shift+cmd+k").unwrap().to_string(),
            "Shift Option Cmd K"
        );
    }

    #[test]
    fn refuses_what_a_mod_may_not_take() {
        for bad in [
            "cmd+t",
            "shift+u",
            "ctrl+shift+u",
            "cmd+shift",
            "cmd+shift+u+i",
            "cmd+cmd+shift+u",
            "cmd+shift+f12",
            "cmd+shift+[",
            "cmd+shift+t",
            "cmd+shift+4",
            "cmd+option+1",
            "",
        ] {
            assert!(Key::parse(bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn every_reserved_key_reads_back_as_itself() {
        for r in RESERVED {
            let mut parts: Vec<&str> = r.split('+').collect();
            let letter = parts.pop().unwrap();
            let k = Key {
                shift: parts.contains(&"Shift"),
                option: parts.contains(&"Alt"),
                key: letter.chars().next().unwrap(),
            };
            assert_eq!(&k.accelerator(), r);
        }
    }
}
