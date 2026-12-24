//! Parsing a web page nobody vouches for. The parser's own work grows with how deep a page nests,
//! and most code that walks the result calls itself once for each level, so a small page of
//! nothing but opening tags could hold a processor for minutes and then overflow the stack.

use html5ever::driver::{self, ParseOpts};
use html5ever::tendril::TendrilSink;
use scraper::{Html, HtmlTreeSink};

/// Most levels a page may nest. Real pages stay under a hundred or so.
const MAX_DEPTH: usize = 1_000;
/// How much is parsed between two looks at the depth. Each level takes at least three bytes, so
/// the depth cannot pass the limit by more than a third of this.
const PIECE: usize = 1_024;
/// One new element in this many is looked at: a page cannot get deep without its levels being new.
const LOOK_AT_EVERY: usize = 16;

/// A parsed page.
pub struct Page {
    pub doc: Html,
    /// The page nests too deeply, so `doc` holds only what comes before that.
    pub cut: bool,
}

/// Parses `html`, and stops where it nests deeper than any real page.
pub fn parse_page(html: &str) -> Page {
    let sink = HtmlTreeSink::new(Html::new_document());
    let mut parser = driver::parse_document(sink, ParseOpts::default());
    let mut rest = html;
    let mut seen = 0;
    let mut cut = false;
    while !rest.is_empty() && !cut {
        let (piece, after) = rest.split_at(rest.ceil_char_boundary(PIECE));
        rest = after;
        parser.process(piece.into());
        let page = parser.tokenizer.sink.sink.0.borrow();
        let nodes = page.tree.nodes();
        let count = page.tree.values().len();
        cut = nodes
            .rev()
            .take(count - seen)
            .step_by(LOOK_AT_EVERY)
            .any(|node| node.ancestors().nth(MAX_DEPTH).is_some());
        seen = count;
    }
    Page {
        doc: parser.finish(),
        cut,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_page_parses_as_it_always_did() {
        let row = "<tr><td>caf\u{e9}<td><b>two</b></tr>\n<p>stray &amp; <a href='/x'>link</a>";
        let page = format!(
            "<!doctype html><title>T</title><table>{}</table><script>'<div>'</script>",
            row.repeat(500)
        );
        let read = parse_page(&page);
        assert!(!read.cut);
        assert_eq!(read.doc.html(), Html::parse_document(&page).html());
    }

    #[test]
    fn many_elements_side_by_side_are_not_deep() {
        for page in ["<p>x", "<br>", "<li>x", "<svg><path/></svg>", "<div></div>"] {
            assert!(!parse_page(&page.repeat(20_000)).cut, "{page}");
        }
    }

    #[test]
    fn a_page_that_nests_without_end_is_cut_and_keeps_what_came_first() {
        // The third puts its elements before the table instead of inside it; the last closes
        // everything again, so the page does not end deep.
        let closed = format!("{}{}", "<div>".repeat(30_000), "</div>".repeat(30_000));
        for deep in [
            "<div>".repeat(400_000),
            "<b><i>".repeat(100_000),
            format!("<table>{}", "<div>".repeat(100_000)),
            closed,
        ] {
            let read = parse_page(&format!("<p>first</p>{deep}"));
            assert!(read.cut);
            assert!(read.doc.root_element().text().any(|t| t == "first"));
            let deepest = read.doc.tree.nodes().map(|n| n.ancestors().count()).max();
            assert!(deepest.unwrap() < MAX_DEPTH + PIECE / 3 + 10);
        }
    }
}
