//! `host.credential_sweep`: which files under the owner's own folders hold a password or key.
//!
//! It answers with paths, line numbers and counts, never a value or a line of a file. It moves and
//! changes nothing. A file that also stands where others may have a copy (git, a synced folder, a log,
//! an agent's transcript) is marked: taking the value out does not undo that, so it has to be changed
//! where it is used.
//!
//! It reads what `places` allows, follows no link, and gives up after a while and says so. Agents'
//! transcripts are only searched for the values found. `.env` files are what programs sign in with:
//! they are named and not opened.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs::{DirEntry, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use hq_core::credential_finder as finder;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{MAX_BYTES, err, places, read};
use crate::proto::ErrorBody;

/// The caller waits a minute for the answer.
const WALK_FOR: Duration = Duration::from_secs(30);
const GIT_FOR: Duration = Duration::from_secs(8);
const TRANSCRIPTS_FOR: Duration = Duration::from_secs(12);
const COMPARE_FOR: Duration = Duration::from_secs(3);
const MAX_FOLDERS: usize = 10;
/// Files the answer names, and lines of each. The answer is one line on the control socket.
const MAX_FILES: usize = 200;
const MAX_LINES: usize = 10;
const MAX_ENV_FILES: usize = 50;
/// A shorter value stands in a transcript by chance.
const MIN_TRACED_CHARS: usize = 8;
/// Values looked for in transcripts. More than this are not the owner's own.
const MAX_TRACED: usize = 5_000;
/// Files the short list for a watch has room for.
const MAX_MARKS: usize = 10_000;
const MARK_BYTES: usize = 8;
/// Stands in a path where the file's own name holds the value.
const HIDDEN: &str = "[hidden]";
const CHUNK: usize = 1024 * 1024;

/// Kinds of files people, agents and programs write logins in.
const ENDINGS: &[&str] = &[
    "md",
    "markdown",
    "txt",
    "text",
    "org",
    "rst",
    "csv",
    "tsv",
    "json",
    "yaml",
    "yml",
    "toml",
    "ini",
    "cfg",
    "conf",
    "properties",
    "log",
    "sh",
];
/// Folders full of what others wrote or a program made.
const PASSED_OVER: &[&str] = &[
    "node_modules",
    "target",
    "vendor",
    "dist",
    "build",
    "venv",
    "Pods",
];
/// Where agents keep what was said in their sessions, from the home folder.
const TRANSCRIPTS: &[&str] = &[
    ".claude/projects",
    ".codex/sessions",
    ".codex/archived_sessions",
];
/// Names a folder has when a service copies it to its own computers.
const SYNCED: &[&str] = &[
    "dropbox",
    "google drive",
    "googledrive",
    "onedrive",
    "icloud",
    "nextcloud",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Params {
    folders: Vec<String>,
    /// Also a mark and a count for every file, for a watch that compares two looks.
    #[serde(default)]
    marks: bool,
}

/// Why a value has to be changed where it is used, also once it is out of the file.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Exposed {
    Git,
    Log,
    Synced,
    Transcript,
}

impl Exposed {
    fn word(self) -> &'static str {
        match self {
            Self::Git => "git",
            Self::Log => "log",
            Self::Synced => "synced",
            Self::Transcript => "transcript",
        }
    }
}

#[derive(Default)]
struct Found {
    lines: Vec<usize>,
    likely: usize,
    exposed: BTreeSet<Exposed>,
    /// The path to say, when the real one holds a value.
    said: Option<String>,
}

#[derive(Default)]
struct Walk {
    found: BTreeMap<PathBuf, Found>,
    /// Which files a value stands in. It never leaves this process.
    values: HashMap<Vec<u8>, BTreeSet<PathBuf>>,
    env_files: Vec<PathBuf>,
    read: usize,
    unread: usize,
    /// Files a cloud folder keeps elsewhere. Reading one would fetch it.
    away: usize,
    /// Files where only ordinary words stand behind a label such as `password`.
    maybe: usize,
    too_large: usize,
    finished: bool,
}

fn has_ending(path: &Path, endings: &[&str]) -> bool {
    path.extension()
        .is_some_and(|e| endings.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// The real place of a folder the owner named.
fn root(home: &Path, path: &str) -> Result<PathBuf, ErrorBody> {
    let real_home = home
        .canonicalize()
        .map_err(|_| err("not_found", "this user has no home folder"))?;
    if matches!(path, "~" | "~/") {
        return Ok(real_home);
    }
    let real = super::place(home, path.trim_end_matches('/'))?;
    let is_folder = real.symlink_metadata().is_ok_and(|m| m.is_dir());
    is_folder.then_some(real).ok_or_else(|| {
        err(
            "not_a_folder",
            "that is not a folder on this computer, or it is a link",
        )
    })
}

/// Whether a scan goes into the folder `path` called `name`.
fn enters(home: &Path, path: &Path, name: &str) -> bool {
    let inside = path.strip_prefix(home).unwrap_or(path);
    let library = inside == Path::new(name) && name.eq_ignore_ascii_case("Library");
    let passed_over = library || PASSED_OVER.contains(&name);
    !passed_over && places::leads_to_agent_notes(inside).unwrap_or(true)
}

fn is_env_file(name: &str) -> bool {
    let sample = ["example", "sample", "template", "dist"];
    (name == ".env" || name.starts_with(".env.")) && !sample.iter().any(|end| name.ends_with(end))
}

/// Whether the file's bytes are not on this computer, as with "Optimize Mac Storage".
#[cfg(target_os = "macos")]
fn is_away(meta: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    meta.st_flags() & SF_DATALESS != 0
}

#[cfg(not(target_os = "macos"))]
fn is_away(_meta: &std::fs::Metadata) -> bool {
    false
}

/// The path without any of the file's own values, if it holds one.
fn without_values<'a>(path: &Path, values: impl Iterator<Item = &'a str>) -> Option<String> {
    let real = path.to_string_lossy();
    let mut values: Vec<&str> = values.filter(|v| real.contains(v)).collect();
    values.sort_by_key(|v| std::cmp::Reverse(v.len()));
    let said = values
        .iter()
        .fold(real.to_string(), |said, v| said.replace(v, HIDDEN));
    (!values.is_empty()).then_some(said)
}

impl Walk {
    fn folder(&mut self, home: &Path, root: PathBuf, until: Instant) {
        let mut waiting = vec![root];
        while let Some(at) = waiting.pop() {
            if Instant::now() >= until {
                self.finished = false;
                return;
            }
            let Ok(entries) = std::fs::read_dir(&at) else {
                self.unread += 1;
                continue;
            };
            let mut entries: Vec<DirEntry> = entries.flatten().collect();
            entries.sort_by_key(DirEntry::file_name);
            for entry in entries {
                // Of the entry itself: a link is neither.
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                let (name, path) = (entry.file_name(), entry.path());
                let name = name.to_string_lossy();
                if kind.is_dir() {
                    if enters(home, &path, &name) {
                        waiting.push(path);
                    }
                } else if kind.is_file() && is_env_file(&name) {
                    self.env_files.push(path);
                } else if kind.is_file() && has_ending(&path, ENDINGS) && Instant::now() < until {
                    self.file(home, path);
                }
            }
        }
    }

    fn file(&mut self, home: &Path, path: PathBuf) {
        if places::allowed(home, &path).is_err() {
            return;
        }
        let meta = path.metadata();
        if meta.as_ref().is_ok_and(is_away) {
            self.away += 1;
            return;
        }
        if meta.is_ok_and(|m| m.len() > MAX_BYTES) {
            self.too_large += 1;
            return;
        }
        let text = match read(home, &path) {
            Ok(opened) => opened.text,
            Err(e) => {
                // Bytes that are not text hold no note.
                self.unread += usize::from(e.code != "not_text");
                return;
            }
        };
        self.read += 1;
        let spots = finder::spots(&text);
        let likely: Vec<_> = spots.iter().filter(|s| s.likely).collect();
        if likely.is_empty() {
            self.maybe += usize::from(!spots.is_empty());
            return;
        }
        let mut lines: Vec<usize> = likely.iter().map(|s| s.line).collect();
        lines.dedup();
        for spot in &likely {
            if spot.value.chars().count() >= MIN_TRACED_CHARS {
                let files = self
                    .values
                    .entry(spot.value.as_bytes().to_vec())
                    .or_default();
                files.insert(path.clone());
            }
        }
        let found = Found {
            lines,
            likely: likely.len(),
            exposed: BTreeSet::new(),
            said: without_values(&path, spots.iter().map(|s| s.value)),
        };
        self.found.insert(path, found);
    }

    /// Marks what can be told from where each file stands. Says whether git was asked about every one.
    fn mark(&mut self, home: &Path, until: Instant) -> bool {
        let mut by_folder: BTreeMap<PathBuf, Vec<PathBuf>> = BTreeMap::new();
        for (path, found) in &mut self.found {
            if has_ending(path, &["log"]) || is_under(path, home, |name| name == "logs") {
                found.exposed.insert(Exposed::Log);
            }
            if is_synced(path, home) {
                found.exposed.insert(Exposed::Synced);
            }
            if let Some(folder) = path.parent() {
                by_folder
                    .entry(folder.into())
                    .or_default()
                    .push(path.clone());
            }
        }
        let mut all_asked = true;
        for (folder, files) in by_folder {
            if Instant::now() >= until {
                return false;
            }
            let Some(kept) = kept_in_git(&folder, &files) else {
                all_asked = false;
                continue;
            };
            for path in kept {
                if let Some(found) = self.found.get_mut(&path) {
                    found.exposed.insert(Exposed::Git);
                }
            }
        }
        all_asked
    }

    /// Marks the files whose value also stands in what an agent kept of a session: then a model's
    /// provider has seen it. Says whether every transcript was read.
    fn trace(&mut self, home: &Path, until: Instant) -> bool {
        if self.values.is_empty() {
            return true;
        }
        if self.values.len() > MAX_TRACED {
            return false;
        }
        // A transcript is JSON, and tools quote JSON in it once more, so a sign may stand behind
        // backslashes.
        let mut written: HashMap<String, &[u8]> = HashMap::new();
        for value in self.values.keys() {
            let Ok(text) = std::str::from_utf8(value) else {
                continue;
            };
            let once = in_json(text);
            for form in [in_json(&once), once, text.to_string()] {
                written.insert(form, value);
            }
        }
        let longest = written.keys().map(String::len).max().unwrap_or_default();
        // The longest first: where one value begins another, the whole of it is what stands there.
        let mut any: Vec<&String> = written.keys().collect();
        any.sort_by_key(|v| std::cmp::Reverse(v.len()));
        let any: Vec<String> = any.into_iter().map(|v| regex::escape(v)).collect();
        let Ok(any) = regex::bytes::RegexBuilder::new(&any.join("|"))
            .size_limit(64 * 1024 * 1024)
            .build()
        else {
            return false;
        };
        let mut seen: BTreeSet<Vec<u8>> = BTreeSet::new();
        let mut all_read = true;
        let compare_until = until + COMPARE_FOR;
        let (paths, all_listed) = transcripts(home, until);
        all_read &= all_listed;
        for path in paths {
            let done = File::open(&path).is_ok_and(|mut file| {
                let mut buffer = Vec::with_capacity(CHUNK + longest);
                loop {
                    if Instant::now() >= until {
                        return false;
                    }
                    let kept = buffer.len();
                    match (&mut file).take(CHUNK as u64).read_to_end(&mut buffer) {
                        Ok(_) if buffer.len() == kept => return true,
                        Ok(_) => {}
                        Err(_) => return false,
                    }
                    seen.extend(any.find_iter(&buffer).map(|m| m.as_bytes().to_vec()));
                    // A value may stand across two chunks.
                    let over = buffer.len().saturating_sub(longest.saturating_sub(1));
                    buffer.drain(..over);
                }
            });
            all_read &= done;
        }
        let holds = |whole: &[u8], part: &[u8]| whole.windows(part.len()).any(|w| w == part);
        let mut said: BTreeSet<&[u8]> = BTreeSet::new();
        for (form, value) in &written {
            if said.contains(value) {
                continue;
            }
            // Most stand there alone. Only the others are looked for inside longer ones.
            let form = form.as_bytes();
            if seen.contains(form) || seen.iter().any(|s| s.len() > form.len() && holds(s, form)) {
                said.insert(value);
            }
            if Instant::now() >= compare_until {
                all_read = false;
                break;
            }
        }
        for path in said.iter().filter_map(|v| self.values.get(*v)).flatten() {
            if let Some(found) = self.found.get_mut(path) {
                found.exposed.insert(Exposed::Transcript);
            }
        }
        all_read
    }
}

fn is_under(path: &Path, home: &Path, named: impl Fn(&str) -> bool) -> bool {
    let inside = path.strip_prefix(home).unwrap_or(path);
    inside.parent().is_some_and(|folders| {
        folders.components().any(|c| match c {
            Component::Normal(name) => named(&name.to_string_lossy().to_lowercase()),
            _ => false,
        })
    })
}

fn is_synced(path: &Path, home: &Path) -> bool {
    // With "Desktop and Documents folders" on, a Mac lists both in its iCloud folder too.
    let icloud = home.join("Library/Mobile Documents/com~apple~CloudDocs");
    let in_icloud = ["Desktop", "Documents"].iter().any(|name| {
        path.starts_with(home.join(name)) && icloud.join(name).symlink_metadata().is_ok()
    });
    in_icloud
        || is_under(path, home, |name| {
            SYNCED.iter().any(|s| name.starts_with(s))
        })
}

/// A text as it stands between the quotes of a JSON string.
fn in_json(text: &str) -> String {
    let quoted = Value::from(text).to_string();
    quoted[1..quoted.len() - 1].to_string()
}

/// Those of `files` in `folder` that git keeps, so older versions hold what they held. `None` when git
/// could not say.
fn kept_in_git(folder: &Path, files: &[PathBuf]) -> Option<Vec<PathBuf>> {
    let in_a_repository = folder.ancestors().any(|at| at.join(".git").exists());
    if !in_a_repository {
        return Some(Vec::new());
    }
    let mut git = crate::host_git::command(folder)?;
    git.arg("--literal-pathspecs")
        .args(["ls-files", "-z", "--"]);
    git.args(files.iter().filter_map(|f| f.file_name()));
    let out = git.output().ok().filter(|out| out.status.success())?;
    let kept: BTreeSet<&[u8]> = out.stdout.split(|b| *b == 0).collect();
    let is_kept = |f: &&PathBuf| {
        f.file_name()
            .is_some_and(|name| kept.contains(name.as_encoded_bytes()))
    };
    Some(files.iter().filter(is_kept).cloned().collect())
}

/// Every transcript, newest first, and whether the time was enough to list them all.
fn transcripts(home: &Path, until: Instant) -> (Vec<PathBuf>, bool) {
    let mut waiting: Vec<PathBuf> = TRANSCRIPTS.iter().map(|at| home.join(at)).collect();
    let mut out: Vec<(SystemTime, PathBuf)> = Vec::new();
    let mut all = true;
    while let Some(at) = waiting.pop() {
        if Instant::now() >= until {
            all = false;
            break;
        }
        for entry in std::fs::read_dir(at).into_iter().flatten().flatten() {
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            if kind.is_dir() {
                waiting.push(path);
            } else if kind.is_file() && has_ending(&path, &["jsonl"]) {
                let changed = entry.metadata().and_then(|m| m.modified());
                out.push((changed.unwrap_or(SystemTime::UNIX_EPOCH), path));
            }
        }
    }
    out.sort_by(|a, b| b.cmp(a));
    (out.into_iter().map(|(_, path)| path).collect(), all)
}

pub(super) fn sweep(home: &Path, p: &Params) -> Result<Value, ErrorBody> {
    if p.folders.is_empty() || p.folders.len() > MAX_FOLDERS {
        return Err(err(
            "invalid_params",
            format!("name 1 to {MAX_FOLDERS} folders"),
        ));
    }
    let roots: Result<BTreeSet<PathBuf>, ErrorBody> =
        p.folders.iter().map(|f| root(home, f)).collect();
    let roots = roots?;
    let home = &root(home, "~")?;
    let mut walk = Walk {
        finished: true,
        ..Walk::default()
    };
    let until = Instant::now() + WALK_FOR;
    for root in &roots {
        // One folder inside another is gone through once.
        let inside_another = roots.iter().any(|r| r != root && root.starts_with(r));
        if !inside_another {
            walk.folder(home, root.clone(), until);
        }
    }
    let marked = walk.mark(home, Instant::now() + GIT_FOR);
    let traced = walk.trace(home, Instant::now() + TRANSCRIPTS_FOR) && marked;
    let marks = p.marks.then(|| marks(&walk));
    let mut said = answer(walk, traced);
    if let Some(marks) = marks {
        said["marks"] = json!(marks);
    }
    Ok(said)
}

/// Every file as a number made of its place, with how many values it holds. None at all when they are
/// too many for one answer: part of a list would make a watch take old files for new ones.
fn marks(walk: &Walk) -> Option<Vec<(String, usize)>> {
    let mark = |path: &Path| {
        hex::encode(&Sha256::digest(path.as_os_str().as_encoded_bytes())[..MARK_BYTES])
    };
    let all = walk.found.iter().map(|(path, f)| (mark(path), f.likely));
    (walk.found.len() <= MAX_MARKS).then(|| all.collect())
}

fn answer(mut walk: Walk, traced: bool) -> Value {
    let total = walk.found.len();
    let mut files: Vec<(PathBuf, Found)> = std::mem::take(&mut walk.found).into_iter().collect();
    // What others may have is most pressing.
    files.sort_by_key(|(_, f)| std::cmp::Reverse(f.exposed.len()));
    files.truncate(MAX_FILES);
    let files: Vec<Value> = files
        .iter()
        .map(|(path, found)| {
            json!({
                "path": found.said.clone().unwrap_or_else(|| path.to_string_lossy().into()),
                "count": found.likely,
                "lines": found.lines.iter().take(MAX_LINES).collect::<Vec<_>>(),
                "exposed": found.exposed.iter().map(|e| e.word()).collect::<Vec<_>>(),
                // One whose name is not said cannot be asked for by it.
                "note": places::is_note(path) && found.said.is_none(),
            })
        })
        .collect();
    walk.env_files.sort();
    let env_files = walk.env_files.len();
    walk.env_files.truncate(MAX_ENV_FILES);
    let env_shown: Vec<_> = walk.env_files.iter().map(|p| p.to_string_lossy()).collect();
    json!({
        "files": files,
        "total": total,
        "read": walk.read,
        "maybe": walk.maybe,
        "unread": walk.unread,
        "away": walk.away,
        "too_large": walk.too_large,
        "env_files": env_shown,
        "env_total": env_files,
        "finished": walk.finished,
        "exposure_checked": traced,
    })
}

#[cfg(test)]
mod tests {
    use super::super::call_in;
    use super::super::tests::{home, planted};
    use super::*;

    fn write(home: &Path, path: &str, text: &str) {
        let file = home.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    fn sweep_of(home: &Path, folders: &[&str]) -> Value {
        call_in(
            home,
            "host.credential_sweep",
            &json!({ "folders": folders }),
        )
        .unwrap()
    }

    /// Path from the home folder, with why the value is out already.
    fn files(home: &Path, seen: &Value) -> BTreeMap<String, Vec<String>> {
        let home = home.canonicalize().unwrap();
        let entries = seen["files"].as_array().unwrap().iter();
        entries
            .map(|f| {
                let path = Path::new(f["path"].as_str().unwrap());
                let short = path.strip_prefix(&home).unwrap().display().to_string();
                (short, serde_json::from_value(f["exposed"].clone()).unwrap())
            })
            .collect()
    }

    fn note() -> String {
        format!("# acme\nPassword: {}\n", planted())
    }

    #[test]
    fn it_names_the_files_and_lines_and_never_a_value() {
        let (_tmp, home) = home();
        write(&home, "Documents/a/staging.md", &note());
        write(&home, "Documents/app.yaml", &note());
        write(&home, "Documents/manual.md", "Password: required\n");
        write(&home, "Documents/plain.md", "nothing here\n");
        write(&home, "Documents/photo.jpg", &note());
        write(&home, "Documents/node_modules/x/README.md", &note());
        write(&home, "Documents/.env", &note());
        write(&home, "Documents/.env.example", &note());
        write(&home, "Documents/.keys/notes.md", &note());
        write(
            &home,
            "Documents/big.md",
            &(note() + &"a".repeat(MAX_BYTES as usize)),
        );
        write(&home, "elsewhere.md", &note());
        std::os::unix::fs::symlink(home.join("elsewhere.md"), home.join("Documents/l.md")).unwrap();
        std::os::unix::fs::symlink(&home, home.join("Documents/loop")).unwrap();

        let seen = sweep_of(&home, &["~/Documents", "~/Documents/", "~/Documents/a"]);
        let found = files(&home, &seen);
        let names: Vec<_> = found.keys().map(String::as_str).collect();
        assert_eq!(names, ["Documents/a/staging.md", "Documents/app.yaml"]);
        assert_eq!(seen["total"], 2);
        assert_eq!(seen["files"][0]["lines"], json!([2]));
        assert_eq!((&seen["maybe"], &seen["too_large"]), (&json!(1), &json!(1)));
        assert_eq!(seen["env_total"], 1);
        assert_eq!(seen["finished"], true);
        assert!(!seen.to_string().contains(&planted()));
        let notes: Vec<_> = seen["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| &f["note"])
            .collect();
        assert_eq!(notes, [&json!(true), &json!(false)]);
    }

    #[test]
    fn a_name_that_holds_the_value_is_not_said() {
        let (_tmp, home) = home();
        write(&home, &format!("Documents/wifi {}.md", planted()), &note());
        let seen = sweep_of(&home, &["~"]);
        assert!(!seen.to_string().contains(&planted()));
        let path = seen["files"][0]["path"].as_str().unwrap();
        assert!(path.ends_with("Documents/wifi [hidden].md"), "{path}");
        assert_eq!(seen["files"][0]["note"], false);
    }

    #[test]
    fn a_watch_hears_of_every_file_and_nothing_of_its_name() {
        let (_tmp, home) = home();
        for n in 0..MAX_FILES + 5 {
            write(&home, &format!("Documents/n{n}.md"), &note());
        }
        let asked = |marks| json!({ "folders": ["~"], "marks": marks });
        let call = |marks| call_in(&home, "host.credential_sweep", &asked(marks)).unwrap();
        let seen = call(true);
        assert_eq!(seen["files"].as_array().unwrap().len(), MAX_FILES);
        let marks: BTreeSet<String> = seen["marks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| m[0].as_str().unwrap().to_string())
            .collect();
        assert_eq!(marks.len(), MAX_FILES + 5);
        assert!(marks.iter().all(|m| m.len() == 2 * MARK_BYTES));
        assert!(call(false).get("marks").is_none());
    }

    #[test]
    fn git_that_cannot_answer_is_not_taken_for_a_no() {
        let (_tmp, home) = home();
        write(&home, "repo/kept.md", &note());
        write(&home, "repo/.git/HEAD", "nothing git can read");
        assert_eq!(sweep_of(&home, &["~"])["exposure_checked"], false);
    }

    #[test]
    fn a_value_with_a_quote_in_it_is_found_in_a_transcript() {
        let (_tmp, home) = home();
        let value = ["br\"avo\\", "4567"].concat();
        write(&home, "Documents/a.md", &format!("Password: `{value}`\n"));
        let line = json!({ "text": format!("it is {value}") }).to_string();
        write(&home, ".claude/projects/-app/one.jsonl", &line);
        let found = files(&home, &sweep_of(&home, &["~/Documents"]));
        assert_eq!(found["Documents/a.md"], ["transcript"]);
    }

    #[test]
    fn many_values_in_one_file_do_not_hold_the_host_up() {
        let (_tmp, home) = home();
        let many = |n: usize| -> String {
            let line = |i| format!("Password: brav{i:05}x{}\n", i * 7);
            (0..n).map(line).collect()
        };
        write(&home, "Documents/a.md", &many(MAX_TRACED - 1));
        write(&home, ".claude/projects/-app/one.jsonl", &many(MAX_TRACED));
        let began = Instant::now();
        sweep_of(&home, &["~/Documents"]);
        assert!(began.elapsed() < Duration::from_secs(40));
        write(&home, "Documents/a.md", &many(MAX_TRACED + 1));
        let seen = sweep_of(&home, &["~/Documents"]);
        assert_eq!(seen["exposure_checked"], false);
    }

    #[test]
    fn the_home_folder_brings_agents_notes_and_not_what_stands_beside_them() {
        let (_tmp, home) = home();
        for path in [
            ".claude/projects/-app/memory/staging.md",
            ".claude/settings.json",
            ".codex/auth.json",
            ".config/tool/keys.json",
            ".ssh/notes.md",
            "Library/notes.md",
            "code/app/.claude/rules/test.md",
        ] {
            write(&home, path, &note());
        }
        let found = files(&home, &sweep_of(&home, &["~"]));
        let names: Vec<_> = found.keys().map(String::as_str).collect();
        assert_eq!(
            names,
            [
                ".claude/projects/-app/memory/staging.md",
                "code/app/.claude/rules/test.md"
            ]
        );
    }

    #[test]
    fn a_value_others_may_have_is_marked_with_where() {
        let (_tmp, home) = home();
        let other = ["bravo", "-4567"].concat();
        write(&home, "Documents/quiet.md", &format!("Password: {other}\n"));
        write(&home, "Dropbox/notes.md", &format!("Password: {other}\n"));
        write(
            &home,
            "Documents/logs/run.txt",
            &format!("Password: {other}\n"),
        );
        write(&home, "Documents/said.md", &note());
        // The value stands where one chunk ends and the next begins.
        let said = format!("{}{}\"}}\n", "x".repeat(CHUNK - 4), planted());
        write(&home, ".claude/projects/-app/one.jsonl", &said);
        write(&home, "repo/kept.md", &format!("Password: {other}\n"));
        write(&home, "repo/new.md", &format!("Password: {other}\n"));
        for args in [&["init", "-q"][..], &["add", "kept.md"]] {
            let mut git = std::process::Command::new("git");
            assert!(
                git.arg("-C")
                    .arg(home.join("repo"))
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        let seen = sweep_of(&home, &["~"]);
        assert_eq!(seen["exposure_checked"], true);
        let found = files(&home, &seen);
        let expected = [
            ("Documents/logs/run.txt", vec!["log"]),
            ("Documents/quiet.md", vec![]),
            ("Documents/said.md", vec!["transcript"]),
            ("Dropbox/notes.md", vec!["synced"]),
            ("repo/kept.md", vec!["git"]),
            ("repo/new.md", vec![]),
        ];
        for (path, exposed) in expected {
            assert_eq!(found[path], exposed, "{path}");
        }
        assert_eq!(found.len(), 6);
    }

    #[test]
    fn only_a_folder_of_the_owners_is_gone_through() {
        let (tmp, home) = home();
        write(&home, ".ssh/notes.md", &note());
        write(&home, "Documents/a.md", &note());
        std::os::unix::fs::symlink(tmp.path(), home.join("out")).unwrap();
        for (path, code) in [
            (tmp.path().to_str().unwrap(), "not_here"),
            ("/", "invalid_path"),
            ("~/.ssh", "not_here"),
            ("~/.claude", "not_here"),
            ("~/Library", "not_here"),
            ("~/out", "not_a_folder"),
            ("~/Documents/a.md", "not_a_folder"),
            ("~/none", "not_a_folder"),
            ("~/../x", "invalid_path"),
        ] {
            let asked = json!({ "folders": [path] });
            let e = call_in(&home, "host.credential_sweep", &asked).unwrap_err();
            assert_eq!(e.code, code, "{path}");
        }
        assert!(call_in(&home, "host.credential_sweep", &json!({ "folders": [] })).is_err());
    }

    #[test]
    fn it_stops_when_its_time_is_over_and_says_so() {
        let (_tmp, home) = home();
        write(&home, "Documents/a.md", &note());
        let home = home.canonicalize().unwrap();
        let mut walk = Walk {
            finished: true,
            ..Walk::default()
        };
        walk.folder(&home, home.clone(), Instant::now());
        let seen = answer(walk, true);
        assert_eq!(
            (&seen["finished"], &seen["total"]),
            (&json!(false), &json!(0))
        );
    }
}
