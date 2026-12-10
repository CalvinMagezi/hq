//! What the person chose about the app's notices, in `~/.hq/desktop/notices.json`: how much to
//! hear and whether a notice makes a sound. A file that is missing or cannot be read means the
//! defaults (everything, with sound); one that cannot be read is left where it is.

use super::notices::Level;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "notices.json";
const MAX_BYTES: u64 = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub level: Level,
    pub sound: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            level: Level::All,
            sound: true,
        }
    }
}

/// Whether the system lets the app show notices, as far as it can be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// Not read yet, or not a platform that has the question.
    Unknown,
    /// The system has not been answered yet.
    NotAsked,
    /// The person said no (in System Settings, or to the question).
    Denied,
    Allowed,
    /// A copy run from source: it has no bundle the system can list, so notices come from the
    /// system's scripting helper instead of from HQ.
    Bare,
}

impl Permission {
    /// What to tell the person, and the one thing to do about it. None when nothing is wrong.
    pub fn hint(self) -> Option<&'static str> {
        match self {
            Self::Denied => Some(
                "macOS is not letting AgentHQ show notices, so nothing will appear when an agent needs you. Open System Settings, choose Notifications, then AgentHQ, and turn on Allow notifications.",
            ),
            Self::NotAsked => Some(
                "macOS has not been answered yet. When it asks whether AgentHQ may send notices, choose Allow.",
            ),
            Self::Bare => Some(
                "This copy runs from source, so notices come from Script Editor and a click on one does not open the agent.",
            ),
            Self::Unknown | Self::Allowed => None,
        }
    }
}

/// What the This computer tab shows and sets.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub level: Level,
    pub sound: bool,
    pub permission: Permission,
    pub hint: Option<&'static str>,
    /// How many of the person's own terminals wait for them (what the Dock count shows).
    pub waiting: usize,
}

pub fn view(prefs: Prefs, permission: Permission, waiting: usize) -> View {
    View {
        level: prefs.level,
        sound: prefs.sound,
        permission,
        hint: permission.hint(),
        waiting,
    }
}

pub fn path_in(desktop_dir: &Path) -> PathBuf {
    desktop_dir.join(FILE_NAME)
}

pub fn load(path: &Path) -> Prefs {
    match fs::metadata(path) {
        Ok(meta) if meta.len() <= MAX_BYTES => fs::read(path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default(),
        _ => Prefs::default(),
    }
}

pub fn save(path: &Path, prefs: &Prefs) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("no parent folder"))?;
    fs::create_dir_all(dir)?;
    let json = serde_json::to_vec_pretty(prefs).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, json)?;
    fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_saved_means_everything_with_sound() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(&path_in(dir.path())), Prefs::default());
    }

    #[test]
    fn a_refusal_says_where_to_turn_notices_back_on_and_a_working_setup_says_nothing() {
        let hint = Permission::Denied.hint().unwrap();
        assert!(hint.contains("System Settings") && hint.contains("Notifications"));
        assert!(Permission::NotAsked.hint().unwrap().contains("Allow"));
        assert!(Permission::Bare.hint().unwrap().contains("source"));
        assert!(Permission::Allowed.hint().is_none() && Permission::Unknown.hint().is_none());
        let seen = view(Prefs::default(), Permission::Denied, 2);
        assert_eq!((seen.waiting, seen.hint.is_some()), (2, true));
    }

    #[test]
    fn a_choice_comes_back_and_a_garbled_file_means_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_in(dir.path());
        let chosen = Prefs {
            level: Level::NeedsOnly,
            sound: false,
        };
        save(&path, &chosen).unwrap();
        assert_eq!(load(&path), chosen);
        fs::write(&path, "{ not json").unwrap();
        assert_eq!(load(&path), Prefs::default());
        fs::write(&path, r#"{"level":"off"}"#).unwrap();
        assert_eq!(load(&path).level, Level::Off);
        assert!(load(&path).sound, "a field left out keeps its default");
    }
}
