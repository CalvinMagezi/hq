use super::*;

fn vault(note: &str) -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("Notebooks/Assets")).unwrap();
    std::fs::write(d.path().join("Notebooks/n.md"), note).unwrap();
    d
}

fn png(d: &tempfile::TempDir, rel: &str) {
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(2, 2)
        .write_to(&mut buf, image::ImageFormat::Png)
        .unwrap();
    std::fs::write(d.path().join(rel), buf.into_inner()).unwrap();
}

const NOTE: &str = "---\nsuite_kind: doc\n---\n# Plan\n\n## Market\n\nText.\n\n![Women sorting matooke at a market stall](Assets/market.png)\n\n## Team\n\n![](Assets/team.png)\n\n## Empty one\n";

#[test]
fn images_are_read_with_their_alt_and_a_title_is_not_part_of_the_path() {
    let found = images_in(
        "a ![alt one](p/a.png \"a brief\") and ![](b.webp) and ![x](https://example.com/c.png)",
    );
    assert_eq!(
        found,
        vec![
            ("alt one".to_string(), "p/a.png".to_string()),
            (String::new(), "b.webp".to_string()),
            ("x".to_string(), "https://example.com/c.png".to_string()),
        ]
    );
}

#[test]
fn a_link_resolves_from_the_notes_folder_and_remote_or_escaping_links_do_not() {
    assert_eq!(
        resolve("Notebooks/n.md", "Assets/a.png").as_deref(),
        Some("Notebooks/Assets/a.png")
    );
    assert_eq!(
        resolve("Notebooks/n.md", "../_media/b.webp").as_deref(),
        Some("_media/b.webp")
    );
    assert_eq!(
        resolve("n.md", "Assets/a.png").as_deref(),
        Some("Assets/a.png")
    );
    assert!(resolve("Notebooks/n.md", "https://example.com/a.png").is_none());
    assert!(resolve("Notebooks/n.md", "/etc/a.png").is_none());
    assert!(resolve("n.md", "../a.png").is_none());
    assert!(resolve("Notebooks/n.md", "Assets/a.txt").is_none());
}

#[test]
fn slots_list_which_pictures_are_in_place_and_which_part_holds_them() {
    let d = vault(NOTE);
    png(&d, "Notebooks/Assets/market.png");
    let doc = Document::parse(NOTE);
    let l = list(d.path(), "Notebooks/n.md", &doc);
    assert_eq!(l["open"], 1);
    let rows = l["slots"].as_array().unwrap();
    assert_eq!(rows[0]["part"], "section:Market");
    assert_eq!(rows[0]["filled"], true);
    assert_eq!(rows[1]["part"], "section:Team");
    assert_eq!(rows[1]["filled"], false);
}

#[test]
fn lint_names_a_picture_with_no_alt_one_that_never_arrived_and_an_empty_section() {
    let d = vault(NOTE);
    png(&d, "Notebooks/Assets/market.png");
    let doc = Document::parse(NOTE);
    let issues = lint(d.path(), "Notebooks/n.md", &doc);
    assert!(
        issues
            .iter()
            .any(|i| i.contains("no alt text") && i.contains("section:Team")),
        "{issues:?}"
    );
    assert!(
        issues
            .iter()
            .any(|i| i.contains("not in place yet") && i.contains("team.png")),
        "{issues:?}"
    );
    assert!(
        issues
            .iter()
            .any(|i| i.contains("\"Empty one\"") && i.contains("nothing under it")),
        "{issues:?}"
    );
    assert!(
        !issues.iter().any(|i| i.contains("market.png")),
        "a filled picture is fine: {issues:?}"
    );
}

#[test]
fn a_clean_note_has_no_lint() {
    let d = vault(
        "---\nsuite_kind: doc\n---\n# Plan\n\n## Market\n\nText.\n\n![A stall](Assets/market.png)\n",
    );
    png(&d, "Notebooks/Assets/market.png");
    let doc = Document::parse(&std::fs::read_to_string(d.path().join("Notebooks/n.md")).unwrap());
    assert!(lint(d.path(), "Notebooks/n.md", &doc).is_empty());
}

#[test]
fn code_blocks_are_not_read_for_pictures() {
    let d = vault("---\nsuite_kind: doc\n---\n## A\n\n```\n![x](nothing.png)\n```\n");
    let doc = Document::parse(&std::fs::read_to_string(d.path().join("Notebooks/n.md")).unwrap());
    assert!(scan(d.path(), "Notebooks/n.md", &doc).is_empty());
}

fn png_bytes(w: u32, h: u32) -> Vec<u8> {
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(w, h)
        .write_to(&mut buf, image::ImageFormat::Png)
        .unwrap();
    buf.into_inner()
}

#[test]
fn a_picture_fills_its_slot_and_the_lint_goes_quiet() {
    let d = vault(NOTE);
    let placed = fill(
        d.path(),
        "Notebooks/n.md",
        "Assets/team.png",
        &png_bytes(10, 10),
    )
    .unwrap();
    assert_eq!(placed, "Notebooks/Assets/team.png");
    assert!(d.path().join(&placed).is_file());
    let doc = Document::parse(NOTE);
    let issues = lint(d.path(), "Notebooks/n.md", &doc);
    assert!(
        !issues
            .iter()
            .any(|i| i.contains("team.png") && i.contains("not in place")),
        "{issues:?}"
    );
    // The slot is full now, so a second picture is refused.
    let e = fill(
        d.path(),
        "Notebooks/n.md",
        "Assets/team.png",
        &png_bytes(5, 5),
    )
    .unwrap_err();
    assert!(e.to_string().contains("already in place"), "{e}");
}

#[test]
fn a_big_picture_is_scaled_down_and_a_jpg_slot_gets_a_jpeg() {
    let d = vault("---\nsuite_kind: doc\n---\n## A\n\n![Hero](Assets/hero.jpg)\n");
    let rel = fill(
        d.path(),
        "Notebooks/n.md",
        "Assets/hero.jpg",
        &png_bytes(4800, 1200),
    )
    .unwrap();
    let bytes = std::fs::read(d.path().join(&rel)).unwrap();
    assert_eq!(&bytes[..3], &[0xff, 0xd8, 0xff], "a jpeg");
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(&bytes))
        .with_guessed_format()
        .unwrap()
        .into_dimensions()
        .unwrap();
    assert_eq!((w, h), (MAX_EDGE, MAX_EDGE / 4));
}

#[test]
fn things_that_are_not_pictures_or_not_slots_are_refused_and_nothing_is_written() {
    let d = vault(NOTE);
    let e = fill(
        d.path(),
        "Notebooks/n.md",
        "Assets/team.png",
        b"not a picture",
    )
    .unwrap_err();
    assert!(
        e.to_string().contains("not a picture") || e.to_string().contains("could not be read"),
        "{e}"
    );
    assert!(!d.path().join("Notebooks/Assets/team.png").exists());
    let e = fill(
        d.path(),
        "Notebooks/n.md",
        "Assets/other.png",
        &png_bytes(2, 2),
    )
    .unwrap_err();
    assert!(e.to_string().contains("has no picture"), "{e}");
    let e = fill(
        d.path(),
        "Notebooks/n.md",
        "https://example.com/x.png",
        &png_bytes(2, 2),
    )
    .unwrap_err();
    assert!(
        e.to_string().contains("has no picture") || e.to_string().contains("not a picture inside"),
        "{e}"
    );
}

#[test]
fn a_slot_in_a_private_folder_or_with_another_extension_is_refused() {
    let d =
        vault("---\nsuite_kind: doc\n---\n## A\n\n![x](../_data/x.png)\n\n![y](Assets/y.webp)\n");
    let e = fill(
        d.path(),
        "Notebooks/n.md",
        "../_data/x.png",
        &png_bytes(2, 2),
    )
    .unwrap_err();
    assert!(e.to_string().contains("private"), "{e}");
    let e = fill(
        d.path(),
        "Notebooks/n.md",
        "Assets/y.webp",
        &png_bytes(2, 2),
    )
    .unwrap_err();
    assert!(e.to_string().contains(".png or .jpg"), "{e}");
}

#[test]
fn the_open_pictures_of_a_part_are_listed_with_their_brief() {
    let d = vault(NOTE);
    png(&d, "Notebooks/Assets/market.png");
    let doc = Document::parse(NOTE);
    assert!(open_in_part(d.path(), "Notebooks/n.md", &doc, "section:Market").is_empty());
    assert_eq!(
        open_in_part(d.path(), "Notebooks/n.md", &doc, "section:Team"),
        vec![("Assets/team.png".to_string(), String::new())]
    );
}
