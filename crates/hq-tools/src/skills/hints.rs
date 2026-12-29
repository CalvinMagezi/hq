//! Hint index, system prompt enrichment, and skill body truncation.

use std::path::{Path, PathBuf};

use crate::skill_model::hint_match::word_boundary_match;
use crate::skill_model::parse::*;

use super::rank::{self, Card};

/// Longest description a catalog line prints. The line rides every model call, so it carries
/// enough to choose by and `load_skill` carries the rest.
const CATALOG_DESCRIPTION_CHARS: usize = 110;
/// Skill bodies one message may pull in by itself.
const MAX_AUTO_SKILLS: usize = 2;
/// Skills named as fitting a message.
const MAX_SUGGESTED: usize = 3;

/// Lightweight in-memory index of skill metadata.
///
/// Built once at startup from the skills directory. Holds only names and
/// one-line descriptions — no skill content is ever loaded into the index.
/// Agents discover skills passively via the catalog block injected into
/// prompts and load full content on-demand with `load_skill`.
pub struct SkillHintIndex {
    pub(super) entries: Vec<SkillHintEntry>,
    skills_dir: PathBuf,
}

pub(super) struct SkillHintEntry {
    name: String,
    description: String,
    hints: Vec<String>,
    pub(super) auto_load: bool,
    pub(super) load_full: bool,
    next_skills: Vec<String>,
}

impl SkillHintIndex {
    /// Build the index by scanning the skills directory.
    ///
    /// Reads only frontmatter (name, description, hints) — no content loaded.
    /// Returns an empty index if the directory doesn't exist.
    pub fn build(skills_dir: &Path) -> Self {
        Self::build_with(skills_dir, |_| true)
    }

    /// Like [`SkillHintIndex::build`], for a chat that knows which computers are connected: a
    /// skill that names a computer (`requires.host`) is left out, catalog line and auto-load
    /// alike, while none it names is connected. It stays loadable by name with `load_skill`.
    /// `default` stands for any connected computer. A skill with no `requires.host` is always in.
    pub fn build_for_hosts(skills_dir: &Path, connected: &[String]) -> Self {
        Self::build_with(skills_dir, |host| {
            if host == "default" {
                !connected.is_empty()
            } else {
                connected.iter().any(|c| c == host)
            }
        })
    }

    fn build_with(skills_dir: &Path, host_is_in: impl Fn(&str) -> bool) -> Self {
        let metas = list_skills(skills_dir);
        let entries = metas
            .into_iter()
            .filter(|m| m.requires_host.as_deref().is_none_or(&host_is_in))
            .map(|m| SkillHintEntry {
                name: m.name,
                description: m.description,
                hints: m.hints,
                auto_load: m.auto_load,
                load_full: m.load_full,
                next_skills: m.next_skills,
            })
            .collect();

        Self {
            entries,
            skills_dir: skills_dir.to_path_buf(),
        }
    }

    /// Returns true if the index has any skills at all.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Names of catalog skills with a hint in `text`, which must already be lowercase.
    pub fn matching<'a>(&'a self, text: &'a str) -> impl Iterator<Item = &'a str> + 'a {
        self.entries
            .iter()
            .filter(move |e| e.hints.iter().any(|h| word_boundary_match(text, h)))
            .map(|e| e.name.as_str())
    }

    /// The names of the skills that fit `message`, best first.
    pub fn fitting(&self, message: &str) -> Vec<&str> {
        let cards: Vec<Card<'_>> = self.entries.iter().map(SkillHintEntry::card).collect();
        rank::rank(&cards, message)
            .into_iter()
            .map(|f| self.entries[f.index].name.as_str())
            .collect()
    }

    /// The line that goes with a message and names the skills that fit it, or None for a message
    /// none does. `in_play` are the skills already in front of the model.
    pub fn suggestion_line(
        &self,
        message: &str,
        in_play: &std::collections::HashSet<String>,
    ) -> Option<String> {
        let names: Vec<String> = self
            .fitting(message)
            .into_iter()
            .filter(|name| !in_play.contains(*name))
            .take(MAX_SUGGESTED)
            .map(|name| format!("`{name}`"))
            .collect();
        (!names.is_empty()).then(|| {
            format!(
                "Skills that may fit this message: {}. If one does, call `load_skill` with its \
                 name before you start.",
                names.join(", ")
            )
        })
    }

    /// The bodies of the `autoLoad` skills whose hints are in `instruction`, and their names.
    /// The longest hint found wins, since a phrase says more than a word, and at most
    /// [`MAX_AUTO_SKILLS`] are taken. `max_skill_tokens` caps their total size, at about four
    /// characters a token; `None` is no cap.
    pub fn matched_content(
        &self,
        instruction: &str,
        max_skill_tokens: Option<usize>,
    ) -> (String, Vec<String>) {
        let lower = instruction.to_lowercase();
        let mut matched: Vec<(usize, &SkillHintEntry)> = self
            .entries
            .iter()
            .filter(|e| e.auto_load)
            .filter_map(|e| {
                e.hints
                    .iter()
                    .filter(|h| word_boundary_match(&lower, h))
                    .map(|h| h.split_whitespace().count())
                    .max()
                    .map(|words| (words, e))
            })
            .collect();
        // Stable, so skills matched by equally long hints keep the catalog's order.
        matched.sort_by_key(|(words, _)| std::cmp::Reverse(*words));

        let max_chars = max_skill_tokens.map(|t| t * 4);
        let mut content = String::new();
        let mut names: Vec<String> = Vec::new();
        let mut used = 0;
        for (_, entry) in matched {
            if names.len() == MAX_AUTO_SKILLS {
                break;
            }
            let Some(body) = self.auto_body(entry) else {
                continue;
            };
            let over = max_chars.is_some_and(|max| used + body.len() > max);
            let body = match (over, entry.load_full) {
                (false, _) => body,
                // Over budget, a full skill falls back to its summary; a light one waits.
                (true, true) => match self.summary(&entry.name) {
                    Some(summary) => summary,
                    None => continue,
                },
                (true, false) => continue,
            };
            used += body.len();
            names.push(entry.name.clone());
            if !content.is_empty() {
                content.push_str("\n\n---\n\n");
            }
            content.push_str(&body);
            if !entry.next_skills.is_empty() {
                content.push_str(&format!(
                    "\n\n> **Next skills:** {}",
                    entry.next_skills.join(", ")
                ));
            }
        }
        if !content.is_empty() {
            content = format!(
                "# Matched Quality Rules\n\nThese skills are already loaded because this message \
                 matches them. Follow them.\n\n{content}"
            );
        }
        (content, names)
    }

    fn summary(&self, name: &str) -> Option<String> {
        crate::skill_model::shipped::read_skill_file(&self.skills_dir, name, "SUMMARY.md")
    }

    /// What auto-loading `entry` puts in front of the model: its SKILL.md when it asks for that,
    /// else its SUMMARY.md, else a trimmed SKILL.md (`hq skills validate` rejects that last shape;
    /// this keeps existing skills from matching and then vanishing).
    fn auto_body(&self, entry: &SkillHintEntry) -> Option<String> {
        if entry.load_full {
            return parse_skill(&self.skills_dir, &entry.name).map(|s| s.content);
        }
        self.summary(&entry.name).or_else(|| {
            tracing::warn!(
                skill = %entry.name,
                "autoLoad skill has no SUMMARY.md; falling back to a \
                 truncated SKILL.md — add a SUMMARY.md or set loadFull"
            );
            parse_skill(&self.skills_dir, &entry.name)
                .map(|s| truncate_skill_body(&s.content, SUMMARY_FALLBACK_CHARS))
        })
    }

    /// The skill catalog for the system prompt: one short line per skill. Hints are left out:
    /// they are matched here, not read by the model, and their length grows without bound.
    pub fn catalog_block(&self) -> String {
        if self.entries.is_empty() {
            return String::new();
        }

        let mut out = String::from("# Available HQ Skills\n\n");
        out.push_str(
            "When a skill below fits the task, call `load_skill` with its name before you start, \
             and follow it. If a loaded skill turns out wrong or incomplete, fix it with \
             `skill_manage` before you finish.\n\n",
        );

        // The catalog line is the frontmatter description; SUMMARY.md only feeds autoLoad injection.
        for entry in &self.entries {
            push_catalog_line(&mut out, entry);
        }

        out
    }

    /// The catalog lines of the skills this index has and `base` lacks, or None when there are
    /// none. A skill that needs a computer is in the index only while one is connected, so
    /// putting its line in the system prompt changed the cached prefix whenever a computer came
    /// or went; callers build the prompt from the host-free index and send these lines in the
    /// per-turn note instead.
    pub fn catalog_lines_beyond(&self, base: &SkillHintIndex) -> Option<String> {
        let extra: Vec<&SkillHintEntry> = self
            .entries
            .iter()
            .filter(|e| !base.entries.iter().any(|b| b.name == e.name))
            .collect();
        if extra.is_empty() {
            return None;
        }
        let mut out = String::from(
            "More skills, because a computer is connected now (`load_skill` with the name):\n",
        );
        for entry in extra {
            push_catalog_line(&mut out, entry);
        }
        Some(out)
    }
}

fn push_catalog_line(out: &mut String, entry: &SkillHintEntry) {
    out.push_str(&format!(
        "- {}: {}\n",
        entry.name,
        short_description(&entry.description)
    ));
}

/// The first sentence of `description`, cut at a word when that is still too long.
pub(super) fn short_description(description: &str) -> String {
    let line = description.split_whitespace().collect::<Vec<_>>().join(" ");
    let first = match line.find(". ") {
        Some(end) => &line[..end],
        None => line.trim_end_matches('.'),
    };
    if first.chars().count() <= CATALOG_DESCRIPTION_CHARS {
        return first.to_string();
    }
    let clipped: String = first.chars().take(CATALOG_DESCRIPTION_CHARS).collect();
    let cut = clipped.rfind(' ').unwrap_or(clipped.len());
    format!("{}…", clipped[..cut].trim_end_matches([',', ';', ':']))
}

impl SkillHintEntry {
    fn card(&self) -> Card<'_> {
        Card {
            name: &self.name,
            description: &self.description,
            hints: &self.hints,
        }
    }
}

/// Enrich a base system prompt with the skill catalog and optional tool catalog.
///
/// This is the single function all entry points should call. Injects:
/// 1. Tool catalog (if provided)
/// 2. Skill catalog (one-line per skill)
/// 3. Auto-loaded skills that match the instruction (full SKILL.md or SUMMARY.md)
///
/// `tool_catalog` is an optional pre-built tool catalog block from
/// `ToolRegistry::catalog_block()`. Pass `None` if no tool registry is available.
///
/// `max_skill_tokens` caps the total tokens spent on auto-loaded skill content.
/// Pass `None` for unlimited. Estimated at ~4 chars per token. A session that knows the message
/// only later passes "" here and sends [`SkillHintIndex::matched_content`] with the message, so
/// the system prompt stays the same from one message to the next.
///
/// Returns the enriched prompt and the names of the skills that were actually
/// auto-loaded, so the caller can record them. Without that second value the
/// `skill_invocations` table only ever saw explicit `load_skill` calls, which
/// is why auto-load usage was unmeasurable.
pub fn enrich_system_prompt(
    index: &SkillHintIndex,
    base_prompt: &str,
    instruction: &str,
    tool_catalog: Option<&str>,
    max_skill_tokens: Option<usize>,
) -> (String, Vec<String>) {
    let skill_catalog = index.catalog_block();
    let tool_cat = tool_catalog.unwrap_or("");
    let (auto_loaded_content, loaded_names) = index.matched_content(instruction, max_skill_tokens);

    if skill_catalog.is_empty() && tool_cat.is_empty() && auto_loaded_content.is_empty() {
        return (base_prompt.to_string(), loaded_names);
    }

    let mut result = String::with_capacity(
        base_prompt.len() + skill_catalog.len() + tool_cat.len() + auto_loaded_content.len() + 128,
    );
    result.push_str(base_prompt);

    if !tool_cat.is_empty() {
        result.push_str("\n\n");
        result.push_str(tool_cat);
    }

    if !skill_catalog.is_empty() {
        result.push_str("\n\n");
        result.push_str(&skill_catalog);
    }

    if !auto_loaded_content.is_empty() {
        result.push_str("\n\n");
        result.push_str(&auto_loaded_content);
    }

    (result, loaded_names)
}

/// Trim a SKILL.md body to roughly `max_chars`, cutting on a line boundary.
/// Used only as the fallback when an autoLoad skill has no SUMMARY.md.
fn truncate_skill_body(body: &str, max_chars: usize) -> String {
    if body.len() <= max_chars {
        return body.to_string();
    }
    let clipped = &body[..body.floor_char_boundary(max_chars)];
    let cut = clipped.rfind('\n').unwrap_or(clipped.len());
    format!(
        "{}\n\n_(truncated — see the full SKILL.md)_",
        &clipped[..cut]
    )
}
