//! Breaking words into lines.

use crate::fonts;

/// Text broken into lines that fit.
#[derive(Debug, Clone, Default)]
pub(crate) struct Wrapped {
    pub lines: Vec<String>,
    pub width: f32,
    pub line_height: f32,
    size: f32,
    /// Whether lines were left out, so the last one ends in an ellipsis.
    pub cut: bool,
}

impl Wrapped {
    pub(crate) fn height(&self) -> f32 {
        self.line_height * self.lines.len() as f32
    }

    /// Where line `i`'s baseline sits below the top of the block.
    pub(crate) fn baseline(&self, i: usize) -> f32 {
        // Inter's ascent and descent centre the line's letters this far down.
        self.line_height * i as f32 + self.line_height / 2.0 + self.size * 0.36
    }
}

pub(crate) fn line_height(size: f32) -> f32 {
    (size * if size >= 24.0 { 1.22 } else { 1.42 }).ceil()
}

/// Breaks `text` into lines no wider than `max`, at most `max_lines` of them. A `\n` always breaks.
pub(crate) fn wrap(
    text: &str,
    size: f32,
    weight: u16,
    max: f32,
    max_lines: Option<usize>,
) -> Wrapped {
    let measure = |s: &str| fonts::width(s, size, weight);
    // Widths are rounded by the layout, so a line may run half a unit over.
    let max = max.max(size) + 0.5;
    let space = measure(" ");
    let mut lines: Vec<(String, f32)> = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        let mut width = 0.0;
        for word in paragraph.split_whitespace() {
            let w = measure(word);
            if !line.is_empty() && width + space + w <= max {
                line.push(' ');
                line.push_str(word);
                width += space + w;
                continue;
            }
            if !line.is_empty() {
                lines.push((std::mem::take(&mut line), width));
                width = 0.0;
            }
            if w <= max {
                line.push_str(word);
                width = w;
                continue;
            }
            // A word longer than a line is broken where it has to be.
            for c in word.chars() {
                let cw = measure(c.encode_utf8(&mut [0; 4]));
                if !line.is_empty() && width + cw > max {
                    lines.push((std::mem::take(&mut line), width));
                    width = 0.0;
                }
                line.push(c);
                width += cw;
            }
        }
        lines.push((line, width));
    }
    let mut cut = false;
    if let Some(limit) = max_lines.filter(|&l| l > 0 && l < lines.len()) {
        lines.truncate(limit);
        cut = true;
        if let Some((line, width)) = lines.last_mut() {
            while !line.is_empty() && measure(&format!("{line}…")) > max {
                line.pop();
            }
            line.truncate(line.trim_end().len());
            line.push('…');
            *width = measure(line);
        }
    }
    Wrapped {
        width: lines.iter().map(|(_, w)| *w).fold(0.0, f32::max),
        lines: lines.into_iter().map(|(l, _)| l).collect(),
        line_height: line_height(size),
        size,
        cut,
    }
}

/// The widest single word, which is as narrow as a block of text can get without breaking one.
pub(crate) fn widest_word(text: &str, size: f32, weight: u16) -> f32 {
    text.split_whitespace()
        .map(|w| fonts::width(w, size, weight))
        .fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_fit_and_a_limit_ends_in_an_ellipsis() {
        let text = "The quick brown fox jumps over the lazy dog near the market in Kampala";
        let full = wrap(text, 14.0, 400, 120.0, None);
        assert!(full.lines.len() > 3);
        assert!(full.width <= 120.5);
        assert_eq!(full.lines.join(" "), text);
        let two = wrap(text, 14.0, 400, 120.0, Some(2));
        assert_eq!(two.lines.len(), 2);
        assert!(two.cut && two.lines[1].ends_with('…') && two.width <= 120.5);
        assert_eq!(wrap("a\n\nb", 14.0, 400, 100.0, None).lines, ["a", "", "b"]);
        let long = wrap(&"x".repeat(80), 14.0, 400, 50.0, None);
        assert!(long.lines.len() > 5 && long.width <= 50.5);
    }
}
