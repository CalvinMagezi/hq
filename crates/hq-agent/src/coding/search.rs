//! File finding, content search, and directory listing.

use anyhow::Result;
use async_trait::async_trait;
use hq_core::types::ToolResult;
use serde_json::{Value, json};
use tracing::{debug, warn};

use crate::tools::AgentTool;

use super::{FIND_FILE_LIMIT, MAX_OUTPUT_BYTES, text_result, truncate_output};
use std::path::Path;
use std::time::Duration;

const GREP_TIMEOUT: Duration = Duration::from_secs(30);

/// Glob-based file finder.
pub struct FindTool;

#[async_trait]
impl AgentTool for FindTool {
    fn name(&self) -> &str {
        "find_files"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Matches paths and filenames by glob. Use grep when you are looking for what is inside a file. Scope to a subdirectory when you know one.",
        )
    }

    fn description(&self) -> &str {
        concat!(
            "Finds files matching a glob pattern. Returns up to 200 results sorted by modification time.\n\n",
            "Examples: \"**/*.rs\", \"src/**/*.ts\", \"crates/*/Cargo.toml\"\n",
            "Use path parameter to scope the search to a subdirectory.\n\n",
            "Prefer this over bash find or ls for file discovery.",
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["pattern"],
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Glob pattern (e.g., \"**/*.rs\", \"src/**/*.ts\")"
                },
                "path": {
                    "type": "string",
                    "description": "Directory to search in (defaults to current directory)"
                }
            }
        })
    }

    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        let pattern = args
            .get("pattern")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter: pattern"))?;
        let base_path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");

        debug!(pattern = %pattern, path = %base_path, "finding files");

        // Build full glob pattern
        let full_pattern = if pattern.starts_with('/') {
            pattern.to_string()
        } else {
            format!("{}/{}", base_path, pattern)
        };

        // Run glob in a blocking task since it does filesystem I/O
        let results = tokio::task::spawn_blocking(move || -> Result<Vec<String>> {
            let mut files = Vec::new();
            for entry in glob::glob(&full_pattern)? {
                match entry {
                    Ok(path) => {
                        files.push(path.display().to_string());
                        if files.len() >= FIND_FILE_LIMIT {
                            break;
                        }
                    }
                    Err(e) => {
                        warn!(error = %e, "glob entry error");
                    }
                }
            }
            files.sort();
            Ok(files)
        })
        .await??;

        if results.is_empty() {
            Ok(text_result("No files found matching the pattern."))
        } else {
            let truncated = if results.len() >= FIND_FILE_LIMIT {
                format!("\n\n(results limited to {} files)", FIND_FILE_LIMIT)
            } else {
                String::new()
            };
            Ok(text_result(format!(
                "{} file(s) found:\n{}{}",
                results.len(),
                results.join("\n"),
                truncated
            )))
        }
    }
}

// ─── GrepTool ───────────────────────────────────────────────────

/// Search file contents using ripgrep (`rg`).
pub struct GrepTool;

#[async_trait]
impl AgentTool for GrepTool {
    fn name(&self) -> &str {
        "grep"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn behavioral_prompt(&self) -> Option<&str> {
        Some(
            "Search content, not filenames — use find_files for names. Anchor with word boundaries or a path filter before widening; an unanchored search across the repo returns thousands of lines you then pay to read.",
        )
    }

    fn description(&self) -> &str {
        concat!(
            "Searches file contents using ripgrep, or an equivalent built-in search where ripgrep is not \
             installed. Supports full regex syntax.\n\n",
            "Parameters:\n",
            "- pattern: regex to match (e.g., \"fn handle_\\\\w+\", \"class.*implements\")\n",
            "- path: directory to search (default: current)\n",
            "- file_type: filter by ripgrep type name (\"rust\", \"ts\", \"py\", \"dart\", etc.)\n",
            "- context: lines of context before/after each match\n",
            "- case_insensitive: true for case-insensitive search\n\n",
            "Prefer this over bash grep or rg for content search. Times out after 30 seconds.",
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["pattern"],
            "properties": {
                "pattern": {
                    "type": "string",
                    "description": "Regex pattern to search for"
                },
                "path": {
                    "type": "string",
                    "description": "File or directory to search in (defaults to current directory)"
                },
                "file_type": {
                    "type": "string",
                    "description": "File type filter (e.g., \"rs\", \"ts\", \"py\")"
                },
                "context": {
                    "type": "integer",
                    "description": "Number of context lines to show around matches"
                },
                "case_insensitive": {
                    "type": "boolean",
                    "description": "Case insensitive search (default: false)"
                }
            }
        })
    }

    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        let pattern = args
            .get("pattern")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter: pattern"))?;
        let path = args.get("path").and_then(|v| v.as_str()).unwrap_or(".");
        let file_type = args.get("file_type").and_then(|v| v.as_str());
        let context = args.get("context").and_then(|v| v.as_u64());
        let case_insensitive = args
            .get("case_insensitive")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);

        debug!(pattern = %pattern, path = %path, "running grep");

        let mut cmd = tokio::process::Command::new("rg");
        // `--null` ends each file name, so the name can be read back and checked below.
        cmd.args(["--no-config", "--no-heading", "--line-number"])
            .args(["--color=never", "--null"]);

        if case_insensitive {
            cmd.arg("-i");
        }
        if let Some(ft) = file_type {
            cmd.arg(format!("--type={ft}"));
        }
        if let Some(ctx) = context {
            cmd.arg(format!("--context={ctx}"));
        }
        // After `--` nothing is an option. A pattern such as `--pre=<program>` would otherwise
        // start that program on every file, from a tool that asks nobody because it only reads.
        cmd.arg("--").arg(pattern).arg(path);

        let result = tokio::time::timeout(GREP_TIMEOUT, run_limited(cmd)).await;

        match result {
            Ok(Ok(found)) => Ok(text_result(found)),
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                let search = super::search_fallback::Search {
                    pattern: pattern.to_string(),
                    path: std::path::PathBuf::from(path),
                    file_type: file_type.map(str::to_string),
                    context: context.map_or(0, |c| usize::try_from(c).unwrap_or(usize::MAX)),
                    case_insensitive,
                    max_output: MAX_OUTPUT_BYTES,
                    deadline: std::time::Instant::now() + GREP_TIMEOUT,
                };
                Ok(text_result(search_without_rg(search).await))
            }
            Ok(Err(e)) => Ok(text_result(format!("Error running ripgrep: {e}"))),
            Err(_) => Ok(text_result("Grep timed out after 30 seconds.")),
        }
    }
}

/// The most a search keeps in memory. `rg` can print gigabytes, and only the start is ever shown.
const MAX_SEARCH_READ: u64 = 4 * 1024 * 1024;

/// Runs `rg` and returns what the model sees: its matches without the ones in key and secret files
/// ([`shown_matches`]), or why it failed. `rg` is ended when the search is dropped or has printed
/// more than [`MAX_SEARCH_READ`].
async fn run_limited(mut cmd: tokio::process::Command) -> std::io::Result<String> {
    use std::process::Stdio;
    use tokio::io::AsyncReadExt;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let stdout = child.stdout.take().map(|s| s.take(MAX_SEARCH_READ));
    let stderr = child.stderr.take().map(|s| s.take(MAX_SEARCH_READ));
    let read_out = async {
        if let Some(mut s) = stdout {
            s.read_to_end(&mut out).await?;
        }
        std::io::Result::Ok(())
    };
    let read_err = async {
        if let Some(mut s) = stderr {
            s.read_to_end(&mut err).await?;
        }
        std::io::Result::Ok(())
    };
    // Both pipes are dropped at their end or their limit, so `rg` never blocks on a full one.
    tokio::try_join!(read_out, read_err)?;
    child.kill().await.ok();
    let printed = String::from_utf8_lossy(&out).into_owned();
    let failed = String::from_utf8_lossy(&err).trim().to_string();
    if printed.is_empty() && !failed.is_empty() {
        return Ok(truncate_output(
            &format!("Search failed: {failed}"),
            MAX_OUTPUT_BYTES,
        ));
    }
    let (shown, withheld) =
        tokio::task::spawn_blocking(move || shown_matches(&printed, &is_secret_file))
            .await
            .map_err(std::io::Error::other)?;
    let mut text = if shown.is_empty() {
        "No matches found.".to_string()
    } else {
        truncate_output(&shown, MAX_OUTPUT_BYTES)
    };
    if withheld > 0 {
        text.push_str(&format!("\n{}", withheld_note(withheld)));
    }
    Ok(text)
}

/// Whether a search over a folder leaves this file out: HQ's keys, sign-ins and `.env` files. A
/// call that names such a file is judged on its own by the gate, which can put it to the owner.
pub(super) fn is_secret_file(path: &Path) -> bool {
    crate::governance::classify_path(path).is_some()
}

pub(super) fn withheld_note(files: usize) -> String {
    format!(
        "{files} file(s) with a match were left out because they hold keys or secrets. \
         To look in one, name that file."
    )
}

/// `rg --null` output as `path:line:text`, without the files `secret` names, and how many of those
/// there were. A search of one file prints no names and comes back as it is.
fn shown_matches(printed: &str, secret: &dyn Fn(&Path) -> bool) -> (String, usize) {
    let mut out = String::with_capacity(printed.len());
    let mut judged: std::collections::HashMap<&str, bool> = std::collections::HashMap::new();
    for line in printed.lines() {
        let Some((path, rest)) = line.split_once('\0') else {
            out.push_str(line);
            out.push('\n');
            continue;
        };
        if *judged
            .entry(path)
            .or_insert_with(|| secret(Path::new(path)))
        {
            continue;
        }
        // `12:text` is a match and `12-text` is context: the same mark goes after the name.
        let mark = rest
            .chars()
            .find(|c| !c.is_ascii_digit())
            .filter(|c| *c == '-')
            .unwrap_or(':');
        out.push_str(&format!("{path}{mark}{rest}\n"));
    }
    let withheld = judged.values().filter(|secret| **secret).count();
    if withheld > 0 && out.lines().all(|l| l == "--") {
        out.clear();
    }
    (out, withheld)
}

/// The same search in plain Rust when `rg` is not installed, as on a phone.
async fn search_without_rg(search: super::search_fallback::Search) -> String {
    let joined = tokio::task::spawn_blocking(move || super::search_fallback::search(&search)).await;
    let found = match joined {
        Ok(Ok(found)) => found,
        Ok(Err(e)) => return format!("Search failed: {e:#}"),
        Err(e) => return format!("Search failed: {e}"),
    };
    let mut text = if found.matches.is_empty() {
        "No matches found.".to_string()
    } else {
        truncate_output(&found.matches, MAX_OUTPUT_BYTES)
    };
    // After truncation, so a note about how far the search got is never the part cut off.
    for note in found.notes {
        text.push_str(&format!("\n{note}"));
    }
    text
}

// ─── LsTool ─────────────────────────────────────────────────────

/// List directory contents with file sizes.
pub struct LsTool;

#[async_trait]
impl AgentTool for LsTool {
    fn name(&self) -> &str {
        "list_dir"
    }

    fn is_read_only(&self) -> bool {
        true
    }

    fn description(&self) -> &str {
        "Lists directory contents with human-readable file sizes. \
         Use find_files with a glob pattern for recursive searches."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["path"],
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Absolute path to the directory to list"
                }
            }
        })
    }

    async fn execute(&self, _id: &str, args: Value) -> Result<ToolResult> {
        let dir_path = args
            .get("path")
            .and_then(|v| v.as_str())
            .ok_or_else(|| anyhow::anyhow!("missing required parameter: path"))?;

        debug!(path = %dir_path, "listing directory");

        let path = Path::new(dir_path);
        if !path.exists() {
            return Ok(text_result(format!("Directory not found: {}", dir_path)));
        }
        if !path.is_dir() {
            return Ok(text_result(format!("Not a directory: {}", dir_path)));
        }

        let path_owned = path.to_path_buf();
        let entries = tokio::task::spawn_blocking(move || -> Result<Vec<String>> {
            let mut items = Vec::new();
            for entry in std::fs::read_dir(&path_owned)? {
                let entry = entry?;
                let metadata = entry.metadata()?;
                let name = entry.file_name().to_string_lossy().to_string();

                if metadata.is_dir() {
                    items.push(format!("  {}/ (dir)", name));
                } else {
                    let size = metadata.len();
                    let size_str = format_size(size);
                    items.push(format!("  {} ({})", name, size_str));
                }
            }
            items.sort();
            Ok(items)
        })
        .await??;

        if entries.is_empty() {
            Ok(text_result(format!("{} (empty directory)", dir_path)))
        } else {
            Ok(text_result(format!(
                "{}:\n{}",
                dir_path,
                entries.join("\n")
            )))
        }
    }
}

fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // DontAsk mode admits only read-only tools, so a search tool that forgets the flag is
    // refused there.
    #[test]
    fn the_search_tools_are_read_only() {
        let tools: [&dyn AgentTool; 3] = [&FindTool, &GrepTool, &LsTool];
        for tool in tools {
            assert!(tool.is_read_only(), "{} is not read-only", tool.name());
        }
    }
    async fn grep(args: Value) -> String {
        let result = GrepTool.execute("t", args).await.unwrap();
        match &result.content[0] {
            hq_core::types::ToolResultContent::Text { text } => text.clone(),
            other => panic!("not text: {other:?}"),
        }
    }

    /// A pattern is only ever a pattern: `--pre` would run a program on every file searched.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_pattern_that_looks_like_an_option_starts_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let ran = dir.path().join("ran");
        std::fs::write(
            dir.path().join("notes.txt"),
            format!("touch {}\n--pre=sh is an option of rg\n", ran.display()),
        )
        .unwrap();
        let found = grep(json!({"pattern": "--pre=sh", "path": dir.path()})).await;
        assert!(found.contains("is an option of rg"), "{found}");
        assert!(!ran.exists(), "the search ran a program");
        let dash_path = grep(json!({"pattern": "x", "path": "--pre=sh"})).await;
        assert!(!dash_path.contains("is an option"), "{dash_path}");
    }

    #[tokio::test]
    async fn a_folder_search_leaves_key_files_out_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("prod.env"), "API=needle-in-env\n").unwrap();
        std::fs::write(dir.path().join("id_ed25519"), "needle-in-key\n").unwrap();
        std::fs::write(dir.path().join("readme.txt"), "a\nneedle in text\nb\n").unwrap();
        let found = grep(json!({"pattern": "needle", "path": dir.path(), "context": 1})).await;
        assert!(found.contains("readme.txt:2:needle in text"), "{found}");
        assert!(found.contains("readme.txt-1-a"), "{found}");
        assert!(
            !found.contains("needle-in-env") && !found.contains("needle-in-key"),
            "{found}"
        );
        assert!(found.contains("2 file(s) with a match"), "{found}");
        let only_secret = grep(json!({"pattern": "needle-in", "path": dir.path()})).await;
        assert!(
            only_secret.starts_with("No matches found."),
            "{only_secret}"
        );
    }

    #[tokio::test]
    async fn a_broken_pattern_says_so_instead_of_no_matches() {
        let dir = tempfile::tempdir().unwrap();
        let found = grep(json!({"pattern": "(", "path": dir.path()})).await;
        assert!(found.starts_with("Search failed"), "{found}");
    }
}
