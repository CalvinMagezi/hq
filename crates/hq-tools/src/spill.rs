//! Spill: the full text of a tool output that was cut to fit the context, or of messages a
//! long turn compacted away, kept on disk so the agent can read it back (`tool_output_read`).
//!
//! Files live at `<vault>/_data/spill/<session>/<name>.txt`, are redacted of known secret shapes
//! before they are written, and are pruned after [`SPILL_RETENTION_DAYS`] by the daemon's cleanup
//! task. A ref is `spill:<session>/<name>`; both parts are checked so a ref can never name a
//! path outside the spill directory.

use anyhow::{Result, bail};
use async_trait::async_trait;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use hq_tool_api::registry::HqTool;

/// Spilled text older than this is deleted by [`prune`].
pub const SPILL_RETENTION_DAYS: u64 = 7;

/// Characters one `tool_output_read` call returns at most.
const MAX_READ_CHARS: usize = 20_000;

/// One spilled file is cut to this many bytes, so a runaway output cannot fill the disk.
const MAX_SPILL_BYTES: usize = 2_000_000;

fn spill_root(vault: &Path) -> PathBuf {
    vault.join("_data").join("spill")
}

fn safe_part(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn clean_part(s: &str) -> String {
    let out: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if out.is_empty() { "x".to_string() } else { out }
}

/// Writes `text` (redacted) for `session` under a name built from `label`, and returns its ref.
pub fn write(vault: &Path, session: &str, label: &str, text: &str) -> Result<String> {
    let session = clean_part(session);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let name = format!("{}-{nanos}", clean_part(label));
    let dir = spill_root(vault).join(&session);
    std::fs::create_dir_all(&dir)?;
    let mut body = hq_core::redact::redact_secrets(text);
    if body.len() > MAX_SPILL_BYTES {
        let cut = hq_core::tokens::snap_to_char_boundary(&body, MAX_SPILL_BYTES);
        body.truncate(cut);
        body.push_str("\n[spill cut here: the output was larger than 2 MB]");
    }
    std::fs::write(dir.join(format!("{name}.txt")), body)?;
    Ok(format!("spill:{session}/{name}"))
}

/// Reads `limit` characters of a spill from character `offset`. Returns the slice and the total
/// length in characters.
pub fn read(vault: &Path, reference: &str, offset: usize, limit: usize) -> Result<(String, usize)> {
    let Some((session, name)) = reference
        .trim()
        .strip_prefix("spill:")
        .and_then(|r| r.split_once('/'))
    else {
        bail!("not a spill ref: expected spill:<session>/<name>");
    };
    if !safe_part(session) || !safe_part(name) {
        bail!("not a spill ref: {reference}");
    }
    let path = spill_root(vault).join(session).join(format!("{name}.txt"));
    let text = std::fs::read_to_string(&path).map_err(|_| {
        anyhow::anyhow!("{reference} is gone (spills are kept for {SPILL_RETENTION_DAYS} days)")
    })?;
    let total = text.chars().count();
    let slice: String = text.chars().skip(offset).take(limit).collect();
    Ok((slice, total))
}

/// Matches one `find` shows, and how much text it shows around each.
const MAX_MATCHES: usize = 8;
const BEFORE_MATCH: usize = 100;
const AFTER_MATCH: usize = 500;

/// The places `wanted` appears from character `offset` on, ASCII case aside, each with the text
/// around it. The last value is the offset to search on from, when there is more.
fn find(text: &str, wanted: &str, offset: usize) -> (Vec<Value>, Option<usize>) {
    let all: Vec<char> = text.chars().collect();
    let wanted: Vec<char> = wanted.chars().map(|c| c.to_ascii_lowercase()).collect();
    let mut matches = Vec::new();
    let mut at = offset;
    while at + wanted.len() <= all.len() {
        let here = all[at..]
            .iter()
            .zip(&wanted)
            .all(|(c, w)| c.to_ascii_lowercase() == *w);
        if !here {
            at += 1;
            continue;
        }
        if matches.len() == MAX_MATCHES {
            return (matches, Some(at));
        }
        let from = at.saturating_sub(BEFORE_MATCH);
        let to = (at + AFTER_MATCH).min(all.len());
        let around: String = all[from..to].iter().collect();
        matches.push(json!({"offset": from, "text": around}));
        // A match inside the text just shown is not shown again.
        at = to.max(at + 1);
    }
    (matches, None)
}

/// Deletes spill files older than `max_age` and the session folders left empty. Returns how many
/// files went.
pub fn prune(vault: &Path, max_age: Duration) -> usize {
    let root = spill_root(vault);
    let Ok(sessions) = std::fs::read_dir(&root) else {
        return 0;
    };
    let now = SystemTime::now();
    let mut removed = 0;
    for session in sessions.flatten() {
        let dir = session.path();
        let Ok(files) = std::fs::read_dir(&dir) else {
            continue;
        };
        for file in files.flatten() {
            let old = file
                .metadata()
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age > max_age);
            if old && std::fs::remove_file(file.path()).is_ok() {
                removed += 1;
            }
        }
        let _ = std::fs::remove_dir(&dir);
    }
    removed
}

/// `tool_output_read`: reads back a spilled tool output or compacted transcript.
pub struct ToolOutputReadTool {
    vault: PathBuf,
}

impl ToolOutputReadTool {
    pub fn new(vault: PathBuf) -> Self {
        Self { vault }
    }
}

#[async_trait]
impl HqTool for ToolOutputReadTool {
    fn name(&self) -> &str {
        "tool_output_read"
    }

    fn description(&self) -> &str {
        "Read the full text of a tool output that was cut to fit, or of earlier messages this \
         turn compacted away. Pass the spill:... ref from the note that says the full text was \
         kept, and an offset to read further, or `find` to search it."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "ref": {"type": "string", "description": "The spill:<session>/<name> ref."},
                "find": {"type": "string", "description": "Text to search for."},
                "offset": {"type": "integer", "default": 0, "description": "Character to start from."},
                "limit": {"type": "integer", "default": 8000, "maximum": 20000, "description": "Characters to return."}
            },
            "required": ["ref"]
        })
    }

    fn checks_arguments(&self) -> bool {
        // The schema lists every argument `execute` reads.
        true
    }

    fn category(&self) -> &str {
        "memory"
    }

    fn search_hint(&self) -> Option<&str> {
        Some("read the full text of a truncated tool output")
    }

    fn is_read_only(&self) -> bool {
        true
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let Some(reference) = args.get("ref").and_then(|v| v.as_str()) else {
            return Ok(json!({"error": "missing required field: ref"}));
        };
        let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let limit = args
            .get("limit")
            .and_then(|v| v.as_u64())
            .unwrap_or(8_000)
            .clamp(1, MAX_READ_CHARS as u64) as usize;
        if let Some(wanted) = args.get("find").and_then(|v| v.as_str())
            && !wanted.is_empty()
        {
            return Ok(match read(&self.vault, reference, 0, usize::MAX) {
                Ok((text, total)) => {
                    let (matches, next) = find(&text, wanted, offset);
                    let mut out = json!({"ref": reference, "find": wanted, "total": total, "matches": matches});
                    if let Some(next) = next {
                        out["next_offset"] = json!(next);
                    }
                    out
                }
                Err(e) => json!({"error": e.to_string()}),
            });
        }
        match read(&self.vault, reference, offset, limit) {
            Ok((text, total)) => {
                let end = (offset + text.chars().count()).min(total);
                let mut out = json!({"ref": reference, "offset": offset, "end": end, "total": total, "text": text});
                if end < total {
                    out["next_offset"] = json!(end);
                }
                Ok(out)
            }
            Err(e) => Ok(json!({"error": e.to_string()})),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spill_reads_back_in_pieces_and_refuses_paths_outside() {
        let dir = tempfile::tempdir().unwrap();
        let body = "line\n".repeat(10);
        let r = write(dir.path(), "sess-1", "bash", &body).unwrap();
        assert!(r.starts_with("spill:sess-1/bash-"));
        let (first, total) = read(dir.path(), &r, 0, 10).unwrap();
        assert_eq!(total, 50);
        assert_eq!(first, "line\nline\n");
        let (rest, _) = read(dir.path(), &r, 45, 100).unwrap();
        assert_eq!(rest, "line\n");
        for bad in [
            "spill:../x/y",
            "spill:sess-1/../../etc",
            "spill:sess-1",
            "nope",
            "spill:a/b.txt",
        ] {
            assert!(read(dir.path(), bad, 0, 10).is_err(), "{bad}");
        }
    }

    #[test]
    fn secrets_are_redacted_before_they_reach_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let key = format!("sk-{}", "abcdefghijklmnopqrstuvwx1234");
        let r = write(dir.path(), "s", "out", &format!("token {key}")).unwrap();
        let (text, _) = read(dir.path(), &r, 0, 1_000).unwrap();
        assert!(!text.contains(&key), "{text}");
    }

    #[test]
    fn old_spills_are_pruned_and_new_ones_kept() {
        let dir = tempfile::tempdir().unwrap();
        let r = write(dir.path(), "s", "out", "kept").unwrap();
        assert_eq!(prune(dir.path(), Duration::from_secs(3_600)), 0);
        assert!(read(dir.path(), &r, 0, 10).is_ok());
        assert_eq!(prune(dir.path(), Duration::ZERO), 1);
        assert!(read(dir.path(), &r, 0, 10).is_err());
    }

    #[tokio::test]
    async fn the_tool_searches_a_spill() {
        let dir = tempfile::tempdir().unwrap();
        let body = format!("{}Send_Mail{}", "a".repeat(2_000), "b".repeat(2_000));
        let r = write(dir.path(), "s", "out", &body).unwrap();
        let tool = ToolOutputReadTool::new(dir.path().to_path_buf());
        let out = tool
            .execute(json!({"ref": r, "find": "send_mail"}))
            .await
            .unwrap();
        let matches = out["matches"].as_array().unwrap();
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0]["offset"], 1_900);
        assert!(matches[0]["text"].as_str().unwrap().contains("Send_Mail"));
        assert!(out.get("next_offset").is_none());

        // More matches than one answer shows: the next call takes up where this one stopped.
        let many = format!("x{}", " ".repeat(600)).repeat(MAX_MATCHES + 1);
        let r = write(dir.path(), "s", "many", &many).unwrap();
        let out = tool.execute(json!({"ref": r, "find": "x"})).await.unwrap();
        assert_eq!(out["matches"].as_array().map(Vec::len), Some(MAX_MATCHES));
        let next = out["next_offset"].as_u64().unwrap();
        let out = tool
            .execute(json!({"ref": r, "find": "x", "offset": next}))
            .await
            .unwrap();
        assert_eq!(out["matches"].as_array().map(Vec::len), Some(1));
    }

    #[tokio::test]
    async fn the_tool_pages_through_a_spill() {
        let dir = tempfile::tempdir().unwrap();
        let r = write(dir.path(), "s", "out", &"a".repeat(30)).unwrap();
        let tool = ToolOutputReadTool::new(dir.path().to_path_buf());
        let out = tool.execute(json!({"ref": r, "limit": 20})).await.unwrap();
        assert_eq!(out["next_offset"], 20);
        let out = tool
            .execute(json!({"ref": "spill:../../x", "limit": 20}))
            .await
            .unwrap();
        assert!(out.get("error").is_some());
    }

    #[tokio::test]
    async fn a_wrong_argument_name_is_answered_through_the_real_entry_point() {
        let dir = tempfile::tempdir().unwrap();
        let r = write(dir.path(), "s", "out", &"a".repeat(30)).unwrap();
        let tool = ToolOutputReadTool::new(dir.path().to_path_buf());

        // `reference` is not an argument, and `ref` is the only one missing.
        let err = hq_tool_api::registry::validate_and_execute(&tool, json!({"reference": r}))
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("did you mean `ref`"), "{err}");
        assert!(err.contains("tool_output_read(ref*: string"), "{err}");

        // The right call, with the number sent as text, still works.
        let out =
            hq_tool_api::registry::validate_and_execute(&tool, json!({"ref": r, "limit": "20"}))
                .await
                .unwrap();
        assert_eq!(out["next_offset"], 20);
    }
}
