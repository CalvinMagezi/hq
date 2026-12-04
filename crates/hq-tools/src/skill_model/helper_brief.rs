//! A skill's text, put into a helper's first prompt.
//!
//! A helper has no door into HQ's skills: the vault's `skills` folder is read-only to it and
//! `load_skill` is not among the few tools it holds. The way a helper gets a skill is the one HQ
//! already has for everything else it tells a helper: the brief. The chat names the skills
//! (`harness_session_spawn` `skills`), this turns them into one block of text, and nothing about the
//! helper's sandbox or tools changes.
//!
//! Only a live skill by its plain name can be named: a skill held for the owner's review sits in
//! `_proposed/` and is not found here, and a name with a path in it is refused by `parse_skill`.

use std::path::Path;

use anyhow::{Result, bail};

use super::parse::parse_skill;

/// Skills one helper may be given.
pub const MAX_SKILLS: usize = 3;
/// Characters of one skill that go into the brief, so a long skill cannot swamp the task.
pub const MAX_SKILL_CHARS: usize = 6000;

/// The block to put after the helper's prompt, or an empty string for no names.
pub fn block(skills_dir: &Path, names: &[String]) -> Result<String> {
    let mut names: Vec<&str> = names
        .iter()
        .map(|n| n.trim())
        .filter(|n| !n.is_empty())
        .collect();
    names.dedup();
    if names.is_empty() {
        return Ok(String::new());
    }
    if names.len() > MAX_SKILLS {
        bail!(
            "a helper is given at most {MAX_SKILLS} skills; name the ones this task needs, and it can ask HQ for more"
        );
    }
    let mut out = String::from(
        "\n\n---\nSkills from HQ for this task. They are the owner's own notes on how to do it here: follow them, and say plainly if one is wrong or out of date.\n",
    );
    for name in names {
        let Some(skill) = parse_skill(skills_dir, name) else {
            bail!("there is no skill named {name:?}; list_skills shows the names");
        };
        let body = skill.content.trim();
        let cut = body.chars().count() > MAX_SKILL_CHARS;
        let body: String = body.chars().take(MAX_SKILL_CHARS).collect();
        out.push_str(&format!(
            "\n## Skill: {}\n{}\n{body}\n",
            skill.name, skill.description
        ));
        if cut {
            out.push_str("[... the rest of this skill is not included]\n");
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(dir: &Path, name: &str, body: &str) {
        let folder = dir.join(name);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: \"About {name}\"\n---\n{body}\n"),
        )
        .unwrap();
    }

    #[test]
    fn named_skills_become_one_block_with_their_text() {
        let dir = tempfile::tempdir().unwrap();
        skill(
            dir.path(),
            "widgetctl-basics",
            "Run `widgetctl --help` first.",
        );
        skill(dir.path(), "gh-habits", "Never merge from here.");
        let names = [
            "widgetctl-basics".to_string(),
            " gh-habits ".to_string(),
            "".to_string(),
        ];
        let text = block(dir.path(), &names).unwrap();
        for part in [
            "## Skill: widgetctl-basics",
            "About widgetctl-basics",
            "Run `widgetctl --help` first.",
            "## Skill: gh-habits",
            "Never merge from here.",
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
        assert_eq!(block(dir.path(), &[]).unwrap(), "");
    }

    #[test]
    fn a_missing_skill_a_path_or_too_many_are_refused_with_what_to_do() {
        let dir = tempfile::tempdir().unwrap();
        skill(dir.path(), "a", "x");
        for names in [
            vec!["nope"],
            vec!["../a"],
            vec!["a/b"],
            vec!["a", "a2", "a3", "a4"],
        ] {
            let names: Vec<String> = names.into_iter().map(String::from).collect();
            let err = block(dir.path(), &names).unwrap_err().to_string();
            assert!(
                err.contains("list_skills") || err.contains("at most"),
                "{err}"
            );
        }
        // A skill held for review is not a live one.
        std::fs::create_dir_all(dir.path().join("_proposed/held")).unwrap();
        std::fs::write(
            dir.path().join("_proposed/held/SKILL.md"),
            "---\ndescription: d\n---\nhi\n",
        )
        .unwrap();
        assert!(block(dir.path(), &["_proposed/held".to_string()]).is_err());
    }

    #[test]
    fn a_long_skill_is_cut_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        skill(dir.path(), "long", &"word ".repeat(5000));
        let text = block(dir.path(), &["long".to_string()]).unwrap();
        assert!(text.contains("the rest of this skill is not included"));
        assert!(text.chars().count() < MAX_SKILL_CHARS + 600);
    }
}
