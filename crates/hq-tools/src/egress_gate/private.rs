//! Notes marked `audience: private` stay out of what an outside agent is shown.
//!
//! The gateway runs this over every read result, so search, lists and whatever comes next are held
//! the same way. A call that gives a note's exact path is the owner naming it, so that note is
//! left in. The caller is told how many were held back, never which.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;

use hq_core::frontmatter_utils::split_frontmatter;
use hq_db::note_index::meta::{parse_front_matter, yaml_str};
use serde_json::{Value, json};

use super::{MAX_PATH_CHARS, PATH_ARGS, SUBJECT_FIELDS};

/// Arguments that name whole notes by path besides [`PATH_ARGS`]: a context packet's `refs`.
const NAMING_ARGS: &[&str] = &["refs"];
/// The count of notes held back, added to the result when there are any.
const HELD_KEY: &str = "held_back_private";

/// Whether a note's front matter says `audience: private`.
pub(crate) fn marked_private(raw: &str) -> bool {
    yaml_str(
        &parse_front_matter(split_frontmatter(raw.trim_start()).0),
        "audience",
    )
    .is_some_and(|a| a.eq_ignore_ascii_case("private"))
}

struct Hold<'a> {
    vault_root: &'a Path,
    named: BTreeSet<String>,
    seen: HashMap<String, bool>,
    held: BTreeSet<String>,
}

impl Hold<'_> {
    /// Whether `raw` is the path of a private note the call did not name.
    fn hides(&mut self, raw: &str) -> bool {
        let path = raw.strip_prefix("vault:").unwrap_or(raw);
        if path.len() > MAX_PATH_CHARS
            || path.contains('\n')
            || !path.to_ascii_lowercase().ends_with(".md")
            || self.named.contains(path)
        {
            return false;
        }
        let root = self.vault_root;
        let private = *self.seen.entry(path.to_string()).or_insert_with(|| {
            // Some tools give paths from the notes folder and not from the vault.
            let text = std::fs::read_to_string(root.join(path))
                .or_else(|_| std::fs::read_to_string(root.join("Notebooks").join(path)));
            text.is_ok_and(|raw| marked_private(&raw))
        });
        if private {
            self.held.insert(path.to_string());
        }
        private
    }

    /// Cut what is private out of `value`. `true` means the value itself must go.
    fn cut(&mut self, value: &mut Value) -> bool {
        match value {
            Value::Object(map) => {
                if SUBJECT_FIELDS
                    .iter()
                    .filter_map(|k| map.get(*k)?.as_str())
                    .any(|p| self.hides(p))
                {
                    return true;
                }
                map.retain(|key, v| !self.hides(key) && !self.cut(v));
                false
            }
            Value::Array(items) => {
                items.retain_mut(|v| !self.cut(v));
                false
            }
            Value::String(s) => self.hides(s),
            _ => false,
        }
    }
}

/// Take private notes out of `result`, unless `args` named them. Returns the notes held back.
pub fn hold_private(vault_root: &Path, args: &Value, result: &mut Value) -> BTreeSet<String> {
    let named = PATH_ARGS
        .iter()
        .chain(NAMING_ARGS)
        .filter_map(|k| args.get(*k))
        .flat_map(|v| match v {
            Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
            other => other.as_str().into_iter().collect::<Vec<_>>(),
        })
        .map(|p| p.strip_prefix("vault:").unwrap_or(p).to_string())
        .collect();
    let mut hold = Hold {
        vault_root,
        named,
        seen: HashMap::new(),
        held: BTreeSet::new(),
    };
    if hold.cut(result) {
        *result = json!({});
    }
    if !hold.held.is_empty()
        && let Some(map) = result.as_object_mut()
    {
        map.insert(HELD_KEY.into(), json!(hold.held.len()));
    }
    hold.held
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("Notebooks");
        std::fs::create_dir_all(&notes).unwrap();
        std::fs::write(
            notes.join("secret.md"),
            "---\naudience: private\n---\nhidden\n",
        )
        .unwrap();
        std::fs::write(notes.join("open.md"), "open\n").unwrap();
        dir
    }

    #[test]
    fn a_private_note_leaves_every_shape_of_result_and_only_the_count_stays() {
        let dir = vault();
        let mut result = json!({
            "results": [
                {"path": "Notebooks/secret.md", "snippet": "hidden"},
                {"path": "Notebooks/open.md", "snippet": "open"},
            ],
            "paths": ["Notebooks/secret.md", "Notebooks/open.md", "secret.md"],
            "by_path": {"Notebooks/secret.md": 1},
        });
        hold_private(dir.path(), &json!({"query": "x"}), &mut result);
        let text = result.to_string();
        assert!(
            !text.contains("secret") && !text.contains("hidden"),
            "{text}"
        );
        assert!(text.contains("Notebooks/open.md"));
        assert_eq!(result["held_back_private"], 2);
    }

    #[test]
    fn a_note_named_by_its_exact_path_is_read() {
        let dir = vault();
        let read = json!({"path": "Notebooks/secret.md", "content": "hidden"});
        let mut result = read.clone();
        hold_private(
            dir.path(),
            &json!({"path": "Notebooks/secret.md"}),
            &mut result,
        );
        assert_eq!(result, read);
        let packet = json!({"entries": [{"path": "Notebooks/secret.md", "excerpt": "hidden"}]});
        let mut result = packet.clone();
        hold_private(
            dir.path(),
            &json!({"refs": ["Notebooks/secret.md"]}),
            &mut result,
        );
        assert_eq!(result, packet);
    }
}
