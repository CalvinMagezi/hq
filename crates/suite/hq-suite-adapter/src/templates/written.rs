//! Written templates: a proposal, a one-pager, a letter and a deck, and the versions a company
//! keeps of them.
//!
//! A template is an ordinary note. Under each heading is either text that is always the same
//! (payment terms, a signature block), which is kept as it is, or only a comment that says what to
//! write there. A company's own version is `Branding/Templates/<name>.md` in its project folder,
//! and it wins over the built-in one of the same name.
//!
//! - `<!-- write: ... -->`: a part to write.
//! - `<!-- optional: ... -->`: a part to write only when there is something real for it.
//! - `<!-- also: Fees, Budget -->`: other headings that mean this part.
//! - `{date}`, `{month}`, `{year}`: today, as a person writes it.

use std::path::Path;

use anyhow::{Context, Result, bail};
use hq_suite_md::{Document, SuiteMeta, frontmatter};

use crate::author::{Kind, NoteStyle};
use crate::quality::DRAFTING;

/// The built-in ones, by name.
const BUILT_IN: &[(&str, &str)] = &[
    ("one-pager", include_str!("one-pager.md")),
    ("proposal", include_str!("proposal.md")),
    ("letter", include_str!("letter.md")),
    ("deck", include_str!("deck.md")),
];
/// The name `deck` had before.
const OLD_DECK: &str = "board-deck";
const MAX_TEMPLATE_BYTES: u64 = 200_000;
/// Company templates offered beside the built-in ones.
const MAX_OWN: usize = 12;

/// A part of a template: its heading (`""` for what comes before the first one) and its text.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Part {
    heading: String,
    /// Other headings that mean this part.
    also: Vec<String>,
    /// What to write, for a part that has to be written.
    write: Option<String>,
    optional: bool,
    /// Text kept as it is.
    text: String,
}

/// A template ready to use.
#[derive(Debug)]
pub struct Written {
    pub kind: Kind,
    /// The look the template asks for; the call's own choices win over it.
    pub style: NoteStyle,
    /// The company note it came from, vault-relative. `None` for a built-in one.
    pub own_note: Option<String>,
    /// Word or PowerPoint files with the template's name beside a company's own templates.
    pub own_files: Vec<String>,
    parts: Vec<Part>,
}

/// A note's text made from a template.
#[derive(Debug, PartialEq, Eq)]
pub struct Filled {
    pub markdown: String,
    /// Parts still to write: the heading, and what belongs there.
    pub to_write: Vec<(String, String)>,
    /// Parts that are only for when there is something real to say.
    pub optional: Vec<(String, String)>,
    /// Headings of standard text the template put in.
    pub added: Vec<String>,
}

/// The names of the built-in written templates.
pub fn names() -> impl Iterator<Item = &'static str> {
    BUILT_IN.iter().map(|(n, _)| *n)
}

/// Templates companies keep that have no built-in version, with the company's slug.
pub fn own_names(vault: &Path) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for brand in hq_convert::brand::discover_brands(vault) {
        let Ok(dir) = own_dir(vault, &brand.slug) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(vault.join(dir)) else {
            continue;
        };
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if let Some(name) = file.strip_suffix(".md").filter(|n| is_name(n))
                && !BUILT_IN.iter().any(|(b, _)| *b == name)
            {
                out.push((name.to_owned(), brand.slug.clone()));
            }
        }
    }
    out.sort();
    out.truncate(MAX_OWN);
    out
}

/// A template's name: short, lowercase letters, digits and hyphens.
fn is_name(name: &str) -> bool {
    (1..=40).contains(&name.len())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// `Notebooks/Projects/<Name>/Branding/Templates`, vault-relative.
fn own_dir(vault: &Path, slug: &str) -> Result<String> {
    let dir = hq_convert::brand::branding_dir(vault, slug)?.join("Templates");
    Ok(dir
        .strip_prefix(vault)
        .context("the brand's folder is outside the vault")?
        .to_string_lossy()
        .replace('\\', "/"))
}

/// The template called `name`, in `brand`'s own version when it keeps one. `None` when there is
/// no written template of that name (it may be a sheet).
pub fn load(vault: &Path, name: &str, brand: Option<&str>) -> Result<Option<Written>> {
    let name = if name == OLD_DECK { "deck" } else { name };
    if !is_name(name) {
        return Ok(None);
    }
    let own = match brand.filter(|b| *b != crate::author::NO_BRAND) {
        Some(slug) => Some(own_dir(vault, slug)?),
        None => None,
    };
    if let Some(dir) = &own {
        let rel = format!("{dir}/{name}.md");
        if let Some(raw) = read_own(vault, &rel)? {
            let mut found = parse(&raw).with_context(|| format!("the template {rel}"))?;
            found.own_files = files_named(vault, dir, name);
            found.own_note = Some(rel);
            return Ok(Some(found));
        }
    }
    let Some((_, raw)) = BUILT_IN.iter().find(|(n, _)| *n == name) else {
        return match own_names(vault).into_iter().find(|(n, _)| n == name) {
            Some((_, slug)) => {
                bail!("`{name}` is a template of {slug}: pass `brand` {slug} with it")
            }
            None => Ok(None),
        };
    };
    let mut found = parse(raw)?;
    if let Some(dir) = &own {
        found.own_files = files_named(vault, dir, name);
    }
    Ok(Some(found))
}

/// A company's template note, when there is one that may be read as part of the vault.
fn read_own(vault: &Path, rel: &str) -> Result<Option<String>> {
    let path = vault.join(rel);
    let Ok(real) = path.canonicalize() else {
        return Ok(None);
    };
    let root = vault.canonicalize()?;
    if !hq_convert::vault_guard::readable_in_vault(&root, &real) {
        bail!("{rel} is not a note HQ may read");
    }
    if std::fs::metadata(&real)?.len() > MAX_TEMPLATE_BYTES {
        bail!("{rel} is too large for a template");
    }
    std::fs::read_to_string(&real)
        .map(Some)
        .with_context(|| format!("{rel} cannot be read"))
}

/// The company's own Word or PowerPoint files whose name starts with the template's.
fn files_named(vault: &Path, dir: &str, name: &str) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(vault.join(dir)) else {
        return Vec::new();
    };
    let mut out: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|f| {
            let f = f.to_lowercase();
            f.starts_with(name) && [".docx", ".pptx", ".xlsx"].iter().any(|e| f.ends_with(e))
        })
        .map(|f| format!("{dir}/{f}"))
        .collect();
    out.sort();
    out
}

fn parse(raw: &str) -> Result<Written> {
    let doc = Document::parse(raw);
    let front = doc.frontmatter();
    let (meta, problems) = SuiteMeta::read(front);
    if let Some(p) = problems.first() {
        bail!("`{}`: {}", p.key, p.message);
    }
    let kind = match frontmatter::get(front, hq_suite_md::meta::KEY_KIND).as_deref() {
        None | Some("doc") => Kind::Doc,
        Some("slides") => Kind::Slides,
        Some(other) => bail!("a template is a doc or slides, not `{other}`"),
    };
    let today = |s: String| dated(&s);
    Ok(Written {
        kind,
        style: NoteStyle {
            accent: None,
            brand: None,
            toc: meta.toc.unwrap_or(false),
            header: meta.header.map(today),
            cover: meta.cover.map(today),
            layout: meta.layout,
        },
        own_note: None,
        own_files: Vec::new(),
        parts: split(raw.strip_prefix(front).unwrap_or(raw))
            .into_iter()
            .map(|(heading, text)| part(heading, &text))
            .collect(),
    })
}

/// Today's date in the places a template asks for it.
fn dated(text: &str) -> String {
    let now = chrono::Local::now();
    text.replace("{date}", &now.format("%-d %B %Y").to_string())
        .replace("{month}", &now.format("%B %Y").to_string())
        .replace("{year}", &now.format("%Y").to_string())
}

/// The text before the first `## ` heading (under `""`), then each heading with its text. A `# `
/// title is dropped, and a line inside a code fence is never a heading.
fn split(body: &str) -> Vec<(String, String)> {
    let mut out = vec![(String::new(), String::new())];
    let mut fenced = false;
    for line in body.lines() {
        let start = line.trim_start();
        if start.starts_with("```") || start.starts_with("~~~") {
            fenced = !fenced;
        }
        if !fenced && let Some(h) = line.strip_prefix("## ") {
            out.push((h.trim().to_owned(), String::new()));
            continue;
        }
        if !fenced && line.starts_with("# ") && out.len() == 1 && out[0].1.trim().is_empty() {
            continue;
        }
        if let Some((_, text)) = out.last_mut() {
            text.push_str(line);
            text.push('\n');
        }
    }
    for (_, text) in &mut out {
        *text = text.trim().to_owned();
    }
    out
}

fn part(heading: String, text: &str) -> Part {
    let mut out = Part {
        heading,
        ..Part::default()
    };
    let mut kept = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("<!--") {
        let Some(end) = rest[at..].find("-->") else {
            break;
        };
        let comment = rest[at + 4..at + end].trim();
        let said = |word: &str| {
            comment
                .strip_prefix(word)
                .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        };
        kept.push_str(&rest[..at]);
        if let Some(what) = said("write:") {
            out.write = Some(what);
        } else if let Some(what) = said("optional:") {
            (out.write, out.optional) = (Some(what), true);
        } else if let Some(names) = said("also:") {
            out.also = names.split(',').map(plain).collect();
        } else {
            // A slide's layout or notes.
            kept.push_str(&rest[at..at + end + 3]);
        }
        rest = &rest[at + end + 3..];
    }
    kept.push_str(rest);
    out.text = dated(kept.trim());
    if !out.text.is_empty() && !out.heading.is_empty() {
        out.write = None;
    }
    out
}

/// A heading as it is compared: lowercase words, with no number before them.
fn plain(heading: &str) -> String {
    let words: String = heading
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    words
        .split_whitespace()
        .skip_while(|w| w.chars().all(|c| c.is_ascii_digit()))
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

impl Part {
    fn is(&self, heading: &str) -> bool {
        let heading = plain(heading);
        plain(&self.heading) == heading || self.also.contains(&heading)
    }

    /// Where this part is in a note split into parts.
    fn place_in(&self, have: &[(String, String)]) -> Option<usize> {
        if self.is_lead() {
            return None;
        }
        have.iter().position(|(h, _)| self.is(h))
    }

    fn is_lead(&self) -> bool {
        self.heading.is_empty()
    }

    /// What to call it when it is still to be written.
    fn named(&self) -> String {
        if self.is_lead() {
            "(the opening)".into()
        } else {
            self.heading.clone()
        }
    }
}

fn section(heading: &str, text: &str) -> String {
    match (heading, text) {
        ("", text) => text.to_owned(),
        (h, "") => format!("## {h}"),
        (h, text) => format!("## {h}\n\n{text}"),
    }
}

impl Written {
    /// The note with every part that must be written marked `_drafting_`, to be filled in one
    /// `office_edit` at a time.
    pub fn outline(&self) -> Filled {
        let mut out = Filled {
            markdown: String::new(),
            to_write: Vec::new(),
            optional: Vec::new(),
            added: Vec::new(),
        };
        let mut sections = Vec::new();
        for p in &self.parts {
            let entry = p.write.clone().map(|w| (p.named(), w));
            match entry {
                Some(entry) if p.optional => out.optional.push(entry),
                Some(entry) => {
                    let mark = format!("_{DRAFTING}_");
                    let text = [p.text.as_str(), &mark].join("\n\n");
                    sections.push(section(&p.heading, text.trim()));
                    out.to_write.push(entry);
                }
                None if p.is_lead() && p.text.is_empty() => {}
                None => {
                    sections.push(section(&p.heading, &p.text));
                    if !p.is_lead() {
                        out.added.push(p.heading.clone());
                    }
                }
            }
        }
        out.markdown = sections.join("\n\n");
        out
    }

    /// `content` with the template's standard text put in where the template has it. The content's
    /// own words and order are never changed: a part it already has, under this name or another
    /// that means the same, is left as written. What the template expects and the content lacks is
    /// listed, not left as a hole in the note.
    pub fn fill(&self, content: &str) -> Filled {
        let mut have = split(content);
        let mut out = Filled {
            markdown: String::new(),
            to_write: Vec::new(),
            optional: Vec::new(),
            added: Vec::new(),
        };
        // Slide headings are sentences, so a deck's own slides are never matched by name.
        let named = self.kind != Kind::Slides;
        for (i, p) in self.parts.iter().enumerate() {
            if p.is_lead() {
                if let (true, Some(what)) = (have[0].1.is_empty(), &p.write) {
                    out.to_write.push((p.named(), what.clone()));
                }
                have[0].1 = opened(&p.text, &have[0].1);
                continue;
            }
            if p.place_in(&have).is_some() {
                continue;
            }
            if let Some(what) = &p.write {
                if named {
                    let list = if p.optional {
                        &mut out.optional
                    } else {
                        &mut out.to_write
                    };
                    list.push((p.named(), what.clone()));
                }
                continue;
            }
            let at = self.place_for(i, &have);
            have.insert(at, (p.heading.clone(), p.text.clone()));
            out.added.push(p.heading.clone());
        }
        out.markdown = have
            .iter()
            .map(|(h, t)| section(h, t))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        out
    }

    /// Where standard part `i` goes among the parts the note has: before the next part of the
    /// template that is there, else after the one it follows, else last (first, when the template
    /// opens with it).
    fn place_for(&self, i: usize, have: &[(String, String)]) -> usize {
        if let Some(at) = self.parts[i + 1..].iter().find_map(|p| p.place_in(have)) {
            return at;
        }
        let mut before = self.parts[..i].iter().rev().filter(|p| !p.is_lead());
        let Some(last) = before.find(|p| !p.optional || p.place_in(have).is_some()) else {
            return 1;
        };
        last.place_in(have).map_or(have.len(), |at| at + 1)
    }
}

/// The content's opening after the template's own (`{date}` of a letter), unless it already says
/// the same or has a date of its own.
fn opened(standard: &str, opening: &str) -> String {
    let same =
        opening.contains(standard) || (is_date(standard) && opening.lines().take(6).any(has_date));
    if standard.is_empty() || same {
        opening.to_owned()
    } else {
        format!("{standard}\n\n{opening}").trim().to_owned()
    }
}

fn is_date(line: &str) -> bool {
    !line.contains('\n') && line.split_whitespace().count() <= 4 && has_date(line)
}

/// Whether a line has a year and a month in it, in words or figures.
fn has_date(line: &str) -> bool {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let words: Vec<String> = line
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let number = |w: &String| w.parse::<u32>().ok();
    let year = words
        .iter()
        .any(|w| w.len() == 4 && number(w).is_some_and(|n| (1990..2100).contains(&n)));
    let month = words
        .iter()
        .any(|w| MONTHS.iter().any(|m| w.starts_with(m)));
    let figures = words.iter().filter(|w| number(w).is_some()).count() >= 3;
    year && (month || figures) && words.len() <= 8
}

#[cfg(test)]
#[path = "written_tests.rs"]
mod tests;
