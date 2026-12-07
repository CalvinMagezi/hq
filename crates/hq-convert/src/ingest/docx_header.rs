//! The running header and footer text of a Word file: what the first section prints at the top
//! and bottom of its pages. The body reader leaves them out (they are not in the document body),
//! so the caller that opens a Word file asks for them here, to keep a header and to say that a
//! footer was not kept.

use super::package::{Limits, Package, attr, is, parse_xml, read_rels, resolve_part};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

/// Plain text of the default header and footer of the document's first section. Text only: page
/// number fields and layout are not read. `None` when there is none or it holds no words.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HeaderFooter {
    pub header: Option<String>,
    pub footer: Option<String>,
}

pub fn read_header_footer(bytes: &[u8], limits: &Limits) -> HeaderFooter {
    read(bytes, limits).unwrap_or_default()
}

fn read(bytes: &[u8], limits: &Limits) -> Option<HeaderFooter> {
    let mut pkg = Package::open(bytes, limits).ok()?;
    let max = pkg.nodes_limit();
    let document = pkg.read_text("word/document.xml").ok()??;
    let rels = read_rels(&pkg.read_text("word/_rels/document.xml.rels").ok()??, max);
    let doc = parse_xml(&document, false, max).ok()?;
    let sect = doc.descendants().find(|n| {
        is(*n, W, "sectPr")
            && n.children()
                .any(|c| is(c, W, "headerReference") || is(c, W, "footerReference"))
    })?;
    let mut out = HeaderFooter::default();
    for (tag, slot) in [
        ("headerReference", &mut out.header),
        ("footerReference", &mut out.footer),
    ] {
        let Some(reference) = sect
            .children()
            .find(|c| is(*c, W, tag) && attr(*c, W, "type").unwrap_or("default") == "default")
        else {
            continue;
        };
        let Some(id) = attr(reference, R, "id") else {
            continue;
        };
        let Some((target, false)) = rels.get(id) else {
            continue;
        };
        let Some(xml) = pkg.read_text(&resolve_part("word", target)).ok().flatten() else {
            continue;
        };
        *slot = text_of(&xml, max);
    }
    Some(out)
}

fn text_of(xml: &str, max: u32) -> Option<String> {
    let doc = parse_xml(xml, false, max).ok()?;
    let mut lines = Vec::new();
    for p in doc.descendants().filter(|n| is(*n, W, "p")) {
        let text: String = p
            .descendants()
            .filter(|n| is(*n, W, "t"))
            .filter_map(|n| n.text())
            .collect();
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            lines.push(text);
        }
    }
    let joined = lines.join(" | ");
    (!joined.is_empty()).then(|| joined.chars().take(200).collect())
}
