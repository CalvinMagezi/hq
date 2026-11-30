//! Looks at every XML part of an `.xlsx` before calamine opens it.
//!
//! calamine sizes memory and indexes from numbers in the file: `uniqueCount` on the shared strings
//! (a `reserve`), `si` on a shared formula (a `resize`), and cell and range references (unchecked
//! arithmetic). A file of one kilobyte can make any of them abort the process, and an abort cannot
//! be caught. So nothing reaches calamine until this scan, which only streams and never allocates
//! from file content, has bounded each of them. It also judges parts by their content types and
//! relationship types, not only their names, because a part name is arbitrary.
//!
//! Every `.xml` and `.rels` part is read by entry, whatever its name, so a part cannot hide by
//! being called something else, and two parts that share a name are both seen.

use std::collections::HashSet;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use super::package::Package;
use super::sheet_formulas::{FormulaCaps, FormulaReadError};

/// Excel itself stops at 64,000 cell formats; each of these builds a heap object in calamine.
const MAX_STYLE_ITEMS: usize = 65_536;
/// Row and column text of a real cell (`XFD1048576`) fits in this; anything longer is not one.
const MAX_LETTERS: usize = 3;
const MAX_DIGITS: usize = 7;

/// Parts that mean code, other files or objects, from the lowercased, slash-normalised name.
pub(super) fn refused_part(n: &str) -> Option<FormulaReadError> {
    if n.contains("vbaproject") || n.starts_with("xl/macrosheets/") {
        Some(FormulaReadError::Macros)
    } else if n.starts_with("xl/externallinks/") {
        Some(FormulaReadError::ExternalLinks)
    } else if n.starts_with("xl/embeddings/")
        || n.starts_with("xl/activex/")
        || n.starts_with("xl/ole")
        || n == "xl/connections.xml"
        || n.contains("customui")
    {
        Some(FormulaReadError::EmbeddedObjects)
    } else {
        None
    }
}

fn content_type_error(ct: &str) -> Option<FormulaReadError> {
    let c = ct.to_ascii_lowercase();
    if c.contains("vbaproject") || c.contains("macroenabled") || c.contains("macrosheet") {
        Some(FormulaReadError::Macros)
    } else if c.contains("externallink") {
        Some(FormulaReadError::ExternalLinks)
    } else if c.contains("oleobject")
        || c.contains("activex")
        || c.contains("controlproperties")
        || c.contains("spreadsheetml.connections")
        || c.ends_with("officedocument.package")
    {
        Some(FormulaReadError::EmbeddedObjects)
    } else {
        None
    }
}

fn relationship_type_error(ty: &str) -> Option<FormulaReadError> {
    let last = ty.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
    match last.as_str() {
        "vbaproject" | "vbaprojectsignature" | "macrosheet" => Some(FormulaReadError::Macros),
        "externallink" | "externallinkpath" => Some(FormulaReadError::ExternalLinks),
        "oleobject"
        | "package"
        | "control"
        | "activexcontrol"
        | "activexcontrolbinary"
        | "connections"
        | "customui" => Some(FormulaReadError::EmbeddedObjects),
        _ => None,
    }
}

/// `(row, column)` of a reference such as `B12` as plain numbers, only for a shape that cannot
/// overflow the arithmetic calamine does on it: up to three letters, then one to seven digits.
fn reference(s: &str) -> Option<(u32, u32)> {
    let b = s.as_bytes();
    let letters = b.iter().take_while(|c| c.is_ascii_alphabetic()).count();
    let digits = &b[letters..];
    if letters > MAX_LETTERS
        || digits.is_empty()
        || digits.len() > MAX_DIGITS
        || !digits.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    let col = b[..letters].iter().fold(0u32, |a, c| {
        a * 26 + u32::from(c.to_ascii_uppercase() - b'A') + 1
    });
    let row = digits
        .iter()
        .fold(0u32, |a, c| a * 10 + u32::from(c - b'0'));
    Some((row, col))
}

/// One cell or `A1:B2`, with the end not before the start (calamine subtracts them unchecked).
fn range_ok(s: &str) -> bool {
    let mut parts = s.split(':');
    let (Some(a), b, None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    let Some(start) = reference(a) else {
        return false;
    };
    match b {
        None => true,
        Some(b) => reference(b).is_some_and(|end| end.0 >= start.0 && end.1 >= start.1),
    }
}

/// Checks a number the way calamine reads one (an optional sign, then digits): over `limit`, or too
/// long to be compared, is refused. Text that does not start like a number is ignored by calamine.
fn number_within(v: &str, limit: usize) -> Result<(), FormulaReadError> {
    let t = v.trim().trim_start_matches(['+', '-']);
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return Ok(());
    }
    let ok = digits <= 18 && t[..digits].parse::<u64>().is_ok_and(|n| n <= limit as u64);
    if ok {
        Ok(())
    } else {
        Err(FormulaReadError::TooLarge)
    }
}

/// A repeated attribute is refused: calamine keeps the last one, so checking the first would
/// let the second through unseen.
fn attr(e: &BytesStart<'_>, key: &str) -> Result<Option<String>, FormulaReadError> {
    let mut found = None;
    for a in e.attributes().with_checks(false) {
        let a = a.map_err(|_| FormulaReadError::Malformed)?;
        if a.key.as_ref() == key && found.replace(a.value.into_owned()).is_some() {
            return Err(FormulaReadError::Malformed);
        }
    }
    Ok(found)
}

#[derive(Default)]
struct Counts {
    si: usize,
    xf: usize,
    font: usize,
    fill: usize,
    border: usize,
    num_fmt: usize,
    dxf: usize,
}

fn bump(n: &mut usize, limit: usize) -> Result<(), FormulaReadError> {
    *n += 1;
    if *n > limit {
        Err(FormulaReadError::TooLarge)
    } else {
        Ok(())
    }
}

fn element(
    e: &BytesStart<'_>,
    caps: &FormulaCaps,
    counts: &mut Counts,
) -> Result<(), FormulaReadError> {
    let name = e.local_name();
    match name.as_ref() {
        "sst" => {
            for k in ["count", "uniqueCount"] {
                if let Some(v) = attr(e, k)? {
                    number_within(&v, caps.max_cells)?;
                }
            }
        }
        "si" => bump(&mut counts.si, caps.max_cells)?,
        "xf" => bump(&mut counts.xf, MAX_STYLE_ITEMS)?,
        "font" => bump(&mut counts.font, MAX_STYLE_ITEMS)?,
        "fill" => bump(&mut counts.fill, MAX_STYLE_ITEMS)?,
        "border" => bump(&mut counts.border, MAX_STYLE_ITEMS)?,
        "numFmt" => bump(&mut counts.num_fmt, MAX_STYLE_ITEMS)?,
        "dxf" => bump(&mut counts.dxf, MAX_STYLE_ITEMS)?,
        "c" | "row" => {
            if let Some(r) = attr(e, "r")?
                && reference(&r).is_none()
            {
                return Err(FormulaReadError::Malformed);
            }
        }
        "dimension" | "mergeCell" | "table" => {
            if let Some(r) = attr(e, "ref")?
                && !range_ok(&r)
            {
                return Err(FormulaReadError::Malformed);
            }
        }
        "f" => {
            if let Some(si) = attr(e, "si")? {
                number_within(&si, caps.max_cells)?;
            }
            if let Some(r) = attr(e, "ref")?
                && !range_ok(&r)
            {
                return Err(FormulaReadError::Malformed);
            }
        }
        "Default" | "Override" => {
            if let Some(ct) = attr(e, "ContentType")?
                && let Some(err) = content_type_error(&ct)
            {
                return Err(err);
            }
        }
        "Relationship" => {
            let ty = attr(e, "Type")?.unwrap_or_default();
            if let Some(err) = relationship_type_error(&ty) {
                return Err(err);
            }
            if attr(e, "TargetMode")?.is_some_and(|m| m.eq_ignore_ascii_case("external")) {
                return Err(FormulaReadError::ExternalLinks);
            }
            let last = ty.rsplit('/').next().unwrap_or("").to_ascii_lowercase();
            // calamine reads these by path, so the path has to be one this scan has read.
            if matches!(
                last.as_str(),
                "officedocument" | "worksheet" | "chartsheet" | "dialogsheet"
            ) && !attr(e, "Target")?
                .unwrap_or_default()
                .to_ascii_lowercase()
                .ends_with(".xml")
            {
                return Err(FormulaReadError::Malformed);
            }
        }
        _ => {}
    }
    Ok(())
}

fn scan_xml(bytes: &[u8], caps: &FormulaCaps) -> Result<(), FormulaReadError> {
    // UTF-16 (with or without a byte order mark) is read differently by each reader: refuse it.
    if bytes.starts_with(&[0xFF, 0xFE])
        || bytes.starts_with(&[0xFE, 0xFF])
        || bytes.get(1) == Some(&0)
        || bytes.first() == Some(&0)
    {
        return Err(FormulaReadError::Malformed);
    }
    let mut reader = Reader::from_reader(bytes);
    let mut buf = Vec::new();
    let mut counts = Counts::default();
    loop {
        buf.clear();
        match reader
            .read_event_into(&mut buf)
            .map_err(|_| FormulaReadError::Malformed)?
        {
            Event::Eof => return Ok(()),
            Event::DocType(_) => return Err(FormulaReadError::Malformed),
            Event::Decl(d) => {
                if let Some(enc) = d.encoding() {
                    let enc = enc.map_err(|_| FormulaReadError::Malformed)?;
                    if !matches!(
                        enc.to_ascii_lowercase().as_str(),
                        "utf-8" | "utf8" | "us-ascii" | "ascii"
                    ) {
                        return Err(FormulaReadError::Malformed);
                    }
                }
            }
            Event::Start(e) | Event::Empty(e) => element(&e, caps, &mut counts)?,
            _ => {}
        }
    }
}

/// Reads every part once. Order of refusals: a part name first, then what is inside.
pub(super) fn scan(pkg: &mut Package<'_>, caps: &FormulaCaps) -> Result<(), FormulaReadError> {
    let too_large_or_bad = |e| match e {
        crate::types::ConvertError::TooLarge(_) => FormulaReadError::TooLarge,
        _ => FormulaReadError::Malformed,
    };
    let mut seen = HashSet::new();
    for i in 0..pkg.entry_count() {
        let (name, bytes) = pkg.read_entry(i).map_err(too_large_or_bad)?;
        let n = name.replace('\\', "/").to_ascii_lowercase();
        if let Some(e) = refused_part(&n) {
            return Err(e);
        }
        if !seen.insert(n.clone()) {
            return Err(FormulaReadError::Malformed);
        }
        if n.ends_with(".xml") || n.ends_with(".rels") {
            scan_xml(&bytes, caps)?;
        }
    }
    Ok(())
}
