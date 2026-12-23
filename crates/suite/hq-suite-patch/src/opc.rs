//! What the three editors share: reading parts of an Office file with a cap, finding places in
//! their XML, and writing the package again with only the named parts changed.

use std::io::{Cursor, Read, Write};

use roxmltree::{Document, Node, ParsingOptions};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::PatchError::{self, Unreadable};

/// Largest part that is read to be changed, unpacked.
const MAX_PART_BYTES: u64 = 64 * 1024 * 1024;
/// Most parts a package may hold.
const MAX_ENTRIES: usize = 20_000;

pub(crate) type Zip<'a> = ZipArchive<Cursor<&'a [u8]>>;

pub(crate) fn open(bytes: &[u8]) -> Result<Zip<'_>, PatchError> {
    let zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| Unreadable(e.to_string()))?;
    if zip.len() > MAX_ENTRIES {
        return Err(Unreadable("it holds too many parts".into()));
    }
    Ok(zip)
}

pub(crate) fn read_part(zip: &mut Zip<'_>, name: &str) -> Result<Option<String>, PatchError> {
    let Ok(file) = zip.by_name(name) else {
        return Ok(None);
    };
    if file.size() > MAX_PART_BYTES {
        return Err(Unreadable(format!("`{name}` is too large")));
    }
    let mut out = Vec::new();
    file.take(MAX_PART_BYTES + 1)
        .read_to_end(&mut out)
        .map_err(|e| Unreadable(e.to_string()))?;
    if out.len() as u64 > MAX_PART_BYTES {
        return Err(Unreadable(format!("`{name}` is too large")));
    }
    String::from_utf8(out)
        .map(Some)
        .map_err(|_| Unreadable(format!("`{name}` is not UTF-8")))
}

pub(crate) fn need(zip: &mut Zip<'_>, name: &str) -> Result<String, PatchError> {
    read_part(zip, name)?.ok_or_else(|| Unreadable(format!("it has no `{name}`")))
}

pub(crate) fn parse(xml: &str) -> Result<Document<'_>, PatchError> {
    let options = ParsingOptions {
        nodes_limit: 8_000_000,
        ..ParsingOptions::default()
    };
    Document::parse_with_options(xml, options).map_err(|e| Unreadable(e.to_string()))
}

pub(crate) fn named<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children()
        .find(|c| c.is_element() && c.tag_name().name() == name)
}

pub(crate) fn all<'a, 'i>(
    d: &'a Document<'i>,
    name: &'static str,
) -> impl Iterator<Item = Node<'a, 'i>> {
    d.descendants()
        .filter(move |n| n.is_element() && n.tag_name().name() == name)
}

/// A part's path from a relationship target written beside `base` (`xl/worksheets`).
pub(crate) fn resolve(base: &str, target: &str) -> String {
    if let Some(rooted) = target.strip_prefix('/') {
        return rooted.to_string();
    }
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for seg in target.split('/') {
        match seg {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            other => parts.push(other),
        }
    }
    parts.join("/")
}

pub(crate) fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\t' | '\n' => out.push(c),
            c if (c as u32) < 0x20 || c == '\u{fffe}' || c == '\u{ffff}' => {}
            c => out.push(c),
        }
    }
    out
}

/// The element's own prefix, as written: `x:` for `<x:row ...>`.
pub(crate) fn prefix_of<'a>(xml: &'a str, n: Node<'_, '_>) -> &'a str {
    let tag = &xml[n.range().start + 1..n.range().end];
    let end = tag
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .unwrap_or(tag.len());
    tag[..end].find(':').map_or("", |i| &tag[..=i])
}

/// `element` (as written) with `child` put at `at` bytes into it, or as its only child when it
/// closes itself.
pub(crate) fn open_and_insert(element: &str, child: &str, at: Option<usize>) -> String {
    let name_end = element[1..]
        .find(|c: char| c.is_whitespace() || c == '/' || c == '>')
        .map_or(element.len(), |i| i + 1);
    let name = &element[1..name_end];
    if let Some(open) = element.strip_suffix("/>") {
        return format!("{open}>{child}</{name}>");
    }
    let at = at.unwrap_or_else(|| element.rfind("</").unwrap_or(element.len()));
    format!("{}{child}{}", &element[..at], &element[at..])
}

/// The package with the parts in `written` replaced (`None` drops one). Every other part is
/// copied as it was, still compressed.
pub(crate) fn rewrite(
    zip: &mut Zip<'_>,
    written: &[(String, Option<String>)],
) -> Result<Vec<u8>, PatchError> {
    let pack = |e: &dyn std::fmt::Display| Unreadable(e.to_string());
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let file = zip.by_index_raw(i).map_err(|e| pack(&e))?;
        let name = file.name().map_err(|e| pack(&e))?.into_owned();
        match written.iter().find(|(n, _)| *n == name) {
            None => out.raw_copy_file(file).map_err(|e| pack(&e))?,
            Some((_, None)) => {}
            Some((_, Some(xml))) => {
                out.start_file(name, SimpleFileOptions::default())
                    .map_err(|e| pack(&e))?;
                out.write_all(xml.as_bytes()).map_err(|e| pack(&e))?;
            }
        }
    }
    Ok(out.finish().map_err(|e| pack(&e))?.into_inner())
}
