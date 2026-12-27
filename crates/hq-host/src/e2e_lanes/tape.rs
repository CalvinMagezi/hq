//! A lane's recording: what its pages were answered, kept so that the same run can be played again
//! with no network. Only our own engine makes and plays one (`--record`, `--replay`), and only the
//! owner's chat asks. It holds what the pages showed, so it is as private as the account it was made
//! with: it stays under `~/.hq/browser/runs/<lane>/`, owner only, and is removed after a week. No
//! request can read it or name a path, only the id of a run that recorded one.

use super::{Failure, HQ, Lanes, now, short};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// The answers, as the engine writes them.
const TAPE: &str = "tape.jsonl";
/// What HQ needs to say which run a recording is of.
const ABOUT: &str = "tape.json";
const KEEP_SECS: u64 = 7 * 24 * 60 * 60;

/// What a run does with a recording.
pub(super) enum Tape {
    Record,
    /// Plays the one this run made.
    Play(String),
}

impl Tape {
    /// What `e2e.open` asked for, refused when this run cannot do it.
    pub(super) fn asked(p: &Value, engine: &str, holder: &str) -> Result<Option<Tape>, Failure> {
        let record = p["record"] == json!(true);
        let play = p["play"].as_str().unwrap_or("");
        let tape = match (record, play) {
            (false, "") => return Ok(None),
            (true, "") => Tape::Record,
            (false, id) if super::plain(id, &['-']) => Tape::Play(id.to_string()),
            (false, _) => return Err(("no_recording", "play is the id of a run".into())),
            _ => {
                return Err((
                    "unsupported",
                    "a run records or plays a recording, not both".into(),
                ));
            }
        };
        if engine != "ekyuma" {
            return Err(("unsupported", "recordings need the ekyuma engine".into()));
        }
        if holder != HQ {
            return Err((
                "unsupported",
                "recordings are for the owner's own chat".into(),
            ));
        }
        Ok(Some(tape))
    }
}

/// A folder only the owner can enter.
fn private_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

impl Lanes {
    fn run_dir(&self, id: &str) -> PathBuf {
        self.browser.join("runs").join(id)
    }

    /// The words the worker of lane `id` is started with for its recording.
    pub(super) fn tape_args(&self, tape: Option<&Tape>, id: &str) -> Result<Vec<String>, Failure> {
        let (flag, file) = match tape {
            None => return Ok(Vec::new()),
            Some(Tape::Record) => {
                let dir = self.run_dir(id);
                private_dir(&dir).map_err(|e| {
                    (
                        "spawn_failed",
                        format!("could not make the run's folder: {e}"),
                    )
                })?;
                ("--record", dir.join(TAPE))
            }
            Some(Tape::Play(from)) => {
                let file = self.run_dir(from).join(TAPE);
                if !file.is_file() {
                    return Err((
                        "no_recording",
                        format!(
                            "there is no recording of run {from} on this computer: `list` shows those kept, for 7 days"
                        ),
                    ));
                }
                ("--replay", file)
            }
        };
        Ok(vec![flag.into(), file.to_string_lossy().into_owned()])
    }

    /// Notes what a recording is of, once its lane has started.
    pub(super) fn label_tape(&self, id: &str, meta: &Map<String, Value>, allow: &[String]) {
        let about = json!({
            "lane": id,
            "title": meta.get("title"),
            "target": meta.get("target"),
            "allow": allow,
            "at": now(),
        });
        let _ = std::fs::write(self.run_dir(id).join(ABOUT), about.to_string());
    }

    /// Removes the recording of a run that never started.
    pub(super) fn drop_tape(&self, tape: Option<&Tape>, id: &str) {
        if matches!(tape, Some(Tape::Record)) {
            let _ = std::fs::remove_file(self.run_dir(id).join(TAPE));
        }
    }

    /// The recordings kept here, newest first. Old ones are removed on the way.
    pub(super) fn recordings(&self) -> Vec<Value> {
        let Ok(runs) = std::fs::read_dir(self.browser.join("runs")) else {
            return Vec::new();
        };
        let mut kept = Vec::new();
        for run in runs.flatten() {
            let dir = run.path();
            let Ok(made) = std::fs::metadata(dir.join(TAPE)) else {
                continue;
            };
            let age = made.modified().ok().and_then(|at| at.elapsed().ok());
            if age.is_some_and(|a| a.as_secs() > KEEP_SECS) {
                let _ = std::fs::remove_file(dir.join(TAPE));
                let _ = std::fs::remove_file(dir.join(ABOUT));
                continue;
            }
            let about = std::fs::read_to_string(dir.join(ABOUT))
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok());
            if let Some(mut about) = about {
                about["title"] = json!(short(about["title"].as_str().unwrap_or("")));
                about["kb"] = json!(made.len().div_ceil(1024));
                kept.push(about);
            }
        }
        kept.sort_by_key(|v| std::cmp::Reverse(v["at"].as_u64()));
        kept.truncate(20);
        kept
    }
}
