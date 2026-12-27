//! Words read off a picture of the screen, for a computer that cannot say what is on it by name
//! (`tesseract` reads them). A line of words becomes one `text` element that can be pressed or
//! waited for. It has no idea what is a field, so nothing is filled this way.

use crate::{Display, Element};

/// Under this certainty (of 100) a word is more often a picture than a word.
const SURE: f32 = 40.0;

struct Word<'a> {
    text: &'a str,
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Word<'_> {
    fn height(&self) -> f64 {
        self.bottom - self.top
    }
}

fn words(tsv: &str) -> Vec<Word<'_>> {
    tsv.lines()
        .filter_map(|line| {
            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 12 || cols[0] != "5" {
                return None;
            }
            let n = |at: usize| cols[at].trim().parse::<f64>().ok();
            let (left, top, width, height) = (n(6)?, n(7)?, n(8)?, n(9)?);
            let text = cols[11].trim();
            (n(10)? >= f64::from(SURE) && text.chars().any(char::is_alphanumeric)).then_some(Word {
                text,
                left,
                top,
                right: left + width,
                bottom: top + height,
            })
        })
        .collect()
}

/// The lines of text on the display, in reading order. Words belong together when they sit on the
/// same line no further apart than a space: two buttons side by side stay two.
pub(crate) fn elements(
    tsv: &str,
    scale: u32,
    display: &Display,
    picture: (u32, u32),
) -> Vec<Element> {
    let mut words = words(tsv);
    words.sort_by(|a, b| a.left.total_cmp(&b.left));
    let mut lines: Vec<Vec<Word<'_>>> = Vec::new();
    for word in words {
        let joins = lines.iter_mut().find(|line| {
            let last = &line[line.len() - 1];
            let tall = last.height().max(word.height());
            let middles = (last.top + last.bottom - word.top - word.bottom).abs() / 2.0;
            middles <= tall / 2.0 && word.left - last.right <= tall
        });
        match joins {
            Some(line) => line.push(word),
            None => lines.push(vec![word]),
        }
    }
    // From pixels of the enlarged picture to the units the pointer moves in.
    let across = f64::from(display.width) / f64::from(picture.0.max(1) * scale);
    let down = f64::from(display.height) / f64::from(picture.1.max(1) * scale);
    let mut out: Vec<Element> = lines
        .iter()
        .map(|line| {
            let most = |f: fn(&Word<'_>) -> f64| line.iter().map(f).fold(0.0, f64::max);
            let least = |f: fn(&Word<'_>) -> f64| line.iter().map(f).fold(f64::MAX, f64::min);
            let (left, top) = (least(|w| w.left), least(|w| w.top));
            let (right, bottom) = (most(|w| w.right), most(|w| w.bottom));
            Element {
                role: "text".to_string(),
                name: line.iter().map(|w| w.text).collect::<Vec<_>>().join(" "),
                x: display.x + (left * across) as i32,
                y: display.y + (top * down) as i32,
                width: (((right - left) * across) as u32).max(1),
                height: (((bottom - top) * down) as u32).max(1),
                ..Element::default()
            }
        })
        .collect();
    // Rows a few units apart read as one row, left to right.
    out.sort_by_key(|e| (e.middle().1 / 12, e.x));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(left: u32, top: u32, width: u32, conf: u32, text: &str) -> String {
        format!("5\t1\t1\t1\t1\t1\t{left}\t{top}\t{width}\t20\t{conf}\t{text}")
    }

    #[test]
    fn words_a_space_apart_are_one_line_and_buttons_apart_are_two() {
        let tsv = [
            "level\tpage_num".to_string(),
            row(100, 200, 80, 96, "Sign"),
            row(188, 202, 30, 95, "in"),
            row(400, 200, 90, 91, "Cancel"),
            row(100, 40, 120, 92, "Welcome"),
            row(600, 200, 20, 12, "Qx"),
            row(700, 200, 8, 90, "|"),
        ]
        .join("\n");
        let display = Display {
            index: 0,
            x: 1000,
            y: 0,
            width: 500,
            height: 300,
            main: true,
        };
        let found = elements(&tsv, 2, &display, (500, 300));
        let names: Vec<&str> = found.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Welcome", "Sign in", "Cancel"]);
        // Half the enlarged picture's pixels, on a display that starts at 1000.
        assert_eq!(
            (found[1].x, found[1].y, found[1].width, found[1].height),
            (1050, 100, 59, 11)
        );
        assert!(found.iter().all(|e| e.role == "text"));
    }
}
