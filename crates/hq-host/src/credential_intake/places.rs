//! Which files a login or key is looked for in.
//!
//! Ordinary files under the owner's home. Hidden places and `Library` hold what programs use
//! themselves (`.env`, `.ssh`, `.aws`, an agent's own sign-in), so they are refused, except for the
//! folders coding agents keep their memory and guides in: an agent writes a password down there, and
//! nothing signs in from there.

use std::path::Path;

use super::err;
use crate::proto::ErrorBody;

/// Where coding agents keep what they remember and are told, from their hidden folder down. A star is
/// one folder of any name, two are everything below. Only markdown is read there. An agent's sign-ins,
/// settings and transcripts stand beside these and must never match.
const AGENT_NOTES: &[&str] = &[
    ".agents/skills/**",
    ".claude/CLAUDE.md",
    ".claude/agent-memory/**",
    ".claude/agent-memory-local/**",
    ".claude/agents/**",
    ".claude/commands/**",
    ".claude/plans/**",
    ".claude/projects/*/memory/**",
    ".claude/rules/**",
    ".claude/skills/**",
    ".codex/AGENTS.md",
    ".codex/memories/**",
    ".codex/prompts/**",
    ".codex/skills/**",
    ".config/opencode/AGENTS.md",
    ".gemini/GEMINI.md",
];

/// Files a value may be taken out of: notes a person or an agent reads. A program may stop working
/// when a value goes from its settings, so any other file is only reported.
const NOTES: &[&str] = &["md", "markdown", "txt"];

fn has_ending(name: &str, endings: &[&str]) -> bool {
    Path::new(name)
        .extension()
        .is_some_and(|e| endings.iter().any(|known| e.eq_ignore_ascii_case(known)))
}

/// Whether the file is a note, by its name.
pub(super) fn is_note(path: &Path) -> bool {
    has_ending(&path.to_string_lossy(), NOTES)
}

fn matches(pattern: &str, parts: &[String]) -> bool {
    let mut parts = parts.iter();
    for step in pattern.split('/') {
        match (step, parts.next()) {
            ("**", Some(_)) => return true,
            ("*", Some(_)) => {}
            (step, Some(part)) if step == part => {}
            _ => return false,
        }
    }
    parts.next().is_none()
}

/// Whether agents' notes may stand in the folder `inside`, a path from the home folder with something
/// hidden in it. `None` when nothing in it is hidden.
pub(super) fn leads_to_agent_notes(inside: &Path) -> Option<bool> {
    let parts = names(inside);
    let hidden = &parts[parts.iter().position(|p| p.starts_with('.'))?..];
    let leads = |pattern: &str| {
        let mut steps = pattern.split('/');
        for part in hidden {
            match steps.next() {
                Some("**") => return true,
                Some("*") => {}
                Some(step) if step == part => {}
                _ => return false,
            }
        }
        steps.next().is_some()
    };
    let deeper_hidden = hidden[1..].iter().any(|p| p.starts_with('.'));
    Some(!deeper_hidden && AGENT_NOTES.iter().any(|p| leads(p)))
}

fn names(inside: &Path) -> Vec<String> {
    inside
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect()
}

/// `hidden` starts at the first hidden folder of a path.
fn is_agent_note(hidden: &[String]) -> bool {
    hidden[1..].iter().all(|p| !p.starts_with('.'))
        && hidden.last().is_some_and(|name| has_ending(name, &["md"]))
        && AGENT_NOTES.iter().any(|p| matches(p, hidden))
}

/// Whether the real place `path` is one files are read from.
pub(super) fn allowed(home: &Path, path: &Path) -> Result<(), ErrorBody> {
    let elsewhere = || err("not_here", "only files in the owner's home folder are read");
    let home = home.canonicalize().map_err(|_| elsewhere())?;
    let inside = path.strip_prefix(&home).map_err(|_| elsewhere())?;
    let parts = names(inside);
    // A Mac's disk reads `library` as `Library`.
    let library = parts
        .first()
        .is_some_and(|p| p.eq_ignore_ascii_case("Library"));
    let hidden = parts.iter().position(|p| p.starts_with('.'));
    if library || hidden.is_some_and(|at| !is_agent_note(&parts[at..])) {
        return Err(err(
            "not_here",
            "hidden places and Library hold what programs use themselves, so nothing is moved from there. The exception is markdown in the folders coding agents keep their memory, rules and skills in",
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_notes_are_read_and_nothing_beside_them() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let ok = |path: &str| allowed(&home, &home.join(path)).is_ok();
        for path in [
            "notes.md",
            "Documents/keys.json",
            ".claude/CLAUDE.md",
            ".claude/projects/-home-alice-app/memory/MEMORY.md",
            ".claude/projects/-home-alice-app/memory/topics/staging.md",
            ".claude/agents/tester.md",
            "code/app/.claude/agent-memory/tester/MEMORY.md",
            ".codex/memories/staging.MD",
            ".codex/AGENTS.md",
            ".agents/skills/deploy/SKILL.md",
            ".gemini/GEMINI.md",
            ".config/opencode/AGENTS.md",
        ] {
            assert!(ok(path), "{path}");
        }
        for path in [
            ".env",
            ".ssh/notes.md",
            ".aws/credentials",
            ".config/gh/hosts.yml",
            ".config/notes.md",
            ".claude.json",
            ".claude/.credentials.json",
            ".claude/settings.json",
            ".claude/notes.md",
            ".claude/memory",
            ".claude/projects/-home-alice-app/session.jsonl",
            ".claude/projects/-home-alice-app/session.md",
            ".claude/projects/memory/MEMORY.md",
            ".claude/projects/-home-alice-app/memory/keys.json",
            ".claude/projects/-home-alice-app/memory/.env.md",
            ".claude/projects/-home-alice-app/memory/.git/notes.md",
            ".claude/skills/deploy/.env",
            ".claude/skills/deploy/run.sh",
            ".codex/auth.json",
            ".codex/sessions/2026/log.md",
            ".codex/memories",
            ".gemini/oauth_creds.json",
            ".keys/.claude/CLAUDE.md",
            ".vault/Notebooks/notes.md",
            "Library/.claude/CLAUDE.md",
        ] {
            assert!(!ok(path), "{path}");
        }
    }

    #[test]
    fn a_scan_enters_only_hidden_folders_that_lead_to_agents_notes() {
        for (path, enters) in [
            ("Documents/work", None),
            (".claude", Some(true)),
            (".claude/projects", Some(true)),
            (".claude/projects/-app", Some(true)),
            (".claude/projects/-app/memory", Some(true)),
            (".claude/projects/-app/memory/topics", Some(true)),
            (".claude/projects/-app/subagents", Some(false)),
            (".claude/shell-snapshots", Some(false)),
            (".claude/skills/x/.git", Some(false)),
            (".config", Some(true)),
            (".config/opencode", Some(true)),
            (".config/chromium", Some(false)),
            ("code/app/.git", Some(false)),
            ("code/app/.claude/rules", Some(true)),
        ] {
            assert_eq!(leads_to_agent_notes(Path::new(path)), enters, "{path}");
        }
    }

    #[test]
    fn a_value_goes_only_out_of_a_note() {
        for (path, note) in [
            ("a.md", true),
            ("a.TXT", true),
            ("a.markdown", true),
            ("a.json", false),
            ("a.yaml", false),
            ("a.env", false),
            ("md", false),
        ] {
            assert_eq!(is_note(Path::new(path)), note, "{path}");
        }
    }
}
