//! A canvas as parts that different writers can hold at once: each board, mind map or flowchart
//! is one part. A part is found by its name, so writing one never moves another.

use std::collections::{HashMap, HashSet};

use crate::edit::names_another;
use crate::model::{Element, Kind};
use crate::parse::{normalize, parse, tidy};
use crate::{CanvasError, Edit, apply};

/// One board, mind map or flowchart of a canvas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// `board:<name>`, or `board:<id>` for a board whose name is missing or taken.
    pub key: String,
    pub id: String,
    /// Nothing is in it yet.
    pub empty: bool,
    /// The element as it is written.
    pub markup: String,
}

/// The canvas with an id written on every element, so an id keeps pointing at the same element
/// whatever another writer adds or removes.
pub fn pin(source: &str) -> Result<String, CanvasError> {
    let mut text = normalize(source)?;
    let canvas = parse(&text)?;
    let mut all = Vec::new();
    canvas.root.walk(&mut all);
    let mut unnamed: Vec<&Element> = all
        .into_iter()
        .filter(|e| !e.named && e.kind != Kind::Canvas)
        .collect();
    // Last first, so the earlier positions stay right.
    unnamed.sort_by_key(|e| std::cmp::Reverse(e.span.start));
    for el in unnamed {
        let at = el.span.start + 1 + el.kind_name().len();
        let id = el.id.replace('&', "&amp;").replace('"', "&quot;");
        text.insert_str(at, &format!(" id=\"{id}\""));
    }
    Ok(text)
}

fn listed(source: &str, root: &Element) -> Vec<Part> {
    let mut taken = HashSet::new();
    root.children
        .iter()
        .map(|el| {
            let name = el.attr("name").map(str::trim).filter(|n| !n.is_empty());
            let key = match name {
                Some(n) if taken.insert(n.to_lowercase()) => format!("board:{n}"),
                _ => format!("board:{}", el.id),
            };
            Part {
                key,
                id: el.id.clone(),
                empty: el.children.is_empty() && el.text.is_empty(),
                markup: source[el.span.clone()].to_string(),
            }
        })
        .collect()
}

/// The parts of a canvas, in order. Their markup has every id written, as a write would leave it,
/// so a part reads the same before and after another writer's first write.
pub fn parts(source: &str) -> Result<Vec<Part>, CanvasError> {
    let text = pin(source)?;
    let canvas = parse(&text)?;
    Ok(listed(&text, &canvas.root))
}

/// What replacing one part did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replaced {
    /// The whole canvas, with ids written on every element.
    pub markup: String,
    /// The part as it now stands.
    pub part: Part,
    /// Ids that another part already used, and what they were renamed to.
    pub renamed: Vec<(String, String)>,
    /// What the new markup held that has no place on a canvas.
    pub left_out: Vec<String>,
}

fn refused(message: impl Into<String>) -> CanvasError {
    CanvasError::Markup {
        line: 1,
        message: message.into(),
    }
}

/// Replaces the part `key` with `markup`, which must be one board, mind map or flow. It keeps the
/// part's name and id, and ids it shares with other parts are renamed rather than refused, since
/// writers working on different boards cannot see each other's names.
pub fn replace_part(source: &str, key: &str, markup: &str) -> Result<Replaced, CanvasError> {
    let text = pin(source)?;
    let canvas = parse(&text)?;
    let all = listed(&text, &canvas.root);
    let at = all
        .iter()
        .position(|p| p.key == key)
        .ok_or_else(|| CanvasError::NotFound(format!("there is no part `{key}`")))?;
    let old = &canvas.root.children[at];

    let tidied = tidy(markup)?;
    let mut fresh = tidied.markup;
    let new = parse(&fresh)?;
    let whole_parts =
        "write one board, mind map or flow: the whole element that replaces your part";
    let [board] = new.root.children.as_slice() else {
        return Err(refused(whole_parts));
    };
    // A loose part is not a board: taking it for one would throw the rest of the board away.
    if tidied.wrapped {
        return Err(refused(whole_parts));
    }
    if board.kind != old.kind {
        return Err(refused(format!(
            "your part is a <{}>; write it as one",
            old.kind_name()
        )));
    }

    // The part keeps its name and id, whatever the new markup says.
    let mut attrs = vec![("id".to_string(), Some(old.id.clone()))];
    if let Some(name) = old.attr("name") {
        attrs.push(("name".to_string(), Some(name.to_string())));
    }
    let top = board.id.clone();
    fresh = apply(&fresh, &[Edit::Set { id: top, attrs }])?;

    let mut elsewhere = HashSet::new();
    for (i, el) in canvas.root.children.iter().enumerate() {
        if i == at {
            continue;
        }
        let mut inside = Vec::new();
        el.walk(&mut inside);
        elsewhere.extend(inside.iter().map(|e| e.id.clone()));
    }
    elsewhere.insert("canvas".to_string());

    let renamed = rename(&mut fresh, &elsewhere)?;
    let body = parse(&fresh)?.root.children[0].span.clone();
    let mut whole = text.clone();
    whole.replace_range(old.span.clone(), &fresh[body]);
    let whole = pin(&whole)?;
    let part = parts(&whole)?.swap_remove(at);
    Ok(Replaced {
        markup: whole,
        part,
        renamed,
        left_out: tidied.left_out,
    })
}

/// Renames the written ids of `fresh` that are in `taken`, and the links that point at them.
fn rename(
    fresh: &mut String,
    taken: &HashSet<String>,
) -> Result<Vec<(String, String)>, CanvasError> {
    let canvas = parse(fresh)?;
    let mut all = Vec::new();
    canvas.root.children[0].walk(&mut all);
    let mine: HashSet<&str> = all.iter().map(|e| e.id.as_str()).collect();
    let mut to: HashMap<String, String> = HashMap::new();
    for el in all.iter().filter(|e| e.named && taken.contains(&e.id)) {
        let next = (2..)
            .map(|n| format!("{}-{n}", el.id))
            .find(|id| !taken.contains(id) && !mine.contains(id.as_str()))
            .unwrap_or_default();
        to.insert(el.id.clone(), next);
    }
    if to.is_empty() {
        return Ok(Vec::new());
    }
    // Links first, while the names they use are still there. A part's `on` has to name a part at
    // every step, so it is taken off before the ids change and put back after.
    let mut edits: Vec<Edit> = Vec::new();
    let mut put_back: Vec<Edit> = Vec::new();
    let pinned = pin(fresh)?;
    let canvas = parse(&pinned)?;
    let mut all = Vec::new();
    canvas.root.walk(&mut all);
    for link in &all {
        let attrs: Vec<(String, Option<String>)> = names_another(link.kind)
            .iter()
            .filter_map(|end| {
                let new = to.get(link.attr(end)?)?;
                Some((end.to_string(), Some(new.clone())))
            })
            .collect();
        if attrs.is_empty() {
            continue;
        }
        let mut id = link.id.clone();
        if link.kind == Kind::Part {
            edits.push(Edit::Set {
                id: id.clone(),
                attrs: attrs.iter().map(|(name, _)| (name.clone(), None)).collect(),
            });
            id = to.get(&id).cloned().unwrap_or(id);
            put_back.push(Edit::Set { id, attrs });
        } else {
            edits.push(Edit::Set { id, attrs });
        }
    }
    let mut renamed: Vec<(String, String)> = to.into_iter().collect();
    renamed.sort();
    edits.extend(renamed.iter().map(|(old, new)| Edit::Set {
        id: old.clone(),
        attrs: vec![("id".to_string(), Some(new.clone()))],
    }));
    edits.extend(put_back);
    *fresh = apply(&pinned, &edits)?;
    Ok(renamed)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r#"<canvas><board name="Home"><text id="title">One</text></board><board name="Pay"/></canvas>"#;

    #[test]
    fn every_board_is_a_part_and_ids_are_written_down() {
        let p = parts(SRC).unwrap();
        assert_eq!(p[0].key, "board:Home");
        assert!(!p[0].empty && p[1].empty);
        let pinned = pin(r#"<board><text>a</text><text>b</text></board>"#).unwrap();
        assert_eq!(
            pinned,
            r#"<board id="board1"><text id="text1">a</text><text id="text2">b</text></board>"#
        );
        assert_eq!(pin(&pinned).unwrap(), pinned);
    }

    #[test]
    fn writing_one_part_leaves_the_others_alone_and_renames_taken_ids() {
        let out = replace_part(
            SRC,
            "board:Pay",
            r#"<board name="Other"><text id="title">Two</text><text>three</text></board>"#,
        )
        .unwrap();
        assert_eq!(out.renamed, [("title".into(), "title-2".into())]);
        assert!(out.part.key == "board:Pay" && !out.part.empty);
        assert!(
            out.markup.contains(r#"<text id="title">One</text>"#),
            "{}",
            out.markup
        );
        assert!(out.markup.contains(r#"id="title-2">Two"#), "{}", out.markup);
    }

    #[test]
    fn links_follow_a_renamed_step() {
        let src =
            r#"<canvas><board name="A"><text id="a">x</text></board><flow name="F"/></canvas>"#;
        let out = replace_part(
            src,
            "board:F",
            r#"<flow><step id="a">Go</step><step id="b">Stop</step><link from="a" to="b"/></flow>"#,
        )
        .unwrap();
        assert!(
            out.part.markup.contains(r#"from="a-2""#),
            "{}",
            out.part.markup
        );
        assert!(
            out.part.markup.contains(r#"id="a-2">Go"#),
            "{}",
            out.part.markup
        );
    }

    #[test]
    fn only_one_element_of_the_same_kind_may_replace_a_part() {
        for bad in [
            "<board/><board/>",
            "<flow><step>a</step></flow>",
            "<text>a</text>",
        ] {
            assert!(replace_part(SRC, "board:Pay", bad).is_err(), "{bad}");
        }
        assert!(replace_part(SRC, "board:Nope", "<board/>").is_err());
    }
}
