//! The words of a Word file or a deck, read and changed where they are (`in_place`).

use anyhow::{Context, Result, anyhow, bail};
use hq_suite_patch::{TextChange, TextFile, patch_text, read_text};
use serde_json::{Value, json};

use crate::in_place::{Edited, short};

/// Most paragraphs one look returns.
const MAX_LOOK: usize = 300;
/// Longest paragraph shown whole; a longer one says how long it is.
const MAX_SHOWN: usize = 2_000;

/// The paragraphs from number `from` (1-based): `[n, text]`, with where it sits or its style as a
/// third entry. Empty ones show only in a table, where they are there to be filled.
pub(crate) fn look(bytes: &[u8], kind: TextFile, from: u32) -> Result<Value> {
    let blocks = read_text(bytes, kind).map_err(|e| anyhow!("{e}"))?;
    let total = blocks.len();
    let mut wanted = blocks
        .into_iter()
        .filter(|b| b.n >= from as usize && (!b.text.trim().is_empty() || b.in_table));
    let shown: Vec<Value> = wanted
        .by_ref()
        .take(MAX_LOOK)
        .map(|b| {
            let text = if b.text.chars().count() <= MAX_SHOWN {
                b.text.clone()
            } else {
                format!(
                    "{}... ({} characters: change it with `find`)",
                    b.text.chars().take(MAX_SHOWN).collect::<String>(),
                    b.text.chars().count()
                )
            };
            let mark = if b.place != "body" {
                Some(b.place.clone())
            } else if b.in_table {
                Some("table".into())
            } else {
                b.style.clone().filter(|s| s != "Normal")
            };
            match mark {
                Some(mark) => json!([b.n, text, mark]),
                None => json!([b.n, text]),
            }
        })
        .collect();
    let mut out = json!({ "paragraphs": shown, "count": total });
    if let Some(next) = wanted.next() {
        out["more_from"] = json!(next.n);
    }
    Ok(out)
}

fn number(item: &Value, key: &str) -> Result<Option<usize>> {
    match item.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .map(Some)
            .with_context(|| format!("`{key}` is a paragraph number from `look`")),
    }
}

fn string<'a>(item: &'a Value, key: &str) -> Option<&'a str> {
    item.get(key).and_then(Value::as_str)
}

/// One item of `set`, read as a change.
fn change(item: &Value) -> Result<TextChange> {
    let paragraph = number(item, "paragraph")?;
    if let Some(find) = string(item, "find") {
        return Ok(TextChange::Find {
            find: find.into(),
            replace: string(item, "replace")
                .context("`find` needs `replace`")?
                .into(),
            n: paragraph,
            all: item.get("all").and_then(Value::as_bool) == Some(true),
        });
    }
    if let Some(after) = number(item, "after")? {
        return Ok(TextChange::Insert {
            after,
            text: string(item, "text").context("`after` needs `text`")?.into(),
        });
    }
    let Some(n) = paragraph else {
        bail!(
            "each change is {{paragraph, text}}, {{find, replace}}, {{after, text}} or {{paragraph, delete: true}}"
        );
    };
    if item.get("delete").and_then(Value::as_bool) == Some(true) {
        return Ok(TextChange::Delete { n });
    }
    Ok(TextChange::Set {
        n,
        text: string(item, "text")
            .context("give the paragraph's new `text`, or `delete: true`")?
            .into(),
    })
}

/// Applies `set`. A paragraph that no longer reads as `expected` stops the whole change.
pub(crate) fn set(bytes: &[u8], kind: TextFile, items: &[Value]) -> Result<Edited> {
    let blocks = read_text(bytes, kind).map_err(|e| anyhow!("{e}"))?;
    let mut changes = Vec::new();
    for item in items {
        let change = change(item)?;
        if let Some(expected) = string(item, "expected") {
            let n = match &change {
                TextChange::Set { n, .. } | TextChange::Delete { n } => Some(*n),
                TextChange::Insert { after, .. } => Some(*after),
                TextChange::Find { n, .. } => *n,
            }
            .context("`expected` goes with a paragraph number")?;
            let now = blocks
                .iter()
                .find(|b| b.n == n)
                .with_context(|| format!("there is no paragraph {n}"))?;
            if now.text.trim() != expected.trim() {
                bail!(
                    "paragraph {n} reads \"{}\", not \"{}\": look again, nothing was changed",
                    short(&now.text),
                    short(expected)
                );
            }
        }
        changes.push(change);
    }
    let done = patch_text(bytes, kind, &changes).map_err(|e| anyhow!("{e}"))?;
    // The file that comes out must still read, or it is not handed over.
    read_text(&done.bytes, kind)
        .map_err(|e| anyhow!("{e}"))
        .context("the changed file did not read back, so it was not saved")?;
    Ok(Edited {
        bytes: done.bytes,
        changed: done.changed,
        warnings: done.notes,
    })
}
