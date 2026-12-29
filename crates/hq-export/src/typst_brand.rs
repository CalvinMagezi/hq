//! The brand parts of a PDF or page picture, as Typst markup laid over the plain preamble: the
//! logo in the page header, the title, the cover and the table colours. The sizes come from the
//! Word writer, so the two files look the same on paper.

use std::fmt::Write as _;

use crate::brand_look::BrandLook;
use crate::docx_brand::{COVER_LOGO, HEADER_LOGO, LETTER_LOGO, LOGO_GAP, LOGO_TOP, RULE_WIDTH};
use crate::layout::Layout;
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

/// The sizes and footer of a letter or a one-pager. Comes after the preamble, so it wins over it.
pub(crate) fn page_layout(theme: &Theme, mode: PageMode) -> String {
    let mut out = String::new();
    if theme.layout == Layout::Letter {
        out.push_str("#set par(leading: 0.75em, spacing: 1.45em)\n");
    }
    match theme.layout {
        Layout::Document => {}
        Layout::Letter if mode == PageMode::Paged => {
            let _ = writeln!(
                out,
                "#set page(footer: context {{ set text(size: 8pt, fill: luma(120)); [#{} #h(1fr) #if counter(page).get().first() > 1 {{ counter(page).display() }}] }})",
                literal(&theme.footer)
            );
        }
        Layout::Letter => {}
        Layout::OnePager => {
            let sizes = theme.layout.sizes();
            let pt = |half: usize| half as f64 / 2.0;
            // As far apart as Word sets the lines of the same font, so what fits a page here fits
            // one there. A brand's font is often a tall one.
            let lead = if theme.font.is_some() { 0.82 } else { 0.62 };
            let _ = writeln!(
                out,
                "#set text(size: {}pt)\n#set par(leading: {lead}em, spacing: {}em)\n#set list(spacing: {}em)\n#set enum(spacing: {}em)\n#show heading: set block(above: 1.5em, below: 0.85em)",
                pt(sizes.body),
                lead + 0.4,
                lead + 0.15,
                lead + 0.15
            );
            for (level, half) in sizes.headings.iter().take(3).enumerate() {
                let _ = writeln!(
                    out,
                    "#show heading.where(level: {}): set text(size: {}pt)",
                    level + 1,
                    pt(*half)
                );
            }
            if mode == PageMode::Paged {
                let _ = writeln!(
                    out,
                    "#set page(margin: (bottom: 17mm), footer: align(center, text(size: 8pt, fill: luma(120), {})))",
                    literal(&theme.foot_line())
                );
            }
        }
    }
    out
}

/// The head of a letter's first page, drawn from the top edge as the Word file has it, and the
/// room it takes from the text.
pub(crate) fn letterhead(theme: &Theme, brand: &BrandLook, mode: PageMode) -> String {
    let mark = logo(brand, LETTER_LOGO).map_or_else(
        || {
            format!(
                "text(size: 16pt, weight: \"bold\", fill: rgb({}), {})",
                literal(&theme.title_color()),
                literal(&brand.name)
            )
        },
        |(image, _)| image,
    );
    let reach = joined_lines(&brand.contact);
    let color = brand.title_rule.as_ref().unwrap_or(&brand.main);
    let mut out = format!(
        "#let letterhead = block(width: 100%, {{ set par(leading: 0.45em); grid(columns: (auto, 1fr), align: (left + bottom, right + bottom), {mark}, text(size: 8.5pt, fill: luma(85), {reach})); v(6pt, weak: true); line(length: 100%, stroke: 0.75pt + rgb(\"#{color}\")) }})\n"
    );
    if mode == PageMode::Single {
        out.push_str("#letterhead\n#v(1em)\n\n");
        return out;
    }
    let top = top_margin(brand);
    let _ = write!(
        out,
        "#place(top + left, dy: {LOGO_TOP}cm - {top:.3}cm, letterhead)\n#layout(size => {{ let tall = measure(block(width: size.width, letterhead)).height; v(calc.max(0pt, tall + {LOGO_TOP}cm + {LOGO_GAP}cm - {top:.3}cm)) }})\n\n"
    );
    out
}

/// Lines under each other, as Typst code.
fn joined_lines(lines: &[String]) -> String {
    if lines.is_empty() {
        return "[]".to_owned();
    }
    let lines: Vec<String> = lines.iter().map(|l| literal(l)).collect();
    format!("({},).join(linebreak())", lines.join(", "))
}

/// From the top edge of a page to its text, in centimetres. The preamble's own without a logo.
fn top_margin(brand: &BrandLook) -> f64 {
    logo(brand, HEADER_LOGO).map_or(2.2, |(_, h)| LOGO_TOP + h + LOGO_GAP)
}

/// Page header and tables. Comes after the preamble, so it wins over it.
pub(crate) fn set_up(theme: &Theme, brand: &BrandLook, mode: PageMode) -> String {
    let mut out = String::new();
    if mode == PageMode::Paged
        && let Some((image, _)) = logo(brand, HEADER_LOGO)
    {
        let text = theme.header_line().map_or_else(
            || "[]".to_owned(),
            |t| format!("text(size: 8pt, fill: luma(120), {})", literal(&t)),
        );
        let top = top_margin(brand);
        // A letter's first page has the letterhead instead.
        let first = if theme.layout == Layout::Letter {
            "context if counter(page).get().first() > 1 "
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "#set page(margin: (top: {top:.3}cm), header-ascent: {LOGO_GAP}cm, header: {first}{{ grid(columns: (auto, 1fr), align: (left + bottom, right + bottom), {image}, {text}) }})"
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
        out.push_str("  #v(2fr)\n");
        if !brand.contact.is_empty() {
            let _ = writeln!(
                out,
                "  #text(size: 9.5pt, fill: luma(110), {})",
                joined_lines(&brand.contact)
            );
        }
        out.push_str("]\n\n");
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
        title(theme.layout.sizes().title as u32 / 2)
    );
    out
}
