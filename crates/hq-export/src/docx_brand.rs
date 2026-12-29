//! The brand parts of a Word file: the page header with the logo, the title and the cover.
//!
//! The letterhead sizes are shared with the PDF writer, so both files look the same on paper.

use docx_rs as d;

use crate::brand_look::{BrandLook, Logo};
use crate::layout::Layout;
use crate::theme::Theme;

/// The largest logo in a page header, in centimetres.
pub(crate) const HEADER_LOGO: (f64, f64) = (3.6, 1.3);
/// The largest logo on a cover page, in centimetres.
pub(crate) const COVER_LOGO: (f64, f64) = (6.0, 3.0);
/// The largest logo at the head of a letter, in centimetres.
pub(crate) const LETTER_LOGO: (f64, f64) = (5.0, 2.0);
/// From the top of the page to the logo, and from the logo to the text, in centimetres.
pub(crate) const LOGO_TOP: f64 = 1.0;
pub(crate) const LOGO_GAP: f64 = 0.8;
/// The line under a title, in centimetres.
pub(crate) const RULE_WIDTH: f64 = 4.0;

const TWIPS_PER_CM: f64 = 567.0;
const EMU_PER_CM: f64 = 360_000.0;
/// A4 without its side margins, in twentieths of a point.
const TEXT_WIDTH: usize = 9638;
/// The part of a letterhead the logo has.
const LETTER_MARK: usize = 4000;

fn picture(logo: &Logo, (width, height): (f64, f64)) -> d::Run {
    let (w, h) = logo.fit_cm(width, height);
    let pic = d::Pic::new_with_dimensions(logo.png.clone(), logo.width, logo.height)
        .size((w * EMU_PER_CM) as u32, (h * EMU_PER_CM) as u32);
    d::Run::new().add_image(pic)
}

fn small(text: &str) -> d::Run {
    d::Run::new().add_text(text).size(16).color("777777")
}

/// The page header: the logo at the left with the header text at the right margin, or the text
/// alone. `None` when there is neither.
pub(crate) fn header(theme: &Theme) -> Option<d::Header> {
    let logo = theme.brand.as_ref().and_then(|b| b.logo.as_ref());
    let text = theme.header_line();
    let line = d::Paragraph::new().align(d::AlignmentType::Left);
    let line = match (logo, text) {
        (None, None) => return None,
        (None, Some(text)) => line.add_run(small(&text)),
        (Some(logo), text) => {
            let line = line
                .line_spacing(d::LineSpacing::new().before(0).after(0))
                .add_run(picture(logo, HEADER_LOGO));
            match text {
                None => line,
                Some(text) => line
                    .add_tab(d::Tab::new().val(d::TabValueType::Right).pos(TEXT_WIDTH))
                    .add_run(d::Run::new().add_tab())
                    .add_run(small(&text)),
            }
        }
    };
    Some(d::Header::new().add_paragraph(line))
}

/// The page footer: the brand's name and the page number, or how to reach the company at the foot
/// of a one-pager.
pub(crate) fn footer(theme: &Theme, numbered: bool) -> d::Footer {
    if theme.layout == Layout::OnePager {
        let line = d::Paragraph::new().align(d::AlignmentType::Center);
        return d::Footer::new().add_paragraph(line.add_run(small(&theme.foot_line())));
    }
    let mut line = d::Paragraph::new().align(d::AlignmentType::Right);
    if !theme.footer.is_empty() {
        line = line.add_run(small(&format!("{}   ", theme.footer)));
    }
    if numbered {
        line = line.add_page_num(d::PageNum::new());
    }
    d::Footer::new().add_paragraph(line)
}

/// The head of a letter's first page: the logo (or the name) at the left, how to reach the company
/// at the right, and a thin line under both. `None` without a brand.
pub(crate) fn letterhead(theme: &Theme) -> Option<d::Header> {
    let brand = theme.brand.as_deref()?;
    let tight = || d::LineSpacing::new().before(0).after(0);
    let mark = match &brand.logo {
        Some(logo) => picture(logo, LETTER_LOGO),
        None => d::Run::new()
            .add_text(&brand.name)
            .bold()
            .size(32)
            .color(brand.title_color()),
    };
    let cell = |width| {
        d::TableCell::new()
            .width(width, d::WidthType::Dxa)
            .vertical_align(d::VAlignType::Bottom)
            .clear_all_border()
    };
    let mut reach = cell(TEXT_WIDTH - LETTER_MARK);
    if brand.contact.is_empty() {
        reach = reach.add_paragraph(d::Paragraph::new().line_spacing(tight()));
    }
    for line in &brand.contact {
        reach = reach.add_paragraph(
            d::Paragraph::new()
                .align(d::AlignmentType::Right)
                .line_spacing(tight())
                .add_run(d::Run::new().add_text(line).size(17).color("555555")),
        );
    }
    let mark =
        cell(LETTER_MARK).add_paragraph(d::Paragraph::new().line_spacing(tight()).add_run(mark));
    let table = d::Table::new(vec![d::TableRow::new(vec![mark, reach])])
        .set_grid(vec![LETTER_MARK, TEXT_WIDTH - LETTER_MARK])
        .layout(d::TableLayoutType::Fixed)
        .width(TEXT_WIDTH, d::WidthType::Dxa)
        .margins(d::TableCellMargins::new().margin(0, 0, 0, 0))
        .clear_all_border();
    let line = d::Paragraph::new()
        .line_spacing(
            d::LineSpacing::new()
                .line_rule(d::LineSpacingType::Exact)
                .line(120)
                .before(0)
                .after(280),
        )
        .set_borders(
            d::ParagraphBorders::with_empty().set(
                d::ParagraphBorder::new(d::ParagraphBorderPosition::Bottom)
                    .size(6)
                    .color(brand.title_rule.as_deref().unwrap_or(&brand.main)),
            ),
        );
    Some(d::Header::new().add_table(table).add_paragraph(line))
}

/// The margins of an A4 page, with room at the top for the logo.
pub(crate) fn margins(theme: &Theme) -> d::PageMargin {
    let bottom = match theme.layout {
        Layout::OnePager => 964,
        _ => 1361,
    };
    let margin = d::PageMargin::new().bottom(bottom).left(1134).right(1134);
    match theme.brand.as_ref().and_then(|b| b.logo.as_ref()) {
        None => margin.top(1247),
        Some(logo) => {
            let (_, h) = logo.fit_cm(HEADER_LOGO.0, HEADER_LOGO.1);
            margin
                .top(((LOGO_TOP + h + LOGO_GAP) * TWIPS_PER_CM) as i32)
                .header((LOGO_TOP * TWIPS_PER_CM) as i32)
        }
    }
}

fn placed(p: d::Paragraph, brand: Option<&BrandLook>) -> d::Paragraph {
    if brand.is_some_and(|b| b.centered) {
        p.align(d::AlignmentType::Center)
    } else {
        p
    }
}

/// A brand's title lines closer together: its font is often tall, and a long title at this size
/// otherwise falls apart into lines.
fn tight(spacing: d::LineSpacing, brand: Option<&BrandLook>) -> d::LineSpacing {
    match brand {
        Some(_) => spacing.line_rule(d::LineSpacingType::Auto).line(204),
        None => spacing,
    }
}

/// The title, and the brand's line under it when it has one.
pub(crate) fn title(title: &str, brand: Option<&BrandLook>) -> Vec<d::Paragraph> {
    let mut out = vec![placed(
        d::Paragraph::new()
            .style("Title")
            .line_spacing(tight(d::LineSpacing::new().before(0).after(200), brand))
            .add_run(d::Run::new().add_text(title)),
        brand,
    )];
    out.extend(rule(brand));
    out
}

/// A paragraph no taller than its bottom edge, drawn as a short line.
fn rule(brand: Option<&BrandLook>) -> Option<d::Paragraph> {
    let brand = brand?;
    let color = brand.title_rule.as_ref()?;
    let rest = TEXT_WIDTH as i32 - (RULE_WIDTH * TWIPS_PER_CM) as i32;
    let (left, right) = if brand.centered {
        (rest / 2, rest / 2)
    } else {
        (0, rest)
    };
    Some(
        d::Paragraph::new()
            .line_spacing(
                d::LineSpacing::new()
                    .line_rule(d::LineSpacingType::Exact)
                    .line(60)
                    .before(0)
                    .after(300),
            )
            .indent(Some(left), None, Some(right), None)
            .set_borders(
                d::ParagraphBorders::with_empty().set(
                    d::ParagraphBorder::new(d::ParagraphBorderPosition::Bottom)
                        .size(12)
                        .color(color),
                ),
            ),
    )
}

/// The cover: the logo at the top, a third of a page of air, the title large, one grey line per
/// cover line, then a page break so the document starts on its own page.
pub(crate) fn cover(
    title_text: &str,
    lines: &[String],
    brand: Option<&BrandLook>,
) -> Vec<d::Paragraph> {
    let mut out = Vec::new();
    let mut air = 3400;
    if let Some(logo) = brand.and_then(|b| b.logo.as_ref()) {
        out.push(placed(
            d::Paragraph::new().add_run(picture(logo, COVER_LOGO)),
            brand,
        ));
        air = 2600;
    }
    out.push(placed(
        d::Paragraph::new()
            .style("Title")
            .line_spacing(tight(d::LineSpacing::new().before(air).after(300), brand))
            .add_run(d::Run::new().add_text(title_text).size(80)),
        brand,
    ));
    out.extend(rule(brand));
    for line in lines {
        out.push(placed(
            d::Paragraph::new()
                .line_spacing(d::LineSpacing::new().before(0).after(120))
                .add_run(d::Run::new().add_text(line).size(28).color("555555")),
            brand,
        ));
    }
    for (at, line) in brand.iter().flat_map(|b| &b.contact).enumerate() {
        let before = if at == 0 { 900 } else { 0 };
        out.push(placed(
            d::Paragraph::new()
                .line_spacing(d::LineSpacing::new().before(before).after(40))
                .add_run(d::Run::new().add_text(line).size(19).color("777777")),
            brand,
        ));
    }
    out.push(d::Paragraph::new().add_run(d::Run::new().add_break(d::BreakType::Page)));
    out
}
