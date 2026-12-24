//! Words changed in a Word file and a deck made somewhere else.

use std::io::{Cursor, Read, Write};

use hq_suite_patch::{PatchError, TextChange, TextFile, patch_text, read_text};
use zip::write::SimpleFileOptions;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";

fn pack(parts: &[(&str, String)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, text) in parts {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(text.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
    out
}

fn body() -> String {
    format!(
        concat!(
            r#"<w:document xmlns:w="{w}"><w:body>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Milk delivery quote</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Dear </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>John</w:t></w:r><w:r><w:t>, the price is 1,800.</w:t></w:r></w:p>"#,
            r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Litres</w:t></w:r></w:p></w:tc><w:tc><w:p><w:pPr><w:rPr><w:i/></w:rPr></w:pPr></w:p></w:tc></w:tr></w:tbl>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r><w:fldSimple w:instr="PAGE"><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p>"#,
            r#"<w:p><w:r><w:t>Signed</w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#
        ),
        w = W
    )
}

fn docx() -> Vec<u8> {
    let header =
        format!(r#"<w:hdr xmlns:w="{W}"><w:p><w:r><w:t>Farm 2025</w:t></w:r></w:p></w:hdr>"#);
    pack(&[
        ("word/document.xml", body()),
        ("word/header1.xml", header),
        ("word/styles.xml", "<kept/>".into()),
    ])
}

fn set(n: usize, text: &str) -> TextChange {
    TextChange::Set {
        n,
        text: text.into(),
    }
}

fn find(find: &str, replace: &str) -> TextChange {
    TextChange::Find {
        find: find.into(),
        replace: replace.into(),
        n: None,
        all: false,
    }
}

fn words(bytes: &[u8], kind: TextFile) -> Vec<String> {
    read_text(bytes, kind)
        .unwrap()
        .into_iter()
        .map(|b| b.text)
        .collect()
}

#[test]
fn a_word_file_reads_as_numbered_paragraphs() {
    let blocks = read_text(&docx(), TextFile::Docx).unwrap();
    let texts: Vec<_> = blocks.iter().map(|b| b.text.as_str()).collect();
    assert_eq!(
        texts,
        [
            "Milk delivery quote",
            "Dear John, the price is 1,800.",
            "Litres",
            "",
            "Page 1",
            "Signed",
            "Farm 2025"
        ]
    );
    assert_eq!(blocks[0].style.as_deref(), Some("Heading1"));
    assert!(blocks[3].in_table);
    assert_eq!(blocks[6].place, "header");
}

#[test]
fn only_the_words_that_differ_are_rewritten_and_each_run_keeps_its_look() {
    let done = patch_text(
        &docx(),
        TextFile::Docx,
        &[
            set(2, "Dear Mary, the price is 2,000."),
            find("2025", "2026"),
        ],
    )
    .unwrap();
    let xml = part(&done.bytes, "word/document.xml");
    assert!(
        xml.contains(r#"<w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Mary</w:t>"#),
        "{xml}"
    );
    assert!(xml.contains("2,000."), "{xml}");
    assert!(
        xml.contains(r#"<w:t xml:space="preserve">Dear </w:t>"#),
        "{xml}"
    );
    assert!(part(&done.bytes, "word/header1.xml").contains("Farm 2026"));
    assert_eq!(part(&done.bytes, "word/styles.xml"), "<kept/>");
    assert_eq!(done.changed.len(), 2, "{:?}", done.changed);
}

#[test]
fn paragraphs_are_added_filled_and_removed_without_moving_the_numbers_asked_for() {
    let done = patch_text(
        &docx(),
        TextFile::Docx,
        &[
            TextChange::Insert {
                after: 2,
                text: "Delivery is daily.\nPayment in 7 days.".into(),
            },
            set(4, "40 a day"),
            TextChange::Delete { n: 6 },
        ],
    )
    .unwrap();
    assert_eq!(
        words(&done.bytes, TextFile::Docx),
        [
            "Milk delivery quote",
            "Dear John, the price is 1,800.",
            "Delivery is daily.",
            "Payment in 7 days.",
            "Litres",
            "40 a day",
            "Page 1",
            "Farm 2025"
        ]
    );
    let xml = part(&done.bytes, "word/document.xml");
    // The empty cell took the look kept for it.
    assert!(
        xml.contains(r#"<w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve">40 a day</w:t></w:r>"#),
        "{xml}"
    );
}

#[test]
fn what_would_be_undone_or_break_the_file_is_refused() {
    let refused =
        |change: TextChange| match patch_text(&docx(), TextFile::Docx, &[change]).unwrap_err() {
            PatchError::Refused(why) => why,
            other => panic!("{other:?}"),
        };
    assert!(refused(set(5, "Page 2")).contains("filled in by the program"));
    assert!(refused(TextChange::Delete { n: 3 }).contains("only paragraph"));
    assert!(refused(find("e", "x")).contains("times"));
    assert!(refused(find("nothing like it", "x")).contains("not in the file"));
    assert!(refused(set(99, "x")).contains("no paragraph 99"));
}

fn deck() -> Vec<u8> {
    let slide = |words: &str| {
        format!(
            concat!(
                r#"<p:sld xmlns:p="{p}" xmlns:a="{a}"><p:cSld><p:spTree><p:sp><p:txBody>"#,
                r#"<a:p><a:r><a:rPr lang="en" b="1"/><a:t>{words}</a:t></a:r></a:p>"#,
                r#"<a:p><a:endParaRPr lang="en" sz="1800"/></a:p>"#,
                r#"</p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#
            ),
            p = P,
            a = A,
            words = words
        )
    };
    let presentation = format!(
        r#"<p:presentation xmlns:p="{P}" xmlns:r="{R}"><p:sldIdLst><p:sldId id="256" r:id="rId3"/><p:sldId id="257" r:id="rId2"/></p:sldIdLst></p:presentation>"#
    );
    let rel = |id: &str, kind: &str, target: &str| {
        format!(r#"<Relationship Id="{id}" Type="{R}/{kind}" Target="{target}"/>"#)
    };
    let rels = |inner: String| {
        format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{inner}</Relationships>"#
        )
    };
    pack(&[
        ("ppt/presentation.xml", presentation),
        (
            "ppt/_rels/presentation.xml.rels",
            rels(
                rel("rId2", "slide", "slides/slide1.xml")
                    + &rel("rId3", "slide", "slides/slide2.xml"),
            ),
        ),
        ("ppt/slides/slide1.xml", slide("Second shown")),
        ("ppt/slides/slide2.xml", slide("First shown")),
        (
            "ppt/slides/_rels/slide2.xml.rels",
            rels(rel("rId1", "notesSlide", "../notesSlides/notesSlide1.xml")),
        ),
        ("ppt/notesSlides/notesSlide1.xml", slide("Say this")),
    ])
}

#[test]
fn a_deck_is_read_in_the_order_it_shows_and_changed_in_place() {
    let blocks = read_text(&deck(), TextFile::Pptx).unwrap();
    let seen: Vec<_> = blocks
        .iter()
        .map(|b| (b.place.as_str(), b.text.as_str()))
        .collect();
    assert_eq!(
        seen,
        [
            ("slide 1", "First shown"),
            ("slide 1", ""),
            ("slide 1 notes", "Say this"),
            ("slide 1 notes", ""),
            ("slide 2", "Second shown"),
            ("slide 2", ""),
        ]
    );
    let done = patch_text(
        &deck(),
        TextFile::Pptx,
        &[set(1, "First & best"), set(2, "A new line")],
    )
    .unwrap();
    let xml = part(&done.bytes, "ppt/slides/slide2.xml");
    assert!(
        xml.contains(r#"<a:rPr lang="en" b="1"/><a:t>First &amp; best</a:t>"#),
        "{xml}"
    );
    assert!(
        xml.contains(
            r#"<a:r><a:rPr lang="en" sz="1800"/><a:t>A new line</a:t></a:r><a:endParaRPr"#
        ),
        "{xml}"
    );
    // The other slide and the notes are the same bytes.
    for name in ["ppt/slides/slide1.xml", "ppt/notesSlides/notesSlide1.xml"] {
        assert_eq!(part(&done.bytes, name), part(&deck(), name));
    }
}

#[test]
fn a_file_nested_deeper_than_any_office_file_is_refused_not_crashed_on() {
    for tag in ["w:sdt", "w:p"] {
        let deep = format!(
            r#"<w:document xmlns:w="{W}"><w:body><w:p>{}<w:r><w:t>x</w:t></w:r>{}</w:p></w:body></w:document>"#,
            format!("<{tag}>").repeat(200_000),
            format!("</{tag}>").repeat(200_000),
        );
        let file = pack(&[("word/document.xml", deep)]);
        let err = read_text(&file, TextFile::Docx).unwrap_err();
        assert!(matches!(err, PatchError::Unreadable(_)), "{err}");
    }
}
