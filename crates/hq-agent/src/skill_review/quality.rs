//! What keeps the library worth loading: hints another request could match, and one skill per
//! subject.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{Result, bail};
use hq_tools::skill_model::parse::{list_skills, parse_skill};
use hq_tools::skill_model::validate::hint_problem;

/// Every hint is printed in the skill's catalog line, on every turn.
pub(super) const MAX_SKILL_HINTS: usize = 8;
const MAX_HINT_WORDS: usize = 4;
const MAX_HINT_CHARS: usize = 40;
/// Words that tie a phrase to the one conversation it came from.
const ONE_OFF: &[&str] = &["this", "that", "these", "those", "it", "here's", "heres"];
/// Share of words two skills have in common before a shared name word makes them one subject.
const SAME_SUBJECT: f64 = 0.6;
const FILLER: &[&str] = &[
    "use", "when", "the", "and", "for", "with", "from", "before", "its",
];

fn is_reusable(hint: &str) -> bool {
    let words: Vec<&str> = hint.split_whitespace().collect();
    words.len() <= MAX_HINT_WORDS
        && hint.len() <= MAX_HINT_CHARS
        && !words.iter().any(|w| ONE_OFF.contains(w))
        && hint_problem(hint).is_none()
}

/// The hints in `wanted` worth keeping, lowercased, at most `room` of them.
pub(super) fn reusable(wanted: &[String], room: usize) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    for hint in wanted.iter().map(|h| h.trim().to_lowercase()) {
        if kept.len() < room && is_reusable(&hint) && !kept.contains(&hint) {
            kept.push(hint);
        }
    }
    kept
}

/// What the review may still add to `name`; an error says why it is nothing.
pub(super) fn learnable_hints(
    skills_dir: &Path,
    name: &str,
    wanted: &[String],
) -> Result<Vec<String>> {
    let have = parse_skill(skills_dir, name).map_or_else(Vec::new, |s| s.hints);
    let fresh: Vec<String> = wanted
        .iter()
        .filter(|w| !have.contains(&w.trim().to_lowercase()))
        .cloned()
        .collect();
    let kept = reusable(&fresh, MAX_SKILL_HINTS.saturating_sub(have.len()));
    if kept.is_empty() {
        bail!(
            "no hint to add to {name:?}: it has {} of {MAX_SKILL_HINTS}, and a hint is {MAX_HINT_WORDS} \
             words at most",
            have.len()
        );
    }
    Ok(kept)
}

fn words(text: &str) -> HashSet<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.len() > 2 && !FILLER.contains(&w.as_str()))
        .collect()
}

/// An existing skill the new one would repeat: one name holds all of the other's words (two or
/// more), or the names share a word and name and description mostly agree.
pub(super) fn near_duplicate(skills_dir: &Path, name: &str, description: &str) -> Option<String> {
    let new_name = words(name);
    let new_all = words(&format!("{name} {description}"));
    list_skills(skills_dir).into_iter().find_map(|s| {
        let old_name = words(&s.name);
        let (short, long) = if old_name.len() < new_name.len() {
            (&old_name, &new_name)
        } else {
            (&new_name, &old_name)
        };
        if short.len() >= 2 && short.is_subset(long) {
            return Some(s.name);
        }
        let all = words(&format!("{} {}", s.name, s.description));
        let union = all.union(&new_all).count().max(1);
        let alike = all.intersection(&new_all).count() as f64 / union as f64;
        (!new_name.is_disjoint(&old_name) && alike >= SAME_SUBJECT).then_some(s.name)
    })
}
