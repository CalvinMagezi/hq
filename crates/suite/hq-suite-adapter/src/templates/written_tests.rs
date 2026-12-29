//! Written templates. The companies are made up.

use super::*;

fn vault_with(files: &[(&str, &str)]) -> tempfile::TempDir {
    let v = tempfile::tempdir().unwrap();
    for (rel, text) in files {
        let path = v.path().join("Notebooks/Projects").join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    v
}

const KIT: (&str, &str) = (
    "Northwind/Branding/brand-kit.md",
    "```yaml\nbrand: northwind\nprimary_color: \"#0A7F8C\"\nfont: Poppins\n```\n",
);

fn built_in(name: &str) -> Written {
    load(Path::new("/nowhere"), name, None).unwrap().unwrap()
}

fn at(text: &str, what: &str) -> usize {
    text.find(what)
        .unwrap_or_else(|| panic!("no `{what}` in\n{text}"))
}

#[test]
fn every_built_in_template_outlines_with_no_guidance_left_in_the_note() {
    for name in names() {
        let t = built_in(name);
        let got = t.outline();
        assert!(!got.markdown.contains("<!--"), "{name}: {}", got.markdown);
        assert!(!got.markdown.contains('{'), "{name}: {}", got.markdown);
        assert!(got.markdown.contains("_drafting_"), "{name}");
        assert!(!got.to_write.is_empty() && got.to_write.iter().all(|(_, w)| w.len() > 20));
        assert!(
            crate::quality::placeholders(&got.markdown).is_some(),
            "{name}: the check must refuse an unfinished note"
        );
    }
    assert_eq!(built_in("board-deck").kind, Kind::Slides);
    assert!(
        load(Path::new("/nowhere"), "invoice", None)
            .unwrap()
            .is_none()
    );
    assert!(load(Path::new("/nowhere"), "../x", None).unwrap().is_none());
}

#[test]
fn a_written_proposal_keeps_its_words_and_order_and_gains_the_signature_block() {
    let got = built_in("proposal").fill(
        "Opening line.\n\n## 1. Our understanding\n\nThey need forms.\n\n## Fees\n\n| a | b |\n|---|---|\n| Total | 5 |\n\n## Annex\n\nMore.",
    );
    assert!(at(&got.markdown, "Opening line.") < at(&got.markdown, "## 1. Our understanding"));
    assert!(
        at(&got.markdown, "## Annex") < at(&got.markdown, "## Agreement"),
        "nothing it follows is there, so it goes last: {}",
        got.markdown
    );
    assert_eq!(got.added, ["Agreement"]);
    let missing: Vec<&str> = got.to_write.iter().map(|(h, _)| h.as_str()).collect();
    assert_eq!(
        missing,
        [
            "Summary",
            "What we will do",
            "What you will receive",
            "Timeline",
            "Payment"
        ]
    );
    assert!(got.optional.iter().any(|(h, _)| h == "Why us"));
    assert!(
        !got.markdown.contains("_drafting_"),
        "no holes: {}",
        got.markdown
    );

    let signed = built_in("proposal").fill("## Acceptance\n\nSign here.");
    assert!(
        signed.added.is_empty(),
        "it has its own: {}",
        signed.markdown
    );
}

#[test]
fn a_letter_is_dated_once() {
    let today = chrono::Local::now().format("%-d %B %Y").to_string();
    let t = built_in("letter");
    let got = t.fill("The Head Teacher\nExample School\n\nDear Sir or Madam,\n\nHello.");
    assert!(
        got.markdown
            .starts_with(&format!("{today}\n\nThe Head Teacher"))
    );
    for dated in [
        "3 March 2027",
        "March 3, 2027",
        "2027-03-03",
        "Kampala, 3rd March 2027",
    ] {
        let got = t.fill(&format!("{dated}\n\nThe Head Teacher"));
        assert!(!got.markdown.contains(&today), "{dated}: {}", got.markdown);
    }
    let prose = t.fill("The Head Teacher\n\nDear Madam,\n\nYour letter of 3 March 2027 asked for the fees of the coming term.");
    assert!(prose.markdown.starts_with(&today), "{}", prose.markdown);
}

#[test]
fn a_company_version_wins_and_its_standard_text_goes_in_its_place() {
    let own = "---\nsuite_kind: doc\nsuite_cover: \"Northwind | {year}\"\n---\n# Proposal\n\n## About Northwind\n\nWe fix pumps.\n\n## Price\n\n<!-- write: The table. -->\n\n## Payment\n\nHalf on signing, half on delivery.\n";
    let v = vault_with(&[
        KIT,
        ("Northwind/Branding/Templates/proposal.md", own),
        ("Northwind/Branding/Templates/proposal-long.docx", "x"),
        (
            "Northwind/Branding/Templates/quotation.md",
            "## Items\n\n<!-- write: Items. -->\n",
        ),
        ("Northwind/Branding/Templates/Not A Name.md", "x"),
    ]);
    let t = load(v.path(), "proposal", Some("northwind"))
        .unwrap()
        .unwrap();
    assert_eq!(
        t.own_note.as_deref(),
        Some("Notebooks/Projects/Northwind/Branding/Templates/proposal.md")
    );
    assert_eq!(t.own_files.len(), 1);
    let year = chrono::Local::now().format("%Y").to_string();
    assert_eq!(
        t.style.cover.as_deref(),
        Some(format!("Northwind | {year}").as_str())
    );
    let got = t.fill("## Price\n\n100\n\n## Notes\n\nn");
    let order =
        ["## About Northwind", "## Price", "## Payment", "## Notes"].map(|h| at(&got.markdown, h));
    assert!(order.is_sorted(), "{}", got.markdown);
    assert!(got.markdown.contains("Half on signing"));

    assert!(
        load(v.path(), "proposal", None)
            .unwrap()
            .unwrap()
            .own_note
            .is_none()
    );
    assert!(
        load(v.path(), "proposal", Some("none"))
            .unwrap()
            .unwrap()
            .own_note
            .is_none()
    );
    assert_eq!(
        own_names(v.path()),
        [("quotation".to_string(), "northwind".to_string())]
    );
    let err = load(v.path(), "quotation", None).unwrap_err().to_string();
    assert!(err.contains("`brand` northwind"), "{err}");
    assert!(
        load(v.path(), "quotation", Some("northwind"))
            .unwrap()
            .is_some()
    );
}

#[test]
fn a_broken_company_template_is_named_and_a_slide_keeps_its_notes() {
    let v = vault_with(&[
        KIT,
        (
            "Northwind/Branding/Templates/letter.md",
            "---\nsuite_layout: poster\n---\nx\n",
        ),
        (
            "Northwind/Branding/Templates/deck.md",
            "---\nsuite_kind: slides\n---\n## Who we are\n<!-- layout: two-column -->\n\n- a\n\n## Point\n\n<!-- write: It. -->\n\n## Thank you\n\n- Call us\n",
        ),
    ]);
    let err = format!(
        "{:#}",
        load(v.path(), "letter", Some("northwind")).unwrap_err()
    );
    assert!(err.contains("letter.md") && err.contains("poster"), "{err}");
    let deck = load(v.path(), "deck", Some("northwind")).unwrap().unwrap();
    let got = deck.fill("## Rent is 40% of costs\n\n- a");
    let order = ["## Who we are", "## Rent is 40%", "## Thank you"].map(|h| at(&got.markdown, h));
    assert!(order.is_sorted(), "{}", got.markdown);
    assert!(got.markdown.contains("<!-- layout: two-column -->"));
    assert!(got.to_write.is_empty(), "headlines are not names: {got:?}");
}

#[test]
fn a_heading_inside_a_code_block_is_not_a_part() {
    let got = built_in("proposal").fill("## Summary\n\n```\n## Price\n```\n");
    assert!(got.to_write.iter().any(|(h, _)| h == "Price"));
    assert!(got.markdown.contains("```\n## Price\n```"));
}
