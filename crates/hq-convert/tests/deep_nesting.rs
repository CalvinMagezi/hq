//! Files built or damaged to nest far deeper than any real document. A few kilobytes can hold thousands of
//! levels, and a reader that runs out of stack takes the whole of HQ down with it, so each format
//! has to give an answer: a refusal, or the text.

use std::io::Write;

use hq_convert::ingest::{
    ConvertOptions, Converted, Limits, convert_bytes, read_charts, read_header_footer,
};
use hq_convert::types::ConvertError;

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const M: &str = r#"xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math""#;
const WORDS: &str = "<w:p><w:r><w:t>hello</w:t></w:r></w:p>";

fn nest(open: &str, close: &str, inner: &str, levels: usize) -> String {
    format!("{}{inner}{}", open.repeat(levels), close.repeat(levels))
}

fn zip_of(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, body) in parts {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn docx(body: &str) -> Vec<u8> {
    let xml = format!("<w:document {W} {M}><w:body>{body}</w:body></w:document>");
    zip_of(&[
        ("[Content_Types].xml", "<Types/>"),
        ("word/document.xml", &xml),
    ])
}

fn odt(body: &str) -> Vec<u8> {
    let xml = format!(
        r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:text>{body}</office:text></office:body></office:document-content>"#
    );
    zip_of(&[
        ("mimetype", "application/vnd.oasis.opendocument.text"),
        ("content.xml", &xml),
    ])
}

async fn read(bytes: Vec<u8>, ext: &str) -> Result<Converted, ConvertError> {
    convert_bytes(bytes, ext, None, &ConvertOptions::default()).await
}

/// Every way a Word or OpenDocument file nests, at `levels` levels, with its name.
fn packaged(levels: usize) -> Vec<(&'static str, Vec<u8>, &'static str)> {
    let word = |open: &str, close: &str| docx(&nest(open, close, WORDS, levels));
    let runs = nest("<w:ins>", "</w:ins>", "<w:r><w:t>hello</w:t></w:r>", levels);
    let math = nest(
        "<m:d><m:e>",
        "</m:e></m:d>",
        "<m:r><m:t>hello</m:t></m:r>",
        levels,
    );
    let open = |open: &str, close: &str| odt(&nest(open, close, "<text:p>hello</text:p>", levels));
    let spans = nest("<text:span>", "</text:span>", "hello", levels);
    vec![
        (
            "tables",
            word("<w:tbl><w:tr><w:tc>", "</w:tc></w:tr></w:tbl>"),
            "docx",
        ),
        (
            "content controls",
            word("<w:sdt><w:sdtContent>", "</w:sdtContent></w:sdt>"),
            "docx",
        ),
        (
            "tracked changes",
            docx(&format!("<w:p>{runs}</w:p>")),
            "docx",
        ),
        (
            "equations",
            docx(&format!("<w:p><m:oMath>{math}</m:oMath></w:p>")),
            "docx",
        ),
        (
            "lists",
            open(
                "<text:list><text:list-item>",
                "</text:list-item></text:list>",
            ),
            "odt",
        ),
        ("sections", open("<text:section>", "</text:section>"), "odt"),
        ("spans", odt(&format!("<text:p>{spans}</text:p>")), "odt"),
    ]
}

#[tokio::test]
async fn office_files_are_read_up_to_the_limit_and_refused_past_it() {
    // Up to three elements a level, so this is close under the limit for the deepest.
    for (name, bytes, ext) in packaged(80) {
        let read = read(bytes, ext)
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(read.markdown.contains("hello"), "{name}: {}", read.markdown);
    }
    for (name, bytes, ext) in packaged(3_000).into_iter().chain(packaged(60_000)) {
        let Err(ConvertError::TooLarge(why)) = read(bytes, ext).await else {
            panic!("{name} was not refused");
        };
        assert!(why.contains("nested too deeply"), "{name}: {why}");
    }
}

/// These run where they are called, on the caller's own stack.
#[test]
fn the_smaller_readers_stop_at_the_limit_too() {
    for levels in [120, 20_000] {
        let body = nest(
            "<w:sdt><w:sdtContent>",
            "</w:sdtContent></w:sdt>",
            WORDS,
            levels,
        );
        assert_eq!(
            read_header_footer(&docx(&body), &Limits::default()),
            Default::default()
        );
        let book = format!(
            "<workbook>{}</workbook>",
            nest("<a>", "</a>", "", levels * 2)
        );
        let xlsx = zip_of(&[("xl/workbook.xml", &book)]);
        assert!(read_charts(&xlsx, &Limits::default()).is_empty());
    }
}

#[tokio::test]
async fn xml_that_nests_too_deeply_is_kept_as_written() {
    let xml = nest("<a>", "</a>", "hello", 5_000);
    let read = read(xml.into_bytes(), "xml").await.unwrap();
    assert!(read.markdown.starts_with("```"));
    assert!(
        read.report
            .warnings
            .iter()
            .any(|w| { w.detail == "nested too deeply to read; kept as written" })
    );
}

/// Entities that open more entities nest deeper than anything written in the file.
#[tokio::test]
async fn nesting_hidden_in_entities_is_counted() {
    let mut dtd = format!("<!ENTITY e0 \"{}\">", nest("<a>", "</a>", "hello", 200));
    for n in 1..9 {
        let inner = format!("&e{};", n - 1);
        dtd += &format!("<!ENTITY e{n} \"{}\">", nest("<a>", "</a>", &inner, 200));
    }
    let xml = format!("<!DOCTYPE r [{dtd}]><r>&e8;</r>");
    let read = read(xml.into_bytes(), "xml").await.unwrap();
    assert!(read.markdown.starts_with("```"));
}

#[tokio::test]
async fn a_deep_page_keeps_its_words_and_says_what_was_lost() {
    for (open, close) in [
        ("<div>", "</div>"),
        ("<ul><li>", "</li></ul>"),
        ("<b><i>", "</i></b>"),
    ] {
        let inner = "innermost <script>hidden()</script><p hidden>secret</p>words";
        let page = format!(
            "<!doctype html><html><body><p>First.</p>{}<p>Last.</p></body></html>",
            nest(open, close, inner, 400)
        );
        let read = read(page.into_bytes(), "html").await.unwrap();
        for words in ["First.", "innermost", "words", "Last."] {
            assert!(read.markdown.contains(words), "{open}: {}", read.markdown);
        }
        assert!(!read.markdown.contains("hidden()") && !read.markdown.contains("secret"));
        let said = |w: &&hq_convert::ingest::Warning| w.detail.contains("nests very deeply");
        assert_eq!(
            read.report.warnings.iter().filter(said).count(),
            1,
            "{open}"
        );
    }
}

#[tokio::test]
async fn a_page_of_nothing_but_opening_tags_is_read_up_to_where_it_goes_deep() {
    for open in [
        "<ul><li>x",
        "<table><tr><td>x",
        "<div>x",
        "<span>x",
        "<b><i>x",
    ] {
        for levels in [3_000, 60_000] {
            let page = format!("<body><p>First.</p>{}", open.repeat(levels));
            let read = read(page.into_bytes(), "html").await.unwrap();
            assert!(read.markdown.starts_with("First."), "{open}");
        }
    }
    let page = format!("<body><p>First.</p>{}", "<ul><li>x".repeat(50_000));
    let read = read(page.into_bytes(), "html").await.unwrap();
    assert!(
        read.report
            .warnings
            .iter()
            .any(|w| w.detail.contains("read only up to there"))
    );
}

/// A list level is a number in the file, so a damaged one can name any depth. Each used to become
/// that much indent, or a place in a list of nought.
#[tokio::test]
async fn a_list_level_no_program_has_does_not_fill_the_memory() {
    const FAR: &str = "4000000000";
    let item = |text: &str| {
        format!(
            r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{FAR}"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let document = format!(
        "<w:document {W}><w:body>{}</w:body></w:document>",
        item("hello")
    );
    let numbering = format!(
        r#"<w:numbering {W}><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="{FAR}"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
    );
    let word = zip_of(&[
        ("[Content_Types].xml", "<Types/>"),
        ("word/document.xml", &document),
        ("word/numbering.xml", &numbering),
    ]);
    assert!(read(word, "docx").await.unwrap().markdown.contains("hello"));

    let slide = format!(
        r#"<p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody><a:p><a:pPr lvl="{FAR}"><a:buChar char="x"/></a:pPr><a:r><a:t>hello</a:t></a:r></a:p></p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
    );
    let deck = zip_of(&[
        ("[Content_Types].xml", "<Types/>"),
        (
            "ppt/presentation.xml",
            r#"<p:presentation xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><p:sldIdLst><p:sldId id="256" r:id="rId1"/></p:sldIdLst></p:presentation>"#,
        ),
        (
            "ppt/_rels/presentation.xml.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slides/slide1.xml"/></Relationships>"#,
        ),
        ("ppt/slides/slide1.xml", &slide),
    ]);
    assert!(read(deck, "pptx").await.unwrap().markdown.contains("hello"));

    for level in ["0", FAR] {
        let content = format!(
            r#"<office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0"><office:automatic-styles><text:list-style style:name="L1"><text:list-level-style-number text:level="{level}"/></text:list-style></office:automatic-styles><office:body><office:text><text:list text:style-name="L1"><text:list-item><text:p>hello</text:p></text:list-item></text:list></office:text></office:body></office:document-content>"#
        );
        let odt = zip_of(&[
            ("mimetype", "application/vnd.oasis.opendocument.text"),
            ("content.xml", &content),
        ]);
        assert!(read(odt, "odt").await.unwrap().markdown.contains("hello"));
    }
}
