//! Paragraphs of Word and PowerPoint XML, and changes to their words that leave the formatting
//! alone. A paragraph's text lives in several runs, each with its own look, so a change touches
//! only the characters that differ: what stays the same stays in the run it was in.

use std::ops::Range;

use roxmltree::Node;

use crate::PatchError::{self, Refused};
use crate::opc::{escape, parse};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Markup {
    Word,
    Drawing,
}

impl Markup {
    fn owns(self, n: Node<'_, '_>) -> bool {
        let ns = n.tag_name().namespace().unwrap_or("");
        match self {
            Markup::Word => {
                ns.ends_with("/wordprocessingml/2006/main")
                    || ns.ends_with("/ooxml/wordprocessingml/main")
            }
            Markup::Drawing => {
                ns.ends_with("/drawingml/2006/main") || ns.ends_with("/ooxml/drawingml/main")
            }
        }
    }

    fn is(self, n: Node<'_, '_>, name: &str) -> bool {
        n.is_element() && n.tag_name().name() == name && self.owns(n)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece {
    Text,
    Tab,
    Break,
}

#[derive(Debug, Clone)]
struct Segment {
    /// The element in the part.
    range: Range<usize>,
    piece: Piece,
    /// Where its characters start in the paragraph, and how many there are.
    start: usize,
    len: usize,
    /// Written by the program (a page number, a contents list), so a change would be undone.
    field: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Paragraph {
    /// The `<p>` element in the part.
    pub range: Range<usize>,
    pub text: String,
    pub style: Option<String>,
    pub in_table: bool,
    /// Why nothing in it can be changed.
    pub locked: Option<&'static str>,
    segments: Vec<Segment>,
}

/// Every paragraph of a part in the order it is written. The second copy of a text box that
/// Word keeps for older programs is left out.
pub(crate) fn paragraphs(xml: &str, markup: Markup) -> Result<Vec<Paragraph>, PatchError> {
    let doc = parse(xml)?;
    let mut out = Vec::new();
    // Open fields carry across paragraphs: a contents list is one field over many lines.
    let mut fields = 0u32;
    for node in doc.descendants().filter(|n| markup.is(*n, "p")) {
        if node
            .ancestors()
            .any(|a| a.is_element() && a.tag_name().name() == "Fallback")
        {
            continue;
        }
        let mut p = Paragraph {
            range: node.range(),
            text: String::new(),
            style: style_of(node, markup),
            in_table: node.ancestors().any(|a| markup.is(a, "tc")),
            locked: node
                .ancestors()
                .any(|a| markup.is(a, "txbxContent"))
                .then_some("text in a text box cannot be changed yet"),
            segments: Vec::new(),
        };
        walk(node, markup, &mut fields, false, &mut p);
        out.push(p);
    }
    Ok(out)
}

fn walk(node: Node<'_, '_>, markup: Markup, fields: &mut u32, in_field: bool, p: &mut Paragraph) {
    for child in node.children().filter(|n| n.is_element()) {
        // A paragraph inside a drawing is its own paragraph.
        if markup.is(child, "p") {
            continue;
        }
        // Properties describe the text and hold none; a tab stop there is not a tab.
        let name = child.tag_name().name();
        if markup.owns(child) && (name.ends_with("Pr") || name == "Fallback") {
            continue;
        }
        if name == "Fallback" {
            continue;
        }
        let ours = markup.owns(child);
        let field = in_field
            || *fields > 0
            || (ours && (name == "fldSimple" || (markup == Markup::Drawing && name == "fld")));
        if ours && name == "fldChar" {
            match child
                .attributes()
                .find(|a| a.name() == "fldCharType")
                .map(|a| a.value())
            {
                Some("begin") => *fields += 1,
                Some("end") => *fields = fields.saturating_sub(1),
                _ => {}
            }
        }
        let piece = match name {
            "t" if ours => Some((Piece::Text, child.text().unwrap_or(""))),
            // In Word a tab and a line break are elements inside a run.
            "tab" if ours && markup == Markup::Word => Some((Piece::Tab, "\t")),
            "br" if ours => Some((Piece::Break, "\n")),
            _ => None,
        };
        match piece {
            Some((piece, text)) => {
                let len = text.chars().count();
                p.segments.push(Segment {
                    range: child.range(),
                    piece,
                    start: p.text.chars().count(),
                    len,
                    field,
                });
                p.text.push_str(text);
            }
            None => walk(child, markup, fields, field, p),
        }
    }
}

fn style_of(p: Node<'_, '_>, markup: Markup) -> Option<String> {
    let props = p.children().find(|c| markup.is(*c, "pPr"))?;
    let style = props.children().find(|c| markup.is(*c, "pStyle"))?;
    style
        .attributes()
        .find(|a| a.name() == "val")
        .map(|a| a.value().to_string())
}

/// Above this the two texts are compared as one span, so a huge paragraph costs little.
const MAX_COMPARED: usize = 4_000_000;

/// Words, runs of spaces and single marks, so a change is found word by word.
fn tokens(text: &str) -> Vec<&str> {
    let kind = |c: char| {
        if c.is_alphanumeric() {
            0
        } else if c == ' ' {
            1
        } else {
            2
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut last = None;
    for (i, c) in text.char_indices() {
        let k = kind(c);
        if last.is_some_and(|l| l != k || k == 2) {
            out.push(&text[start..i]);
            start = i;
        }
        last = Some(k);
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// The spans of `old` that differ from `new`, in characters, and what goes in each, first to
/// last. Words that stay between two changes are left where they are, in their own look.
pub(crate) fn differences(old: &str, new: &str) -> Vec<(usize, usize, String)> {
    let (a, b) = (tokens(old), tokens(new));
    if a.len().saturating_mul(b.len()) > MAX_COMPARED {
        return span(old, new, 0).into_iter().collect();
    }
    // The longest run of words both keep, from each point on.
    let width = b.len() + 1;
    let mut kept = vec![0u32; (a.len() + 1) * width];
    for i in (0..a.len()).rev() {
        for j in (0..b.len()).rev() {
            kept[i * width + j] = if a[i] == b[j] {
                kept[(i + 1) * width + j + 1] + 1
            } else {
                kept[(i + 1) * width + j].max(kept[i * width + j + 1])
            };
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j, mut at) = (0, 0, 0);
    let (mut gone, mut come, mut from) = (String::new(), String::new(), 0);
    while i < a.len() || j < b.len() {
        if i < a.len() && j < b.len() && a[i] == b[j] {
            out.extend(span(&gone, &come, from));
            gone.clear();
            come.clear();
            at += a[i].chars().count();
            i += 1;
            j += 1;
            from = at;
        } else if i < a.len()
            && (j == b.len() || kept[(i + 1) * width + j] >= kept[i * width + j + 1])
        {
            gone.push_str(a[i]);
            at += a[i].chars().count();
            i += 1;
        } else {
            come.push_str(b[j]);
            j += 1;
        }
    }
    out.extend(span(&gone, &come, from));
    out
}

/// The part of `old` (which starts at `at`) that `new` changes, the shared ends taken off.
fn span(old: &str, new: &str, at: usize) -> Option<(usize, usize, String)> {
    let a: Vec<char> = old.chars().collect();
    let b: Vec<char> = new.chars().collect();
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..]
        .iter()
        .rev()
        .zip(b[head..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();
    let with: String = b[head..b.len() - tail].iter().collect();
    (head < a.len() - tail || !with.is_empty()).then(|| (at + head, at + a.len() - tail, with))
}

/// `text` as run content: `<t>` elements, with tabs and line breaks as elements in Word.
fn content(prefix: &str, markup: Markup, text: &str) -> String {
    let t = |words: &str| match markup {
        Markup::Word => format!(
            r#"<{prefix}t xml:space="preserve">{}</{prefix}t>"#,
            escape(words)
        ),
        Markup::Drawing => format!("<{prefix}t>{}</{prefix}t>", escape(words)),
    };
    if markup == Markup::Drawing || !text.contains(['\t', '\n']) {
        return t(text);
    }
    let mut out = String::new();
    let mut words = String::new();
    for c in text.chars() {
        if c == '\t' || c == '\n' {
            if !words.is_empty() {
                out.push_str(&t(&words));
                words.clear();
            }
            let name = if c == '\t' { "tab" } else { "br" };
            out.push_str(&format!("<{prefix}{name}/>"));
        } else {
            words.push(c);
        }
    }
    if !words.is_empty() {
        out.push_str(&t(&words));
    }
    out
}

/// Puts `with` where the characters `from..to` of the paragraph are. The new words take the look
/// of the run the change starts in.
pub(crate) fn replace(
    xml: &str,
    p: &Paragraph,
    markup: Markup,
    from: usize,
    to: usize,
    with: &str,
) -> Result<String, PatchError> {
    if let Some(why) = p.locked {
        return Err(Refused(why.into()));
    }
    if from == to && with.is_empty() {
        return Ok(xml.to_string());
    }
    if markup == Markup::Drawing && with.contains('\n') {
        return Err(Refused(
            "a line break cannot be typed into a slide's paragraph: add a paragraph instead".into(),
        ));
    }
    if p.segments.is_empty() && from == 0 && to == 0 {
        return fill(xml, p, markup, with);
    }
    // The segment the new words go in: the one holding the first changed character, or for a
    // pure insertion the one the words follow.
    let texts = || p.segments.iter().filter(|s| s.piece == Piece::Text);
    let home = if from < to {
        texts().find(|s| s.start < to && s.start + s.len > from)
    } else {
        texts()
            .find(|s| s.start < from && s.start + s.len >= from)
            .or_else(|| texts().find(|s| s.start >= from))
            .or_else(|| texts().next_back())
    };
    let touched = |s: &Segment| s.start < to && s.start + s.len > from;
    if p.segments.iter().any(|s| s.field && touched(s)) || home.is_some_and(|s| s.field) {
        return Err(Refused(
            "that text is filled in by the program (a page number, date or contents list), so a \
             change to it would be undone: change it in Word or PowerPoint"
                .into(),
        ));
    }
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for s in &p.segments {
        let is_home = home.is_some_and(|h| h.range == s.range);
        if !is_home && !touched(s) {
            continue;
        }
        let element = &xml[s.range.clone()];
        if s.piece != Piece::Text {
            edits.push((s.range.clone(), String::new()));
            continue;
        }
        let old: Vec<char> = text_of(element)?.chars().collect();
        let cut_from = from.saturating_sub(s.start).min(s.len);
        let cut_to = to.saturating_sub(s.start).min(s.len);
        let mut words: String = old[..cut_from].iter().collect();
        if is_home {
            words.push_str(with);
        }
        words.extend(&old[cut_to..]);
        edits.push((
            s.range.clone(),
            content(tag_prefix(element), markup, &words),
        ));
    }
    // With no words in the paragraph, tabs and breaks can be taken out and nothing put in.
    if home.is_none() && !with.is_empty() {
        return Err(Refused("that paragraph has no words to change".into()));
    }
    Ok(apply(xml, edits))
}

/// Types into a paragraph that holds no words, such as an empty table cell. The letters take the
/// look the paragraph keeps for them.
fn fill(xml: &str, p: &Paragraph, markup: Markup, text: &str) -> Result<String, PatchError> {
    let element = &xml[p.range.clone()];
    let prefix = tag_prefix(element);
    let letters = match markup {
        Markup::Word => child_text(xml, p, markup, &["pPr"]).and_then(|props| {
            let at = props.find(&format!("<{prefix}rPr"))?;
            Some(element_at(&props[at..], &format!("{prefix}rPr")))
        }),
        // What the paragraph's end is written in, under the name a run gives it.
        Markup::Drawing => child_text(xml, p, markup, &["endParaRPr"]).map(|end| {
            end.replace(&format!("<{prefix}endParaRPr"), &format!("<{prefix}rPr"))
                .replace(
                    &format!("</{prefix}endParaRPr>"),
                    &format!("</{prefix}rPr>"),
                )
        }),
    }
    .unwrap_or_default();
    let run = format!(
        "<{prefix}r>{letters}{}</{prefix}r>",
        content(prefix, markup, text)
    );
    let filled = if let Some(open) = element.strip_suffix("/>") {
        format!("{open}>{run}</{prefix}p>")
    } else {
        // A slide's end-of-paragraph mark stays last.
        let at = element
            .rfind(&format!("<{prefix}endParaRPr"))
            .filter(|_| markup == Markup::Drawing)
            .or_else(|| element.rfind("</"))
            .unwrap_or(element.len());
        format!("{}{run}{}", &element[..at], &element[at..])
    };
    Ok(format!(
        "{}{filled}{}",
        &xml[..p.range.start],
        &xml[p.range.end..]
    ))
}

fn apply(xml: &str, mut edits: Vec<(Range<usize>, String)>) -> String {
    edits.sort_by_key(|(r, _)| r.start);
    let mut out = xml.to_string();
    for (range, with) in edits.into_iter().rev() {
        out.replace_range(range, &with);
    }
    out
}

/// The element's prefix as written (`w:`), read from its own text.
fn tag_prefix(element: &str) -> &str {
    let tag = &element[1..];
    let end = tag
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(tag.len());
    tag[..end].find(':').map_or("", |i| &tag[..=i])
}

/// The words inside one `<t>` element written on its own.
fn text_of(element: &str) -> Result<String, PatchError> {
    let prefix = tag_prefix(element);
    let wrapped = match prefix.strip_suffix(':') {
        Some(p) => format!(r#"<r xmlns:{p}="urn:x">{element}</r>"#),
        None => format!("<r>{element}</r>"),
    };
    let doc = parse(&wrapped)?;
    Ok(doc
        .root_element()
        .first_element_child()
        .and_then(|t| t.text())
        .unwrap_or("")
        .to_string())
}

/// A new paragraph after `p` that looks like it: the same paragraph settings, and the letters of
/// its last run.
pub(crate) fn insert_after(
    xml: &str,
    p: &Paragraph,
    markup: Markup,
    text: &str,
) -> Result<String, PatchError> {
    if let Some(why) = p.locked {
        return Err(Refused(why.into()));
    }
    let element = &xml[p.range.clone()];
    let prefix = tag_prefix(element);
    let settings = child_text(xml, p, markup, &["pPr"])
        .map(|s| {
            without_child(
                &s,
                &[format!("<{prefix}sectPr"), format!("<{prefix}pPrChange")],
            )
        })
        .unwrap_or_default();
    let letters = p
        .segments
        .iter()
        .rev()
        .find(|s| s.piece == Piece::Text && !s.field)
        .and_then(|s| {
            let before = &xml[p.range.start..s.range.start];
            let run = before
                .rfind(&format!("<{prefix}r>"))
                .max(before.rfind(&format!("<{prefix}r ")))?;
            let run = &before[run..];
            let open = run.find(&format!("<{prefix}rPr"))?;
            Some(element_at(&run[open..], &format!("{prefix}rPr")))
        })
        .unwrap_or_default();
    let new = format!(
        "<{prefix}p>{settings}<{prefix}r>{letters}{}</{prefix}r></{prefix}p>",
        content(prefix, markup, text)
    );
    Ok(format!(
        "{}{new}{}",
        &xml[..p.range.end],
        &xml[p.range.end..]
    ))
}

/// The raw text of the paragraph's direct child named one of `names`.
fn child_text(xml: &str, p: &Paragraph, markup: Markup, names: &[&str]) -> Option<String> {
    let doc = parse(xml).ok()?;
    let node = doc
        .descendants()
        .find(|n| markup.is(*n, "p") && n.range() == p.range)?;
    node.children()
        .find(|c| c.is_element() && names.contains(&c.tag_name().name()))
        .map(|c| xml[c.range()].to_string())
}

/// The first element called `name` at the start of `xml`, whole.
fn element_at(xml: &str, name: &str) -> String {
    let close = format!("</{name}>");
    match xml.find('>') {
        Some(i) if xml[..i].ends_with('/') => xml[..=i].to_string(),
        _ => xml
            .find(&close)
            .map_or_else(String::new, |i| xml[..i + close.len()].to_string()),
    }
}

/// `xml` without the elements opening with one of `starts`.
fn without_child(xml: &str, starts: &[String]) -> String {
    let mut out = xml.to_string();
    for start in starts {
        if let Some(i) = out.find(start.as_str()) {
            let element = element_at(&out[i..], &start[1..]);
            if !element.is_empty() {
                out.replace_range(i..i + element.len(), "");
            }
        }
    }
    out
}

/// Takes the paragraph out, unless something would break or go missing with it.
pub(crate) fn delete(xml: &str, p: &Paragraph, markup: Markup) -> Result<String, PatchError> {
    if let Some(why) = p.locked {
        return Err(Refused(why.into()));
    }
    let doc = parse(xml)?;
    let node = doc
        .descendants()
        .find(|n| markup.is(*n, "p") && n.range() == p.range)
        .ok_or_else(|| Refused("that paragraph is not there".into()))?;
    let alone = node.parent().is_none_or(|parent| {
        parent.children().filter(|c| markup.is(*c, "p")).count() < 2 && !parent.has_tag_name("body")
    });
    let keeps = node.descendants().any(|n| {
        matches!(
            n.tag_name().name(),
            "sectPr" | "drawing" | "pict" | "object" | "fldChar" | "footnoteReference"
        )
    });
    if keeps {
        return Err(Refused(format!(
            "the paragraph \"{}\" also holds a picture, a page layout or a field: empty its text \
             instead of removing it",
            p.text.chars().take(40).collect::<String>()
        )));
    }
    if alone {
        return Err(Refused(
            "that is the only paragraph in its box or table cell: empty its text instead".into(),
        ));
    }
    Ok(format!("{}{}", &xml[..p.range.start], &xml[p.range.end..]))
}

#[cfg(test)]
mod tests {
    use super::differences;

    #[test]
    fn two_changes_in_one_paragraph_are_two_changes() {
        let old = "Dear John, the price is 1,800.";
        let found = differences(old, "Dear Mary, the price is 2,000.");
        assert_eq!(
            found,
            [
                (5, 9, "Mary".to_string()),
                (24, 25, "2".to_string()),
                (26, 27, "0".to_string()),
            ]
        );
        assert!(differences(old, old).is_empty());
        assert_eq!(differences("", "new"), [(0, 0, "new".to_string())]);
        assert_eq!(differences("a b", "a c b"), [(2, 2, "c ".to_string())]);
    }
}
