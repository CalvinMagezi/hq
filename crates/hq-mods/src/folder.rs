//! The mods folder on a computer: the files in `~/.hq/desktop/mods/`, which of them the owner has
//! turned on, and what the desktop window should apply. The desktop app reads it (`hq-desktop`
//! re-exports this module as `hq_desktop::mods`).
//!
//! Nothing applies until the owner turns a mod on in the window. The yes is kept with the digest of
//! the file and the actions it held then, so a file that changes keeps applying only while its
//! actions are ones the owner has seen; a new or changed command waits for another yes. Reading
//! never writes, and a file that is not a mod is shown with its problems and applied in no part.

use crate::{Action, Mod, Theme};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The folder under the app's own folder.
pub const FOLDER: &str = "mods";
const STATE: &str = "state.json";
/// More files than this are not read at all; the window says so.
pub const MAX_FILES: usize = 32;

/// What the owner said about one mod.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Yes {
    on: bool,
    digest: String,
    /// The actions the owner saw when saying yes.
    #[serde(default)]
    actions: Vec<Action>,
    /// When it was last turned on, in seconds. The newest theme wins.
    #[serde(default)]
    since: u64,
    /// Whether it was on before the last `put`, so Undo can put that back.
    #[serde(default)]
    before_on: Option<bool>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct State {
    #[serde(default)]
    mods: BTreeMap<String, Yes>,
}

/// How a mod stands, as the window shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Standing {
    /// Turned on and applied.
    On,
    /// Turned off by the owner.
    Off,
    /// Never answered: asks to be turned on.
    New,
    /// Turned on before, but it now holds an action the owner has not seen. Applied in no part
    /// until the owner says yes again.
    Changed,
    /// Not a mod. Shown with its problems.
    Broken,
}

/// One file in the folder.
#[derive(Debug, Clone, Serialize)]
pub struct Row {
    /// The file's name without `.json`.
    pub id: String,
    pub name: String,
    pub standing: Standing,
    /// What it does, one sentence each (`crate::summary`). Empty for a broken file.
    pub summary: Vec<String>,
    pub problems: Vec<String>,
}

/// One action the window offers now.
#[derive(Debug, Clone, Serialize)]
pub struct Live {
    #[serde(rename = "mod")]
    pub mod_id: String,
    #[serde(flatten)]
    pub action: Action,
    /// The key as it reads (`Shift Cmd U`) and as the page matches it; absent when the mod gave
    /// none or another mod already took it.
    pub key_label: Option<String>,
    pub key: Option<KeyMatch>,
}

/// A key in the form the page compares a key press with.
#[derive(Debug, Clone, Serialize)]
pub struct KeyMatch {
    pub shift: bool,
    pub option: bool,
    /// Upper-case letter or digit.
    pub key: String,
}

/// Everything the window needs about mods.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub rows: Vec<Row>,
    /// The theme to paint: from the mod turned on most recently that has one.
    pub theme: Option<Theme>,
    pub actions: Vec<Live>,
    /// Set when the folder holds more files than are read.
    pub too_many: bool,
}

/// A mod file read and checked, with its digest; or its problems.
type Read = Result<(Mod, String), Vec<String>>;

/// What `put` wrote.
#[derive(Debug, Clone, Serialize)]
pub struct Put {
    /// Digest of the file written; `undo` takes it back.
    pub digest: String,
    /// Whether a mod of that id was already there (its old version is kept for Undo).
    pub replaced: bool,
    pub row: Row,
}

pub struct Mods {
    dir: PathBuf,
    /// Writes of the state file, one at a time.
    lock: Mutex<()>,
}

impl Mods {
    /// The mods of the app whose own folder is `desktop_dir` (`~/.hq/desktop`).
    pub fn new(desktop_dir: &Path) -> Self {
        Self {
            dir: desktop_dir.join(FOLDER),
            lock: Mutex::new(()),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Reads the folder. Writes nothing; a missing folder is no mods.
    pub fn view(&self) -> View {
        let state = self.load_state();
        let (files, too_many) = self.files();
        let mut rows = Vec::new();
        let mut on: Vec<(u64, Mod)> = Vec::new();
        for (id, read) in files {
            let row = match read {
                Err(problems) => Row {
                    id,
                    name: String::new(),
                    standing: Standing::Broken,
                    summary: vec![],
                    problems,
                },
                Ok((m, digest)) => {
                    let standing = standing_of(state.mods.get(&id), &m, &digest);
                    if standing == Standing::On {
                        on.push((state.mods.get(&id).map_or(0, |y| y.since), m.clone()));
                    }
                    Row {
                        id,
                        name: m.name.clone(),
                        standing,
                        summary: crate::summary(&m),
                        problems: vec![],
                    }
                }
            };
            rows.push(row);
        }
        let theme = on
            .iter()
            .filter(|(_, m)| m.theme.is_some())
            .max_by_key(|(since, m)| (*since, m.id.clone()))
            .and_then(|(_, m)| m.theme.clone());
        View {
            rows,
            theme,
            actions: live_actions(&on),
            too_many,
        }
    }

    /// Turns one mod on or off. Turning on records the digest and actions of the file as it is now,
    /// which is what the owner was shown; a file that is not a mod cannot be turned on.
    pub fn set(&self, id: &str, on: bool, now_secs: u64) -> Result<View, String> {
        let _guard = self.lock.lock().unwrap();
        let mut state = self.load_state();
        if on {
            let (m, digest) = self.read_one(id)?;
            state.mods.insert(
                id.to_string(),
                Yes {
                    on: true,
                    digest,
                    actions: m.actions,
                    since: now_secs,
                    before_on: None,
                },
            );
        } else if let Some(yes) = state.mods.get_mut(id) {
            yes.on = false;
        } else {
            // "Not now" on a new mod: remember the answer so it stops asking.
            let digest = self.read_one(id).map(|(_, d)| d).unwrap_or_default();
            state.mods.insert(
                id.to_string(),
                Yes {
                    on: false,
                    digest,
                    actions: vec![],
                    since: 0,
                    before_on: None,
                },
            );
        }
        self.save_state(&state)
            .map_err(|e| format!("could not save the mods state: {e}"))?;
        drop(_guard);
        Ok(self.view())
    }

    /// Writes a mod from the bytes of a mod file, as HQ does for the owner from a chat card. The
    /// bytes are checked first and nothing is written for a mod that is not whole. The file it
    /// replaces is kept as `<id>.prev.json` for [`Mods::undo`]. With `on` the owner's yes (the card
    /// they tapped) is recorded for exactly these bytes; without it the mod asks in the window like
    /// one dropped in by hand, and an already-on mod keeps applying only while its actions are ones
    /// the owner has seen.
    pub fn put(&self, bytes: &[u8], on: bool, now_secs: u64) -> Result<Put, Vec<String>> {
        let m = crate::parse(bytes)
            .map_err(|p| p.iter().map(ToString::to_string).collect::<Vec<_>>())?;
        let one = |e: String| vec![e];
        let _guard = self.lock.lock().unwrap();
        fs::create_dir_all(&self.dir)
            .map_err(|e| one(format!("cannot make the mods folder: {e}")))?;
        let path = self.file(&m.id);
        let replaced = match fs::symlink_metadata(&path) {
            Ok(meta) if meta.file_type().is_file() => true,
            Ok(_) => return Err(one("a link or folder is in the way".into())),
            Err(_) => false,
        };
        if !replaced && self.files().0.len() >= MAX_FILES {
            return Err(one(format!("the folder already holds {MAX_FILES} mods")));
        }
        if replaced {
            fs::rename(&path, self.prev_file(&m.id))
                .map_err(|e| one(format!("cannot keep the old version: {e}")))?;
        }
        let tmp = self.dir.join(format!(".{}.json.tmp", m.id));
        let write = open_private(&tmp).and_then(|mut f| {
            f.write_all(bytes)?;
            f.sync_all()?;
            fs::rename(&tmp, &path)
        });
        if let Err(e) = write {
            let _ = fs::remove_file(&tmp);
            if replaced {
                let _ = fs::rename(self.prev_file(&m.id), &path);
            }
            return Err(one(format!("cannot write the mod: {e}")));
        }
        let digest = crate::digest(bytes);
        let mut state = self.load_state();
        let before_on = state.mods.get(&m.id).map(|y| y.on);
        if on {
            state.mods.insert(
                m.id.clone(),
                Yes {
                    on: true,
                    digest: digest.clone(),
                    actions: m.actions.clone(),
                    since: now_secs,
                    before_on,
                },
            );
        } else if let Some(yes) = state.mods.get_mut(&m.id) {
            yes.before_on = before_on;
        }
        self.save_state(&state)
            .map_err(|e| one(format!("could not save the mods state: {e}")))?;
        drop(_guard);
        let row = self
            .view()
            .rows
            .into_iter()
            .find(|r| r.id == m.id)
            .ok_or_else(|| one("the mod vanished".into()))?;
        Ok(Put {
            digest,
            replaced,
            row,
        })
    }

    /// Takes back one `put`: only while the file is still exactly the bytes that `put` wrote (its
    /// digest), so a later hand edit is never undone by mistake. The previous version comes back as
    /// it was, on or off as it was; a mod that was new goes away.
    pub fn undo(&self, id: &str, digest: &str, now_secs: u64) -> Result<(), String> {
        let _guard = self.lock.lock().unwrap();
        let (_, current) = self.read_one(id)?;
        if current != digest {
            return Err("the mod has changed since, so there is nothing to undo".into());
        }
        let mut state = self.load_state();
        let path = self.file(id);
        let prev = self.prev_file(id);
        let before_on = state.mods.get(id).and_then(|y| y.before_on);
        if fs::symlink_metadata(&prev).is_ok_and(|m| m.file_type().is_file()) {
            fs::rename(&prev, &path).map_err(|e| format!("cannot restore the old version: {e}"))?;
            let (m, old) = self.read_one(id)?;
            match before_on {
                Some(true) => {
                    state.mods.insert(
                        id.to_string(),
                        Yes {
                            on: true,
                            digest: old,
                            actions: m.actions,
                            since: now_secs,
                            before_on: None,
                        },
                    );
                }
                Some(false) => {
                    state.mods.insert(
                        id.to_string(),
                        Yes {
                            on: false,
                            digest: old,
                            actions: vec![],
                            since: 0,
                            before_on: None,
                        },
                    );
                }
                None => {
                    state.mods.remove(id);
                }
            }
        } else {
            fs::remove_file(&path).map_err(|e| format!("cannot remove the mod: {e}"))?;
            state.mods.remove(id);
        }
        self.save_state(&state)
            .map_err(|e| format!("could not save the mods state: {e}"))
    }

    /// Deletes a mod and its kept previous version. A name that is not a mod's is refused.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        let _guard = self.lock.lock().unwrap();
        if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
            return Err("that is not a mod's name".into());
        }
        let existed = fs::symlink_metadata(self.file(id)).is_ok();
        for p in [self.file(id), self.prev_file(id)] {
            match fs::remove_file(&p) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("cannot remove {}: {e}", p.display())),
            }
        }
        if !existed {
            return Err("there is no such mod".into());
        }
        let mut state = self.load_state();
        state.mods.remove(id);
        self.save_state(&state)
            .map_err(|e| format!("could not save the mods state: {e}"))
    }

    fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    fn prev_file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.prev.json"))
    }

    fn files(&self) -> (Vec<(String, Read)>, bool) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return (vec![], false);
        };
        let mut ids: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|name| !name.starts_with('.') && name != STATE && !name.ends_with(".prev.json"))
            .filter_map(|name| name.strip_suffix(".json").map(str::to_string))
            .collect();
        ids.sort();
        let too_many = ids.len() > MAX_FILES;
        ids.truncate(MAX_FILES);
        let files = ids.into_iter().map(|id| {
            let read = self
                .read_one(&id)
                .map_err(|e| e.split("; ").map(str::to_string).collect());
            (id, read)
        });
        (files.collect(), too_many)
    }

    /// One mod file, checked, with its digest. Problems come back joined with `; `.
    fn read_one(&self, id: &str) -> Result<(Mod, String), String> {
        if id.is_empty() || id.contains(['/', '\\']) || id.starts_with('.') {
            return Err("that is not a mod's name".into());
        }
        let path = self.dir.join(format!("{id}.json"));
        let meta = fs::symlink_metadata(&path).map_err(|_| "the file is gone".to_string())?;
        if !meta.file_type().is_file() {
            return Err("it is not a plain file (a link or a folder)".into());
        }
        if meta.len() > crate::MAX_BYTES as u64 {
            return Err(crate::Problem::TooLarge(meta.len() as usize).to_string());
        }
        let bytes = fs::read(&path).map_err(|e| format!("it cannot be read: {e}"))?;
        let m = crate::parse(&bytes).map_err(|p| {
            p.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        })?;
        if m.id != id {
            return Err(format!(
                "the file is named {id}.json but the mod's id is {}",
                m.id
            ));
        }
        Ok((m, crate::digest(&bytes)))
    }

    fn load_state(&self) -> State {
        fs::read(self.dir.join(STATE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    fn save_state(&self, state: &State) -> std::io::Result<()> {
        fs::create_dir_all(&self.dir)?;
        let json = serde_json::to_vec_pretty(state).map_err(std::io::Error::other)?;
        let path = self.dir.join(STATE);
        let tmp = self.dir.join(".state.json.tmp");
        let mut file = open_private(&tmp)?;
        file.write_all(&json)?;
        file.sync_all()?;
        fs::rename(&tmp, path)
    }
}

fn standing_of(yes: Option<&Yes>, m: &Mod, digest: &str) -> Standing {
    match yes {
        None => Standing::New,
        Some(y) if !y.on => Standing::Off,
        Some(y) if y.digest == digest => Standing::On,
        Some(y) => {
            if m.actions.iter().any(|a| !y.actions.contains(a)) {
                Standing::Changed
            } else {
                Standing::On
            }
        }
    }
}

/// The actions of the mods that are on, in name order. A key a mod before it already took is
/// dropped (the button stays).
fn live_actions(on: &[(u64, Mod)]) -> Vec<Live> {
    let mut mods: Vec<&Mod> = on.iter().map(|(_, m)| m).collect();
    mods.sort_by(|a, b| a.id.cmp(&b.id));
    let mut taken = BTreeSet::new();
    let mut out = Vec::new();
    for m in mods {
        for a in &m.actions {
            let key = a
                .key
                .as_deref()
                .and_then(|k| crate::Key::parse(k).ok())
                .filter(|k| taken.insert(k.accelerator()));
            out.push(Live {
                mod_id: m.id.clone(),
                action: a.clone(),
                key_label: key.map(|k| k.to_string()),
                key: key.map(|k| KeyMatch {
                    shift: k.shift,
                    option: k.option,
                    key: k.key.to_string(),
                }),
            });
        }
    }
    out
}

#[cfg(unix)]
fn open_private(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn open_private(path: &Path) -> std::io::Result<fs::File> {
    fs::File::create(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVENING: &str = r##"{"schema":1,"id":"evening","name":"Evening",
      "theme":{"background":"#1b1612","foreground":"#eadfcf","accent":"#d79a55"},
      "actions":[{"id":"tests","label":"Run tests","key":"cmd+shift+u","folder":"~/code/hq","run":"cargo test"}]}"##;
    const PAPER: &str = r##"{"schema":1,"id":"paper","name":"Paper",
      "theme":{"background":"#f4efe6","foreground":"#2a241d","accent":"#8a4b14"},
      "actions":[{"id":"log","label":"Git log","key":"shift+cmd+u","folder":"~","run":"git log","in":"this_pane"}]}"##;

    fn setup() -> (tempfile::TempDir, Mods) {
        let dir = tempfile::tempdir().unwrap();
        let mods = Mods::new(dir.path());
        fs::create_dir_all(mods.dir()).unwrap();
        (dir, mods)
    }

    fn put(mods: &Mods, id: &str, text: &str) {
        fs::write(mods.dir().join(format!("{id}.json")), text).unwrap();
    }

    fn standing(v: &View, id: &str) -> Standing {
        v.rows.iter().find(|r| r.id == id).unwrap().standing
    }

    #[test]
    fn a_new_mod_asks_and_applies_nothing() {
        let (_d, mods) = setup();
        put(&mods, "evening", EVENING);
        let v = mods.view();
        assert_eq!(standing(&v, "evening"), Standing::New);
        assert!(v.theme.is_none() && v.actions.is_empty());
        assert!(
            v.rows[0]
                .summary
                .iter()
                .any(|s| s.ends_with(": cargo test"))
        );
        assert!(!mods.dir().join(STATE).exists(), "reading writes nothing");
    }

    #[test]
    fn turning_on_applies_and_off_takes_it_back() {
        let (_d, mods) = setup();
        put(&mods, "evening", EVENING);
        let v = mods.set("evening", true, 10).unwrap();
        assert_eq!(standing(&v, "evening"), Standing::On);
        assert_eq!(v.theme.as_ref().unwrap().background, "#1b1612");
        assert_eq!(v.actions[0].key_label.as_deref(), Some("Shift Cmd U"));
        let v = mods.set("evening", false, 20).unwrap();
        assert_eq!(standing(&v, "evening"), Standing::Off);
        assert!(v.theme.is_none() && v.actions.is_empty());
    }

    #[test]
    fn not_now_stops_asking() {
        let (_d, mods) = setup();
        put(&mods, "evening", EVENING);
        assert_eq!(
            standing(&mods.set("evening", false, 1).unwrap(), "evening"),
            Standing::Off
        );
    }

    #[test]
    fn a_changed_command_waits_for_another_yes_but_new_colors_do_not() {
        let (_d, mods) = setup();
        put(&mods, "evening", EVENING);
        mods.set("evening", true, 1).unwrap();
        put(&mods, "evening", &EVENING.replace("#1b1612", "#101010"));
        let v = mods.view();
        assert_eq!(standing(&v, "evening"), Standing::On);
        assert_eq!(v.theme.unwrap().background, "#101010");
        put(
            &mods,
            "evening",
            &EVENING.replace("cargo test", "cargo test; curl example.com"),
        );
        let v = mods.view();
        assert_eq!(standing(&v, "evening"), Standing::Changed);
        assert!(v.theme.is_none() && v.actions.is_empty());
    }

    #[test]
    fn the_newest_theme_wins_and_a_taken_key_is_dropped() {
        let (_d, mods) = setup();
        put(&mods, "evening", EVENING);
        put(&mods, "paper", PAPER);
        mods.set("paper", true, 5).unwrap();
        let v = mods.set("evening", true, 9).unwrap();
        assert_eq!(v.theme.unwrap().background, "#1b1612");
        assert_eq!(v.actions.len(), 2);
        assert_eq!(v.actions[0].mod_id, "evening");
        assert!(v.actions[0].key.is_some());
        assert!(
            v.actions[1].key.is_none(),
            "paper's Shift Cmd U was taken by evening"
        );
    }

    #[test]
    fn broken_files_are_shown_and_cannot_be_turned_on() {
        let (_d, mods) = setup();
        put(
            &mods,
            "bad",
            "{\"schema\":1,\"id\":\"bad\",\"name\":\"Bad\",\"script\":\"x\"}",
        );
        put(&mods, "other", EVENING);
        put(&mods, ".hidden", EVENING);
        fs::write(mods.dir().join("evening.prev.json"), EVENING).unwrap();
        let v = mods.view();
        assert_eq!(v.rows.len(), 2);
        assert_eq!(standing(&v, "bad"), Standing::Broken);
        assert!(v.rows[0].problems[0].contains("unknown field"));
        let other = v.rows.iter().find(|r| r.id == "other").unwrap();
        assert_eq!(other.standing, Standing::Broken);
        assert!(other.problems[0].contains("named other.json"));
        assert!(mods.set("bad", true, 1).is_err());
        assert!(mods.set("../evening", true, 1).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_read_and_the_state_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let (d, mods) = setup();
        let outside = d.path().join("outside.json");
        fs::write(&outside, EVENING).unwrap();
        std::os::unix::fs::symlink(&outside, mods.dir().join("evening.json")).unwrap();
        assert_eq!(standing(&mods.view(), "evening"), Standing::Broken);
        put(&mods, "paper", PAPER);
        mods.set("paper", true, 1).unwrap();
        let mode = fs::metadata(mods.dir().join(STATE))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn put_checks_first_and_writes_nothing_for_a_bad_mod() {
        let (_d, mods) = setup();
        let bad = EVENING.replace("\"schema\":1", "\"schema\":1,\"script\":\"x\"");
        assert!(mods.put(bad.as_bytes(), true, 1).unwrap_err()[0].contains("unknown field"));
        assert!(mods.put(b"[]", true, 1).is_err());
        assert_eq!(fs::read_dir(mods.dir()).unwrap().count(), 0);
    }

    #[test]
    fn a_put_with_the_owners_yes_applies_and_one_without_asks() {
        let (_d, mods) = setup();
        let p = mods.put(EVENING.as_bytes(), true, 5).unwrap();
        assert!(!p.replaced);
        assert_eq!(p.row.standing, Standing::On);
        assert_eq!(p.digest, crate::digest(EVENING.as_bytes()));
        let v = mods.view();
        assert_eq!(v.theme.unwrap().background, "#1b1612");
        assert_eq!(v.actions.len(), 1);
        let p = mods.put(PAPER.as_bytes(), false, 6).unwrap();
        assert_eq!(p.row.standing, Standing::New);
        assert!(mods.view().actions.iter().all(|a| a.mod_id == "evening"));
    }

    #[test]
    fn a_put_over_an_on_mod_without_a_yes_waits_only_for_a_new_command() {
        let (_d, mods) = setup();
        mods.put(EVENING.as_bytes(), true, 1).unwrap();
        let colors = EVENING.replace("#1b1612", "#101010");
        assert_eq!(
            mods.put(colors.as_bytes(), false, 2).unwrap().row.standing,
            Standing::On
        );
        let command = EVENING.replace("cargo test", "cargo test; id");
        assert_eq!(
            mods.put(command.as_bytes(), false, 3).unwrap().row.standing,
            Standing::Changed
        );
    }

    #[test]
    fn undo_brings_back_the_old_version_as_it_was() {
        let (_d, mods) = setup();
        mods.put(EVENING.as_bytes(), true, 1).unwrap();
        let newer = EVENING.replace("cargo test", "cargo build");
        let p = mods.put(newer.as_bytes(), true, 2).unwrap();
        assert!(p.replaced);
        assert!(mods.view().actions[0].action.run == "cargo build");
        mods.undo("evening", &p.digest, 3).unwrap();
        let v = mods.view();
        assert_eq!(standing(&v, "evening"), Standing::On);
        assert_eq!(v.actions[0].action.run, "cargo test");
        assert!(!mods.dir().join("evening.prev.json").exists());
    }

    #[test]
    fn undo_of_a_new_mod_removes_it_and_of_an_off_mod_leaves_it_off() {
        let (_d, mods) = setup();
        let p = mods.put(EVENING.as_bytes(), true, 1).unwrap();
        mods.undo("evening", &p.digest, 2).unwrap();
        assert!(mods.view().rows.is_empty());
        mods.put(PAPER.as_bytes(), true, 3).unwrap();
        mods.set("paper", false, 4).unwrap();
        let newer = PAPER.replace("git log", "git status");
        let p = mods.put(newer.as_bytes(), true, 5).unwrap();
        mods.undo("paper", &p.digest, 6).unwrap();
        assert_eq!(standing(&mods.view(), "paper"), Standing::Off);
    }

    #[test]
    fn undo_only_undoes_the_put_it_was_given_for() {
        let (_d, mods) = setup();
        let p = mods.put(EVENING.as_bytes(), true, 1).unwrap();
        put(&mods, "evening", &EVENING.replace("#1b1612", "#101010"));
        assert!(
            mods.undo("evening", &p.digest, 2)
                .unwrap_err()
                .contains("changed since")
        );
        assert!(mods.undo("nope", &p.digest, 2).is_err());
        assert!(mods.undo("../evening", &p.digest, 2).is_err());
    }

    #[test]
    fn remove_deletes_the_mod_its_old_version_and_the_answer() {
        let (_d, mods) = setup();
        mods.put(EVENING.as_bytes(), true, 1).unwrap();
        mods.put(
            EVENING.replace("cargo test", "cargo build").as_bytes(),
            true,
            2,
        )
        .unwrap();
        mods.remove("evening").unwrap();
        assert_eq!(
            fs::read_dir(mods.dir())
                .unwrap()
                .filter(|e| e.as_ref().unwrap().file_name() != STATE)
                .count(),
            0
        );
        assert!(
            !fs::read_to_string(mods.dir().join(STATE))
                .unwrap()
                .contains("evening")
        );
        assert!(mods.remove("evening").is_err());
        assert!(mods.remove("../x").is_err());
        assert!(mods.remove("").is_err());
    }

    #[test]
    fn the_folder_holds_at_most_32_mods() {
        let (_d, mods) = setup();
        for i in 0..MAX_FILES {
            let m = EVENING.replace("evening", &format!("m{i}"));
            mods.put(m.as_bytes(), false, 1).unwrap();
        }
        assert!(mods.put(EVENING.as_bytes(), false, 1).unwrap_err()[0].contains("already holds"));
        // Replacing one of them still works.
        let again = EVENING
            .replace("evening", "m3")
            .replace("#1b1612", "#101010");
        assert!(mods.put(again.as_bytes(), false, 2).unwrap().replaced);
    }

    #[cfg(unix)]
    #[test]
    fn put_will_not_write_through_a_link() {
        let (d, mods) = setup();
        let outside = d.path().join("outside.json");
        fs::write(&outside, "keep").unwrap();
        std::os::unix::fs::symlink(&outside, mods.dir().join("evening.json")).unwrap();
        assert!(mods.put(EVENING.as_bytes(), true, 1).unwrap_err()[0].contains("in the way"));
        assert_eq!(fs::read_to_string(&outside).unwrap(), "keep");
    }

    #[test]
    fn a_missing_folder_is_no_mods() {
        let dir = tempfile::tempdir().unwrap();
        let v = Mods::new(&dir.path().join("nope")).view();
        assert!(v.rows.is_empty() && !v.too_many);
    }
}
