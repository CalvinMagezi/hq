//! The short text a search result shows: about 160 characters of a message centred near the first
//! word that matched, with the matching words marked, so a client never has to download a whole
//! reply to draw one row. Pure text work, no database.

use serde::Serialize;

/// Characters shown before the first match; the row clips, and the match is what the eye wants.
const LEAD_CHARS: usize = 24;

/// A run of snippet text, marked when it is a word the search matched.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Part {
    pub text: String,
    #[serde(rename = "match")]
    pub matched: bool,
}

fn part(text: &str, matched: bool) -> Part {
    Part {
        text: text.to_string(),
        matched,
    }
}

/// The search words: alphanumeric runs of two or more characters, lower-cased, no repeats.
pub fn terms(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in query.split(|c: char| !(c.is_alphanumeric() || c == '_')) {
        let w = word.to_lowercase();
        if w.chars().count() >= 2 && !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

/// What a term must be the start of for a word to count as a match. The index stems words
/// (`fees` finds `fee`, `booked` finds `booking`), so a trailing ending is dropped when at least
/// three letters remain. It over-marks a little (`bus` marks `business`) and never under-marks.
fn stem_prefix(term: &str) -> String {
    for ending in ["ing", "ed", "es", "ly", "er", "s"] {
        if let Some(stem) = term.strip_suffix(ending)
            && stem.chars().count() >= 3
        {
            return stem.to_string();
        }
    }
    term.to_string()
}

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Splits `text` into alternating word and gap runs, each with whether it is a matching word.
fn mark(text: &str, stems: &[String]) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let mut run = String::new();
    let mut in_word = false;
    let flush = |run: &mut String, in_word: bool, parts: &mut Vec<Part>| {
        if run.is_empty() {
            return;
        }
        let lower = run.to_lowercase();
        let matched = in_word && stems.iter().any(|s| lower.starts_with(s.as_str()));
        parts.push(part(run, matched));
        run.clear();
    };
    for c in text.chars() {
        let w = is_word_char(c);
        if w != in_word {
            flush(&mut run, in_word, &mut parts);
            in_word = w;
        }
        run.push(c);
    }
    flush(&mut run, in_word, &mut parts);
    // Join neighbours of the same kind (two gaps never touch, but a flush can split a word run).
    let mut joined: Vec<Part> = Vec::new();
    for p in parts {
        match joined.last_mut() {
            Some(last) if last.matched == p.matched => last.text.push_str(&p.text),
            _ => joined.push(p),
        }
    }
    joined
}

/// A message as a person reads it, for a search result's one line: heading hashes, table borders,
/// code fences, tick boxes, quote marks and bold stars go. Code inside a fence is left alone.
pub fn readable(text: &str) -> String {
    let mut fenced = false;
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            out.push(line.to_string());
            continue;
        }
        let mut line = line;
        while let Some(rest) = line.strip_prefix('>') {
            line = rest.trim_start();
        }
        let hashes = line.len() - line.trim_start_matches('#').len();
        if hashes > 0 && line[hashes..].starts_with(' ') {
            line = line[hashes..].trim_start();
        }
        for boxed in ["- [ ] ", "- [x] ", "- [X] "] {
            line = line.strip_prefix(boxed).unwrap_or(line);
        }
        let plain = if line.starts_with('|') && line.ends_with('|') && line.len() > 1 {
            // The row under a table's head holds no words.
            if line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')) {
                continue;
            }
            let cells: Vec<&str> = line
                .split('|')
                .map(str::trim)
                .filter(|c| !c.is_empty())
                .collect();
            cells.join(", ")
        } else {
            line.to_string()
        };
        out.push(plain.replace("**", "").replace('`', ""));
    }
    out.join("\n")
}

/// [`snippet`] as plain text for a model, and whether any of `text` was left out. A short text
/// comes back whole, line breaks and all.
pub fn excerpt(text: &str, query: &str, max: usize) -> (String, bool) {
    if text.chars().count() <= max {
        return (text.to_string(), false);
    }
    let cut: String = snippet(text, query, max)
        .into_iter()
        .map(|p| p.text)
        .collect();
    (cut, true)
}

/// The share of the query's words that `text` holds, 0 to 1, comparable across any two texts.
/// Words that only make a question a question are left out. 0 for a query with no words.
pub fn coverage(text: &str, query: &str) -> f64 {
    let stems: Vec<String> = terms(&crate::search::content_words(query))
        .iter()
        .map(|t| stem_prefix(t))
        .collect();
    if stems.is_empty() {
        return 0.0;
    }
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower.split(|c: char| !is_word_char(c)).collect();
    let held = stems
        .iter()
        .filter(|s| words.iter().any(|w| w.starts_with(s.as_str())))
        .count();
    held as f64 / stems.len() as f64
}

/// About `max` characters of `text` near the first match of `query`, with matches marked and an
/// ellipsis where it was cut. Whitespace is collapsed, so a long reply with line breaks reads as
/// one line.
pub fn snippet(text: &str, query: &str, max: usize) -> Vec<Part> {
    let flat = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let stems: Vec<String> = terms(query).iter().map(|t| stem_prefix(t)).collect();
    let chars: Vec<char> = flat.chars().collect();
    let (start, end) = if chars.len() <= max {
        (0, chars.len())
    } else {
        // Find the first word that matches, in characters.
        let at = first_match(&chars, &stems).unwrap_or(0);
        let start = at.saturating_sub(LEAD_CHARS);
        (start, (start + max).min(chars.len()))
    };
    let window: String = chars[start..end].iter().collect();
    let mut parts = mark(&window, &stems);
    if start > 0 {
        match parts.first_mut() {
            Some(p) if !p.matched => p.text.insert(0, '…'),
            _ => parts.insert(0, part("…", false)),
        }
    }
    if end < chars.len() {
        match parts.last_mut() {
            Some(p) if !p.matched => p.text.push('…'),
            _ => parts.push(part("…", false)),
        }
    }
    parts
}

/// The character index where the first matching word starts.
fn first_match(chars: &[char], stems: &[String]) -> Option<usize> {
    let mut i = 0;
    while i < chars.len() {
        if !is_word_char(chars[i]) {
            i += 1;
            continue;
        }
        let begin = i;
        while i < chars.len() && is_word_char(chars[i]) {
            i += 1;
        }
        let word: String = chars[begin..i].iter().collect::<String>().to_lowercase();
        if stems.iter().any(|s| word.starts_with(s.as_str())) {
            return Some(begin);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(parts: &[Part]) -> String {
        parts.iter().map(|p| p.text.as_str()).collect()
    }

    fn marked(parts: &[Part]) -> Vec<&str> {
        parts
            .iter()
            .filter(|p| p.matched)
            .map(|p| p.text.as_str())
            .collect()
    }

    #[test]
    fn a_short_message_is_shown_whole_with_its_matches_marked() {
        let parts = snippet("The school fees are due", "fees school", 160);
        assert_eq!(joined(&parts), "The school fees are due");
        assert_eq!(marked(&parts), ["school", "fees"]);
    }

    #[test]
    fn a_stemmed_word_is_marked_and_a_partial_word_is_marked() {
        let parts = snippet("We booked the bus to Mbarara", "booking mba", 160);
        assert_eq!(marked(&parts), ["booked", "Mbarara"]);
    }

    #[test]
    fn a_long_message_is_cut_near_the_match_with_ellipses() {
        let text = format!("{} fees are due {}", "word ".repeat(80), "tail ".repeat(80));
        let parts = snippet(&text, "fees", 100);
        let shown = joined(&parts);
        assert!(shown.starts_with('…') && shown.ends_with('…'));
        assert!(shown.chars().count() <= 100 + 2);
        assert_eq!(marked(&parts), ["fees"]);
    }

    #[test]
    fn a_long_message_with_no_visible_match_opens_at_the_start() {
        let text = "alpha ".repeat(100);
        let parts = snippet(&text, "zzz", 60);
        assert!(!joined(&parts).starts_with('…'));
        assert!(joined(&parts).ends_with('…'));
        assert!(marked(&parts).is_empty());
    }

    #[test]
    fn line_breaks_collapse_and_multibyte_text_is_not_split() {
        let parts = snippet("Naye\n\nokusasula   ekitabo 🙂 UGX 30,000", "ugx", 160);
        assert_eq!(joined(&parts), "Naye okusasula ekitabo 🙂 UGX 30,000");
        assert_eq!(marked(&parts), ["UGX"]);
        let cut = snippet(&"é🙂".repeat(100), "zzz", 11);
        assert!(joined(&cut).chars().count() <= 12);
    }

    #[test]
    fn a_search_line_drops_markdown_marks_and_keeps_the_words() {
        let text = "## Steps\n> **Call** the `supplier`\n- [ ] count\n\n| Item | Qty |\n|---|:--:|\n| Matooke | 12 |\n\n```py\n# a ** b\n```\n#tag C# 2 > 1";
        assert_eq!(
            joined(&snippet(&readable(text), "zzz", 200)),
            "Steps Call the supplier count Item, Qty Matooke, 12 # a ** b #tag C# 2 > 1"
        );
    }

    #[test]
    fn terms_drop_punctuation_one_letter_words_and_repeats() {
        assert_eq!(terms("Bus, bus! a Mbarara"), ["bus", "mbarara"]);
    }
}
