//! The brand parts of a PDF or page picture, as Typst markup laid over the plain preamble: the
//! logo in the page header, the title, the cover and the table colours. The sizes come from the
//! Word writer, so the two files look the same on paper.

use std::fmt::Write as _;

use crate::brand_look::BrandLook;
use crate::docx_brand::{COVER_LOGO, HEADER_LOGO, LOGO_GAP, LOGO_TOP, RULE_WIDTH};
use crate::theme::Theme;
use crate::typst_markup::{PageMode, literal};

/// The name the logo has inside the engine.
pub(crate) const LOGO_FILE: &str = "brand-logo.png";

fn logo(brand: &BrandLook, (width, height): (f64, f64)) -> Option<(String, f64)> {
    let (w, h) = brand.logo.as_ref()?.fit_cm(width, height);
    let alt = literal(&format!("{} logo", brand.name));
    Some((
        format!("image({}, width: {w:.3}cm, alt: {alt})", literal(LOGO_FILE)),
        h,
    ))
}

/// Page header and tables. Comes after the preamble, so it wins over it.
pub(crate) fn set_up(theme: &Theme, brand: &BrandLook, mode: PageMode) -> String {
    let mut out = String::new();
    if mode == PageMode::Paged
        && let Some((image, h)) = logo(brand, HEADER_LOGO)
    {
        let text = theme.header_line().map_or_else(
            || "[]".to_owned(),
            |t| format!("text(size: 8pt, fill: luma(120), {})", literal(&t)),
        );
        let top = LOGO_TOP + h + LOGO_GAP;
        let _ = writeln!(
            out,
            "#set page(margin: (top: {top:.3}cm), header-ascent: {LOGO_GAP}cm, header: grid(columns: (auto, 1fr), align: (left + bottom, right + bottom), {image}, {text}))"
        );
    }
    let _ = writeln!(
        out,
        "#set table(stroke: (x: none, y: 0.5pt + luma(215)), fill: (x, y) => if y == 0 {{ accent }} else if calc.even(y) {{ rgb(\"#{}\") }})",
        brand.band
    );
    out.push_str(
        "#show table.cell.where(y: 0): it => { set text(fill: white); show link: set text(fill: white); it }\n",
    );
    out
}

/// The title block, or the cover page when the note has one.
pub(crate) fn opening(title: &str, theme: &Theme, brand: &BrandLook, mode: PageMode) -> String {
    let side = if brand.centered { "center" } else { "left" };
    let rule = brand.title_rule.as_ref().map_or_else(String::new, |c| {
        format!(
            "  #block(below: 0pt, line(length: {RULE_WIDTH}cm, stroke: 1.5pt + rgb(\"#{c}\")))\n"
        )
    });
    let title = |size: u32| {
        format!(
            "  #block(below: 0.9em)[#set par(leading: 0.2em)\n#text(size: {size}pt, weight: \"bold\", fill: rgb({}), bottom-edge: \"descender\", {})]\n",
            literal(&theme.title_color()),
            literal(title)
        )
    };
    let mut out = String::new();
    if theme.cover.is_some() && mode == PageMode::Paged {
        let _ = writeln!(
            out,
            "#page(header: none, footer: none)[\n  #set align({side})"
        );
        if let Some((image, _)) = logo(brand, COVER_LOGO) {
            let _ = writeln!(out, "  #{image}");
        }
        let _ = write!(out, "  #v(1fr)\n{}{rule}  #v(14pt)\n", title(34));
        for line in theme.cover_lines() {
            let _ = writeln!(
                out,
                "  #block(below: 0.9em, text(size: 14pt, fill: luma(90), {}))",
                literal(&line)
            );
        }
        out.push_str("  #v(2fr)\n]\n\n");
        return out;
    }
    if mode == PageMode::Single
        && let Some((image, _)) = logo(brand, HEADER_LOGO)
    {
        let _ = writeln!(out, "#block(below: 1.2em, {image})");
    }
    let _ = write!(
        out,
        "#block(width: 100%, below: 1.6em)[\n  #set align({side})\n{}{rule}]\n\n",
        title(24)
    );
    out
}
