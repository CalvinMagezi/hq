//! How wide a table's columns should be, shared by the Word and the PDF writers.
//!
//! A column is first given what its longest word needs, then the rest in proportion to how much
//! more text it holds. When the words alone do not fit, the text steps down before the columns are
//! squeezed. Lengths are twentieths of a point.

use crate::doc::{Inline, Table};

/// The type a table is set in: what an average character takes at full size, what a cell's side
/// padding and borders take, and the sizes to try, as shares of the full one.
pub(crate) struct Type<'a> {
    pub char: f64,
    pub pad: usize,
    pub scales: &'a [f64],
}

pub(crate) struct Fit {
    /// One width for each column. They add up to what was available.
    pub widths: Vec<usize>,
    /// Which of the sizes to use.
    pub scale: usize,
    /// Every cell sits on one line at full size with room to spare.
    pub roomy: bool,
    /// For each column, how many characters fit on a line, when its longest word is longer.
    pub break_after: Vec<Option<usize>>,
    /// Short enough to go on one page whole, so a table for signatures is not cut in two.
    pub one_piece: bool,
}

/// The most lines a table may have and still be kept on one page: about a third of it, which is
/// the largest gap that moving it can leave.
const ONE_PIECE: usize = 14;

pub(crate) fn fit(t: &Table, available: usize, ty: &Type<'_>) -> Fit {
    let n = t.columns();
    let mut word = vec![0usize; n];
    let mut text = vec![0usize; n];
    let mut see = |i: usize, cell: &[Inline], bold: bool| {
        let s = crate::doc::plain_text(cell);
        let count = |part: &str| part.chars().count();
        let longest = s.split_whitespace().map(count).max().unwrap_or(0);
        let line = s.lines().map(count).max().unwrap_or(0);
        let extra = if bold { 1.1 } else { 1.0 };
        word[i] = word[i].max((longest as f64 * extra).ceil() as usize);
        text[i] = text[i].max((line as f64 * extra).ceil() as usize);
    };
    for i in 0..n {
        see(i, t.header.get(i).map(Vec::as_slice).unwrap_or(&[]), true);
    }
    for row in &t.rows {
        for i in 0..n {
            see(i, row.get(i).map(Vec::as_slice).unwrap_or(&[]), false);
        }
    }
    let twips = |chars: usize, scale: f64| (chars as f64 * ty.char * scale) as usize + ty.pad;
    let needs =
        |scale: f64| -> Vec<usize> { word.iter().map(|w| twips((*w).max(2), scale)).collect() };
    let last = ty.scales.len().saturating_sub(1);
    let at = (0..last)
        .find(|i| needs(ty.scales[*i]).iter().sum::<usize>() <= available)
        .unwrap_or(last);
    let scale = ty.scales.get(at).copied().unwrap_or(1.0);
    let need = needs(scale);
    let want: Vec<usize> = text
        .iter()
        .zip(&need)
        .map(|(t, n)| twips((*t).min(60), scale).max(*n))
        .collect();
    let need_sum: usize = need.iter().sum();
    let mut widths: Vec<usize>;
    if need_sum >= available {
        // Squeeze in proportion; a number may wrap in the narrowest columns.
        widths = need.iter().map(|n| n * available / need_sum).collect();
    } else {
        let mut spare = available - need_sum;
        let room: Vec<usize> = want.iter().zip(&need).map(|(w, n)| w - n).collect();
        widths = need.clone();
        // The columns that want little get all of it, so only the wordy ones wrap.
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by_key(|i| room[*i]);
        for (at, i) in order.into_iter().enumerate() {
            let give = room[i].min(spare / (n - at));
            widths[i] += give;
            spare -= give;
        }
        let total: usize = widths.iter().sum();
        for x in &mut widths {
            *x += spare * *x / total;
        }
    }
    fix_total(&mut widths, available);
    let break_after = widths
        .iter()
        .zip(&need)
        .map(|(w, n)| {
            let chars = w.saturating_sub(ty.pad) as f64 / (ty.char * scale);
            (n > w).then_some((chars as usize).max(1))
        })
        .collect();
    let lines = |row: &[Vec<Inline>]| -> usize {
        (0..n)
            .map(|i| {
                let room = widths[i].saturating_sub(ty.pad) as f64 / (ty.char * scale);
                let s = crate::doc::plain_text(row.get(i).map(Vec::as_slice).unwrap_or(&[]));
                s.split('\n')
                    .map(|l| (l.chars().count() as f64 / room.max(1.0)).ceil().max(1.0) as usize)
                    .sum()
            })
            .max()
            .unwrap_or(1)
    };
    // A picture has a height of its own, which is not known here.
    let pictures = std::iter::once(&t.header)
        .chain(&t.rows)
        .flatten()
        .any(|c| c.iter().any(|i| matches!(i, Inline::Image { .. })));
    let one_piece =
        !pictures && lines(&t.header) + t.rows.iter().map(|r| lines(r)).sum::<usize>() <= ONE_PIECE;
    let full: usize = text.iter().map(|t| twips(*t, 1.0)).sum();
    Fit {
        widths,
        scale: at,
        roomy: full <= available,
        break_after,
        one_piece,
    }
}

/// Rounding leaves a few twips over or under: the last column takes the difference.
fn fix_total(w: &mut [usize], total: usize) {
    let sum: usize = w.iter().sum();
    if let Some(last) = w.last_mut() {
        *last = (*last + total).saturating_sub(sum).max(200);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::{Block, Document};

    const TYPE: Type<'static> = Type {
        char: 100.0,
        pad: 200,
        scales: &[1.0, 0.8],
    };

    fn table(md: &str) -> Table {
        match Document::from_markdown("T", md).blocks.remove(0) {
            Block::Table(t) => t,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_small_table_is_roomy_and_keeps_its_type() {
        let f = fit(
            &table("| A | B |\n|---|---|\n| one | two |\n"),
            9_000,
            &TYPE,
        );
        assert!(f.roomy && f.scale == 0);
        assert_eq!(f.widths.iter().sum::<usize>(), 9_000);
        assert_eq!(f.break_after, [None, None]);
    }

    #[test]
    fn the_type_steps_down_before_a_word_is_broken() {
        let t = table("| A | B |\n|---|---|\n| 1234567890 | 1234567890 |\n");
        let f = fit(&t, 2_100, &TYPE);
        assert_eq!((f.scale, f.break_after), (1, vec![None, None]));
        let f = fit(&t, 1_400, &TYPE);
        assert_eq!((f.scale, f.break_after), (1, vec![Some(6), Some(6)]));
    }

    #[test]
    fn a_short_table_is_one_piece_and_a_long_or_wordy_one_is_not() {
        let of = |rows: &str| {
            fit(
                &table(&format!("| A | B |\n|---|---|\n{rows}")),
                9_000,
                &TYPE,
            )
        };
        assert!(of("| Name: | Name: |\n| Signature:<br><br> | Signature:<br><br> |\n").one_piece);
        assert!(!of(&"| one | two |\n".repeat(20)).one_piece);
        assert!(!of(&format!("| {} | x |\n", "word ".repeat(400))).one_piece);
        assert!(!of(&format!("| {} | x |\n", "a<br>".repeat(20))).one_piece);
        assert!(!of("| ![p](p.png) | x |\n").one_piece);
    }

    #[test]
    fn a_cell_with_two_lines_wants_the_width_of_the_longer_one() {
        let one = fit(
            &table("| A | B |\n|---|---|\n| aa bb cc<br>dd ee ff | x |\n"),
            1_500,
            &TYPE,
        );
        assert!(one.roomy, "{:?}", one.widths);
    }
}
