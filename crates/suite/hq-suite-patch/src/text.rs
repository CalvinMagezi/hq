//! Changing the words of a Word file or a deck made somewhere else. Paragraphs are numbered
//! through the whole file (a document's body, headers and footers; a deck's slides in order with
//! their speaker notes), and only the parts a change touches are written again.

use crate::PatchError::{self, Refused, Unreadable};
use crate::opc::{Zip, all, need, open, parse, read_part, resolve, rewrite};
use crate::runs::{self, Markup, Paragraph};

/// Most changes one call makes.
pub const MAX_TEXT_CHANGES: usize = 200;
/// Longest text one change writes.
const MAX_TEXT: usize = 20_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextFile {
    Docx,
    Pptx,
}

/// One paragraph as it is in the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextBlock {
    pub n: usize,
    /// `body`, `header`, `footer`, `slide 3` or `slide 3 notes`.
    pub place: String,
    pub text: String,
    pub style: Option<String>,
    pub in_table: bool,
}

/// One change. Paragraph numbers are those of the file as it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextChange {
    /// The paragraph's whole new text; only what differs from the old is rewritten.
    Set {
        n: usize,
        text: String,
    },
    /// Words swapped for others, in one paragraph or wherever they are.
    Find {
        find: String,
        replace: String,
        n: Option<usize>,
        all: bool,
    },
    /// A new paragraph after this one, looking like it.
    Insert {
        after: usize,
        text: String,
    },
    Delete {
        n: usize,
    },
}

/// The changed file, what was changed, and anything the person should know.
#[derive(Debug)]
pub struct PatchedText {
    pub bytes: Vec<u8>,
    pub changed: Vec<String>,
    pub notes: Vec<String>,
}

struct Part {
    name: String,
    place: String,
    xml: String,
    changed: bool,
}

fn markup(kind: TextFile) -> Markup {
    match kind {
        TextFile::Docx => Markup::Word,
        TextFile::Pptx => Markup::Drawing,
    }
}

/// The number at the end of `word/header12.xml`.
fn number_of(name: &str) -> u32 {
    let digits: String = name
        .trim_end_matches(".xml")
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect();
    digits
        .chars()
        .rev()
        .collect::<String>()
        .parse()
        .unwrap_or(0)
}

fn docx_parts(zip: &mut Zip<'_>) -> Result<Vec<Part>, PatchError> {
    let mut parts = vec![Part {
        name: "word/document.xml".into(),
        place: "body".into(),
        xml: need(zip, "word/document.xml")?,
        changed: false,
    }];
    for place in ["header", "footer"] {
        let stem = format!("word/{place}");
        let mut names: Vec<String> = zip
            .file_names()
            .filter_map(Result::ok)
            .filter(|n| n.starts_with(&stem) && n.ends_with(".xml"))
            .map(|n| n.to_string())
            .collect();
        names.sort_by_key(|n| number_of(n));
        for name in names {
            let xml = need(zip, &name)?;
            parts.push(Part {
                name,
                place: place.into(),
                xml,
                changed: false,
            });
        }
    }
    Ok(parts)
}

/// Slides in the order they are shown, each followed by its notes.
fn pptx_parts(zip: &mut Zip<'_>) -> Result<Vec<Part>, PatchError> {
    let presentation = need(zip, "ppt/presentation.xml")?;
    let rels = need(zip, "ppt/_rels/presentation.xml.rels")?;
    let slides: Vec<String> = {
        let deck = parse(&presentation)?;
        let rels = parse(&rels)?;
        all(&deck, "sldId")
            .filter_map(|s| {
                // `r:id`, not the slide's own `id`.
                let id = s
                    .attributes()
                    .find(|a| a.name() == "id" && a.namespace().is_some())?
                    .value();
                let target = all(&rels, "Relationship")
                    .find(|r| r.attribute("Id") == Some(id))?
                    .attribute("Target")?;
                Some(resolve("ppt", target))
            })
            .collect()
    };
    let mut parts = Vec::new();
    for (i, name) in slides.into_iter().enumerate() {
        let xml = need(zip, &name)?;
        let (dir, file) = name.rsplit_once('/').unwrap_or(("", &name));
        let notes = match read_part(zip, &format!("{dir}/_rels/{file}.rels"))? {
            Some(rels) => all(&parse(&rels)?, "Relationship")
                .find(|r| {
                    r.attribute("Type")
                        .is_some_and(|t| t.ends_with("/notesSlide"))
                })
                .and_then(|r| r.attribute("Target").map(|t| resolve(dir, t))),
            None => None,
        };
        parts.push(Part {
            name: name.clone(),
            place: format!("slide {}", i + 1),
            xml,
            changed: false,
        });
        if let Some(notes) = notes
            && let Some(xml) = read_part(zip, &notes)?
        {
            parts.push(Part {
                name: notes,
                place: format!("slide {} notes", i + 1),
                xml,
                changed: false,
            });
        }
    }
    Ok(parts)
}

fn parts(zip: &mut Zip<'_>, kind: TextFile) -> Result<Vec<Part>, PatchError> {
    match kind {
        TextFile::Docx => docx_parts(zip),
        TextFile::Pptx => pptx_parts(zip),
    }
}

/// (part, paragraph within it), by the number through the file.
fn index(parts: &[Part], kind: TextFile) -> Result<Vec<(usize, Paragraph)>, PatchError> {
    let mut out = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        out.extend(
            runs::paragraphs(&part.xml, markup(kind))?
                .into_iter()
                .map(|p| (i, p)),
        );
    }
    Ok(out)
}

/// Every paragraph of the file, empty ones included so the numbers hold.
pub fn read_text(bytes: &[u8], kind: TextFile) -> Result<Vec<TextBlock>, PatchError> {
    let mut zip = open(bytes)?;
    let parts = parts(&mut zip, kind)?;
    Ok(index(&parts, kind)?
        .into_iter()
        .enumerate()
        .map(|(n, (part, p))| TextBlock {
            n: n + 1,
            place: parts[part].place.clone(),
            text: p.text,
            style: p.style,
            in_table: p.in_table,
        })
        .collect())
}

/// One thing to do to one paragraph.
enum Step {
    Set(String),
    Find(String, String),
    Insert(String),
    Delete,
}

/// Makes the changes. All of them, or none.
pub fn patch_text(
    bytes: &[u8],
    kind: TextFile,
    changes: &[TextChange],
) -> Result<PatchedText, PatchError> {
    if changes.is_empty() {
        return Err(Refused("there is nothing to change".into()));
    }
    if changes.len() > MAX_TEXT_CHANGES {
        return Err(Refused(format!(
            "at most {MAX_TEXT_CHANGES} changes can be made at a time"
        )));
    }
    let mut zip = open(bytes)?;
    let mut parts = parts(&mut zip, kind)?;
    let original = index(&parts, kind)?;
    let markup = markup(kind);
    let check = |n: usize| -> Result<usize, PatchError> {
        (1..=original.len())
            .contains(&n)
            .then(|| n - 1)
            .ok_or_else(|| Refused(format!("there is no paragraph {n}")))
    };

    let mut steps: Vec<(usize, Step)> = Vec::new();
    for change in changes {
        let length = match change {
            TextChange::Set { text, .. } | TextChange::Insert { text, .. } => text.len(),
            TextChange::Find { replace, .. } => replace.len(),
            TextChange::Delete { .. } => 0,
        };
        if length > MAX_TEXT {
            return Err(Refused("that is too much text for one change".into()));
        }
        match change {
            TextChange::Set { n, text } => steps.push((check(*n)?, Step::Set(text.clone()))),
            TextChange::Insert { after, text } => {
                // Each line is its own paragraph; put in backwards so they end up in order.
                let at = check(*after)?;
                for line in text.lines().rev() {
                    steps.push((at, Step::Insert(line.to_string())));
                }
            }
            TextChange::Delete { n } => steps.push((check(*n)?, Step::Delete)),
            TextChange::Find {
                find,
                replace,
                n,
                all,
            } => {
                if find.is_empty() {
                    return Err(Refused("`find` is empty".into()));
                }
                let only = n.map(check).transpose()?;
                let hits: Vec<usize> = original
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| only.is_none_or(|o| o == *i))
                    .flat_map(|(i, (_, p))| p.text.matches(find.as_str()).map(move |_| i))
                    .collect();
                if hits.is_empty() {
                    return Err(Refused(format!("\"{find}\" is not in the file")));
                }
                if hits.len() > 1 && !*all {
                    let at: Vec<String> =
                        hits.iter().take(8).map(|i| (i + 1).to_string()).collect();
                    return Err(Refused(format!(
                        "\"{find}\" is there {} times (paragraphs {}): name the `paragraph`, or \
                         say `all`",
                        hits.len(),
                        at.join(", ")
                    )));
                }
                let mut seen = hits.clone();
                seen.dedup();
                for i in seen {
                    steps.push((i, Step::Find(find.clone(), replace.clone())));
                }
            }
        }
    }

    // From the last paragraph to the first, so the numbers still to come do not move. Words are
    // changed before a paragraph is added after or taken out.
    steps.sort_by_key(|(at, step)| {
        (
            std::cmp::Reverse(*at),
            match step {
                Step::Set(_) | Step::Find(..) => 0,
                Step::Insert(_) => 1,
                Step::Delete => 2,
            },
        )
    });

    let mut changed = Vec::new();
    let mut heading = false;
    for (at, step) in steps {
        let (part, _) = original[at];
        // Its place within the part, which changes to later paragraphs have not moved.
        let within = at - original.iter().position(|(p, _)| *p == part).unwrap_or(0);
        let now = |xml: &str| -> Result<Paragraph, PatchError> {
            runs::paragraphs(xml, markup)?
                .into_iter()
                .nth(within)
                .ok_or_else(|| Unreadable("a paragraph moved while it was being changed".into()))
        };
        let p = now(&parts[part].xml)?;
        heading |= p
            .style
            .as_deref()
            .is_some_and(|s| s.to_ascii_lowercase().starts_with("heading"));
        let label = format!("{} paragraph {}", parts[part].place, at + 1);
        let xml = &parts[part].xml;
        let next = match &step {
            Step::Set(text) => {
                changed.push(format!(
                    "{label}: \"{}\" -> \"{}\"",
                    short(&p.text),
                    short(text)
                ));
                let mut xml = xml.clone();
                // Last difference first, so the places before it stay where they are.
                for (from, to, with) in runs::differences(&p.text, text).into_iter().rev() {
                    let p = now(&xml)?;
                    xml = runs::replace(&xml, &p, markup, from, to, &with)?;
                }
                xml
            }
            Step::Find(find, replace) => {
                let mut xml = xml.clone();
                // Last match first, so the places before it stay where they are.
                let places: Vec<usize> = p
                    .text
                    .match_indices(find.as_str())
                    .map(|(byte, _)| p.text[..byte].chars().count())
                    .collect();
                for from in places.into_iter().rev() {
                    let p = now(&xml)?;
                    let to = from + find.chars().count();
                    xml = runs::replace(&xml, &p, markup, from, to, replace)?;
                }
                changed.push(format!(
                    "{label}: \"{}\" -> \"{}\"",
                    short(find),
                    short(replace)
                ));
                xml
            }
            Step::Insert(text) => {
                changed.push(format!("added after {label}: \"{}\"", short(text)));
                runs::insert_after(xml, &p, markup, text)?
            }
            Step::Delete => {
                changed.push(format!("removed {label}: \"{}\"", short(&p.text)));
                runs::delete(xml, &p, markup)?
            }
        };
        // What comes out must still be XML.
        parse(&next)?;
        parts[part].changed |= next != parts[part].xml;
        parts[part].xml = next;
    }
    changed.reverse();

    let mut notes = Vec::new();
    if heading && kind == TextFile::Docx && parts.iter().any(|p| p.xml.contains("TOC ")) {
        notes.push(
            "a heading changed: the table of contents shows the old words until it is updated in Word"
                .into(),
        );
    }
    let written: Vec<(String, Option<String>)> = parts
        .into_iter()
        .filter(|p| p.changed)
        .map(|p| (p.name, Some(p.xml)))
        .collect();
    let bytes = rewrite(&mut zip, &written)?;
    Ok(PatchedText {
        bytes,
        changed,
        notes,
    })
}

fn short(text: &str) -> String {
    if text.chars().count() <= 80 {
        text.to_string()
    } else {
        format!("{}...", text.chars().take(80).collect::<String>())
    }
}
