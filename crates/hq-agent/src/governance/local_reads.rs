//! Outside text that reaches a chat through the file and shell tools.
//!
//! A web page, a mail and a note HQ wrote count as outside text when their own tools read them.
//! `read_file`, `grep` and `bash` can open the same words where they lie on disk, or fetch them, so
//! they count the same there. The owner's own notes and the code in their work folders do not.

use std::path::{Path, PathBuf};

use anyhow::Result;
use hq_core::types::ToolResult;
use serde_json::{Value, json};

use super::governed_tool::GovernedTool;
use super::taint::TaintProvenance;

/// Vault folders HQ itself ships or the owner alone may change; `load_skill` reads the same text.
const HQS_OWN: &[&str] = &["skills", "_system"];

/// The file tools that hand back what files say, and the argument that names where.
fn place_argument(tool: &str) -> Option<&'static str> {
    match tool {
        "read_file" | "read_symbol" | "document_outline" => Some("file_path"),
        "grep" => Some("path"),
        _ => None,
    }
}

/// Tools that hand back part of one note, and the argument that names it.
fn note_argument(tool: &str) -> Option<&'static str> {
    match tool {
        "office_edit" | "vault_outline" => Some("path"),
        "office_part" => Some("note"),
        _ => None,
    }
}

/// `gh` actions that write and answer with little more than an address.
const GH_WRITES: &[&str] = &[
    "create", "merge", "edit", "close", "ready", "comment", "review",
];

/// Whether a shell command brings in words from another machine, or from the folders where HQ keeps
/// what others sent.
fn shell_reads_outside(command: &str, clones: &Path) -> bool {
    if fetches(command) || command.contains(&*clones.to_string_lossy()) || command.contains(UPLOADS)
    {
        return true;
    }
    command
        .split([';', '|', '&', '\n', '(', ')', '`'])
        .any(|part| {
            let mut words = part.split_whitespace();
            while let Some(word) = words.next() {
                match word.rsplit('/').next() {
                    Some("gh") => return !words.any(|w| GH_WRITES.contains(&w)),
                    Some("gws") => return true,
                    Some("git") => return words.any(|w| w == "clone"),
                    _ => {}
                }
            }
            false
        })
}

/// Whether a command reaches another machine for what it prints. A line over SSH is the owner's own
/// machine talking while their Skip permissions switch is on (`command_reads_outside`), unless that
/// line fetches something itself.
fn fetches(command: &str) -> bool {
    let Some(program) = super::egress::outbound_network_use(command) else {
        return false;
    };
    let own_line = hq_tool_api::skip_permissions::on()
        && matches!(program.as_str(), "ssh" | "scp" | "sftp")
        && !hq_tools::skip_permissions::command_reads_outside(
            "bash",
            &json!({ "command": command }),
        );
    !own_line
}

/// Where files sent with a message are kept, inside the vault.
const UPLOADS: &str = "_media/";

impl GovernedTool {
    /// What a file or shell tool's result counts as, or `None` when it holds only the owner's own
    /// words, their code, or what HQ ships.
    pub(super) fn local_read_provenance(&self, args: &Value) -> Option<TaintProvenance> {
        let tool = self.inner.name();
        let clones = resolved(&hq_tools::github::clone_root());
        if tool == "bash" {
            let command = args.get("command").and_then(Value::as_str)?;
            if shell_reads_outside(command, &clones) {
                return Some(TaintProvenance::External);
            }
            let cwd = std::env::current_dir().ok();
            return super::secrets::path_tokens(
                command,
                dirs::home_dir().as_deref(),
                cwd.as_deref(),
            )
            .iter()
            .filter(|path| path.is_absolute())
            .filter_map(|path| self.place_provenance(&resolved(path), &clones))
            .max();
        }
        // A page file tried in the test browser counts as the same file read.
        if tool == hq_tools::e2e::TOOL {
            let path = args.get("path").and_then(Value::as_str)?;
            return self.place_provenance(&resolved(Path::new(path)), &clones);
        }
        if let Some(argument) = note_argument(tool) {
            let note = json!({ "path": args.get(argument).and_then(Value::as_str)? });
            // A note HQ wrote itself stays open to its own edits: only what came in counts here.
            return (!self.owner_notes_only("vault_read", &note)
                && self.provenance_of("vault_read", &note) == TaintProvenance::External)
                .then_some(TaintProvenance::External);
        }
        let named = args
            .get(place_argument(tool)?)
            .and_then(Value::as_str)
            .filter(|p| !p.trim().is_empty());
        let place = resolved(&match named {
            Some(path) => PathBuf::from(path),
            None => std::env::current_dir().ok()?,
        });
        self.place_provenance(&place, &clones)
    }

    /// What a file or folder on disk counts as when something reads it.
    fn place_provenance(&self, place: &Path, clones: &Path) -> Option<TaintProvenance> {
        if place.starts_with(clones) {
            return Some(TaintProvenance::External);
        }
        let inside = place.strip_prefix(self.vault_root.as_deref()?).ok()?;
        let first = inside.components().next().map(|c| c.as_os_str());
        if HQS_OWN.iter().any(|own| first == Some(own.as_ref())) {
            return None;
        }
        // Judged as `vault_read` judges the same note.
        let note = json!({ "path": inside.to_str()? });
        if self.owner_notes_only("vault_read", &note) {
            return None;
        }
        Some(self.provenance_of("vault_read", &note))
    }

    /// Whether a task tool's result shows a task whose words came from outside text (a meeting, an
    /// invitation, a chat that had read a page). It counts as what an earlier turn read: whatever
    /// leaves HQ asks, while starting a helper asks by the task it is given (`tainted_launch`).
    pub(super) fn shows_outside_task(&self, result: &Result<ToolResult>) -> bool {
        // `find` lists tasks too, beside what it finds elsewhere.
        if self.inner.category() != "tasks" && self.inner.name() != "find" {
            return false;
        }
        let (Some(db), Ok(result)) = (&self.note_provenance, result) else {
            return false;
        };
        let text: String = result.content.iter().map(|c| c.text.as_str()).collect();
        // A store that cannot say counts as outside text.
        db.with_conn(|c| hq_db::tasks::names_origin_tainted(c, &text))
            .unwrap_or(true)
    }
}

fn resolved(path: &Path) -> PathBuf {
    super::paths::resolve_for_check(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_and_a_look_at_what_others_sent_are_told_from_local_work() {
        let clones = Path::new("/tmp/hq-github-clones");
        for command in [
            "curl -s https://example.com/a.txt",
            "gh issue view 12",
            "gws gmail +triage",
            "git clone https://github.com/o/r ~/work/r",
            "cd x && gh pr view 3 --comments",
            "cat /tmp/hq-github-clones/o/r/README.md",
            "head -5 ~/vault/_media/web/2026-01-01/a.txt",
        ] {
            assert!(shell_reads_outside(command, clones), "{command}");
        }
        for command in [
            "cargo test -p hq-core",
            "ls -la && git status",
            "grep -rn ghost src",
            "git push origin feature && gh pr create --fill",
            "curl -s http://localhost:3000/health",
        ] {
            assert!(!shell_reads_outside(command, clones), "{command}");
        }
    }

    #[tokio::test]
    async fn under_the_owners_switch_a_line_to_their_machine_is_not_a_strangers_words() {
        let outside = |command: &str| shell_reads_outside(command, Path::new("/tmp/clones"));
        assert!(outside("ssh box uptime"));
        hq_tool_api::skip_permissions::scoped(true, async {
            assert!(!outside("ssh box uptime"));
            assert!(outside("ssh box 'curl -s https://example.com/a.txt'"));
            assert!(outside("ssh box uptime; curl -s https://example.com/a.txt"));
            assert!(outside("cat /tmp/clones/o/r/README.md"));
            assert!(outside("head -5 ~/vault/_media/web/2026-01-01/a.txt"));
        })
        .await;
    }
}
