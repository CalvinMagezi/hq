//! What a Word file or deck does to look as it does that its Markdown cannot hold, so that
//! whoever opens it to change it can be told before a new file replaces the old one.
//!
//! Only what the file really has is named: a plain document brings no warning, so a warning stays
//! worth reading.

use super::package::{Limits, Package, parse_xml, text_of};
use super::sniff::Kind;

/// A picture narrower than this (in EMU, about 5.5 inches) will grow to the width of the page.
const FULL_WIDTH_EMU: u64 = 5_000_000;
/// Slides read before stopping: one designed slide is enough to say the deck is designed.
const MAX_SLIDES: usize = 200;

/// One line for each thing about the look of a `.docx` or `.pptx` that will not be in a file made
/// again from its note. Empty for other kinds and for a file that cannot be read.
pub fn look_losses(bytes: &[u8], kind: Kind, limits: &Limits) -> Vec<String> {
    let Ok(mut pkg) = Package::open(bytes, limits) else {
        return Vec::new();
    };
    match kind {
        Kind::Docx => document(&mut pkg),
        Kind::Pptx => deck(&mut pkg),
        _ => Vec::new(),
    }
}

fn document(pkg: &mut Package<'_>) -> Vec<String> {
    let max = pkg.nodes_limit();
    let Ok(Some(bytes)) = pkg.read("word/document.xml") else {
        return Vec::new();
    };
    let text = text_of(bytes);
    let Ok(xml) = parse_xml(&text, false, max) else {
        return Vec::new();
    };
    let (mut styled, mut narrow) = (false, 0usize);
    for n in xml.descendants().filter(|n| n.is_element()) {
        let value = |name: &str| n.attributes().find(|a| a.name() == name).map(|a| a.value());
        match n.tag_name().name() {
            "color" => {
                styled |= value("val").is_some_and(|v| v != "auto" && v != "000000");
            }
            "rFonts" | "highlight" => styled = true,
            "extent" => {
                if value("cx")
                    .and_then(|v| v.parse::<u64>().ok())
                    .is_some_and(|cx| cx < FULL_WIDTH_EMU)
                {
                    narrow += 1;
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    if styled {
        out.push(
            "fonts, text colours and highlighting set in the file are not carried".to_string(),
        );
    }
    if narrow > 0 {
        out.push(format!(
            "{narrow} picture{} narrower than the page will be shown at the width of the page",
            if narrow == 1 { "" } else { "s" }
        ));
    }
    out
}

fn deck(pkg: &mut Package<'_>) -> Vec<String> {
    let max = pkg.nodes_limit();
    let slides: Vec<String> = pkg
        .names()
        .iter()
        .filter(|n| n.starts_with("ppt/slides/slide") && n.ends_with(".xml"))
        .take(MAX_SLIDES)
        .cloned()
        .collect();
    for name in slides {
        let Ok(Some(bytes)) = pkg.read(&name) else {
            continue;
        };
        let text = text_of(bytes);
        let Ok(xml) = parse_xml(&text, false, max) else {
            continue;
        };
        // A background, a grouped or joined shape, or a box that is no placeholder of the
        // layout: somebody placed things by hand.
        let designed =
            xml.descendants()
                .filter(|n| n.is_element())
                .any(|n| match n.tag_name().name() {
                    "bg" | "grpSp" | "cxnSp" => true,
                    "sp" => !n.descendants().any(|d| d.tag_name().name() == "ph"),
                    _ => false,
                });
        if designed {
            return vec![
                "the deck's design (where things sit, colours, fonts, shapes and backgrounds) is not carried: HQ lays the slides out again. Keep the original if its look matters"
                    .to_string(),
            ];
        }
    }
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::super::testutil::zip_of;
    use super::*;

    fn look(part: &str, xml: &str, kind: Kind) -> Vec<String> {
        look_losses(
            &zip_of(&[(part, xml.as_bytes().to_vec())]),
            kind,
            &Limits::default(),
        )
    }

    #[test]
    fn a_plain_document_brings_no_warning_and_a_styled_one_says_what_goes() {
        let plain = r#"<w:document xmlns:w="w"><w:r><w:color w:val="auto"/><w:t>hi</w:t></w:r></w:document>"#;
        assert!(look("word/document.xml", plain, Kind::Docx).is_empty());
        let styled = r#"<w:document xmlns:w="w" xmlns:wp="wp"><w:r><w:color w:val="C00000"/></w:r><wp:extent cx="1371600" cy="10"/></w:document>"#;
        let found = look("word/document.xml", styled, Kind::Docx);
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found[0].contains("colours") && found[1].contains("1 picture narrower"));
    }

    #[test]
    fn a_deck_of_layout_placeholders_is_quiet_and_a_hand_placed_box_is_not() {
        let plain =
            r#"<p:sld xmlns:p="p"><p:sp><p:nvPr><p:ph type="title"/></p:nvPr></p:sp></p:sld>"#;
        assert!(look("ppt/slides/slide1.xml", plain, Kind::Pptx).is_empty());
        let placed = r#"<p:sld xmlns:p="p"><p:sp><p:txBody/></p:sp></p:sld>"#;
        let found = look("ppt/slides/slide1.xml", placed, Kind::Pptx);
        assert!(found[0].contains("design"), "{found:?}");
    }
}
