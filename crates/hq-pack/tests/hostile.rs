//! The pack is untrusted: no input may panic, hang or run out of stack.

mod common;

use common::{fixture, manifest};
use hq_pack::{validate_bytes, validate_text};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};

fn light() -> Vec<u8> {
    std::fs::read(fixture("light-example").join("pack.yaml")).expect("fixture")
}

#[test]
fn random_bytes_never_panic() {
    let mut rng = StdRng::seed_from_u64(7);
    for _ in 0..3000 {
        let len = rng.gen_range(0..2000);
        let bytes: Vec<u8> = (0..len).map(|_| rng.r#gen()).collect();
        let _ = validate_bytes(&bytes);
        // Mostly printable, so the parser runs instead of stopping at the UTF-8 check.
        let printable: Vec<u8> = bytes
            .iter()
            .map(|b| if *b < 0xC0 { b % 95 + 32 } else { *b })
            .collect();
        let _ = validate_bytes(&printable);
    }
}

#[test]
fn random_text_from_yaml_punctuation_never_panics() {
    let mut rng = StdRng::seed_from_u64(11);
    let alphabet: Vec<char> = "abc: -[]{}&*!|>'\"#%@`,\n\t \u{e9}\u{1F600}0123456789"
        .chars()
        .collect();
    for _ in 0..3000 {
        let len = rng.gen_range(0..600);
        let text: String = (0..len)
            .map(|_| alphabet[rng.gen_range(0..alphabet.len())])
            .collect();
        let _ = validate_text(&text);
        let _ = validate_text(&manifest(&text));
    }
}

#[test]
fn every_truncation_of_a_valid_pack_is_answered() {
    let full = light();
    for end in 0..=full.len() {
        let _ = validate_bytes(&full[..end]);
    }
    assert!(validate_bytes(&full).is_ok());
}

#[test]
fn every_single_byte_change_of_a_valid_pack_is_answered() {
    let full = light();
    let mut rng = StdRng::seed_from_u64(3);
    for i in 0..full.len() {
        let mut copy = full.clone();
        copy[i] = rng.r#gen();
        let _ = validate_bytes(&copy);
    }
}

#[test]
fn deep_nesting_is_refused_not_overflowed() {
    for open in ["[", "{a: ", "- ", "? "] {
        let text = format!("schema: 1\nname: n\nversion: 1\nx: {}", open.repeat(50_000));
        let started = std::time::Instant::now();
        assert!(validate_text(&text).is_err());
        assert!(
            started.elapsed().as_secs() < 30,
            "{open:?} took {:?}",
            started.elapsed()
        );
    }
    let text = format!("x: {}1{}", "[".repeat(100_000), "]".repeat(100_000));
    assert_eq!(
        validate_text(&text).unwrap_err(),
        [hq_pack::Problem::TooComplex]
    );
    let block: String = (0..400).map(|i| format!("{}a:\n", " ".repeat(i))).collect();
    assert_eq!(
        validate_text(&block).unwrap_err(),
        [hq_pack::Problem::TooComplex]
    );
}

#[test]
fn nesting_is_bounded_by_depth_not_by_bracket_count() {
    let nest = |n: usize| format!("x: {}1{}", "[".repeat(n), "]".repeat(n));
    assert_eq!(
        validate_text(&nest(70)).unwrap_err(),
        [hq_pack::Problem::TooComplex]
    );
    let ps = validate_text(&nest(50)).unwrap_err();
    assert!(!ps.contains(&hq_pack::Problem::TooComplex), "{ps:?}");
}

#[test]
fn many_placeholder_overrides_are_not_too_complex() {
    use hq_pack::{BaseEntry, catalogue};
    let mut text = manifest("strings:\n");
    for (key, entry) in catalogue() {
        if let BaseEntry::Sentence { args } = entry
            && !args.is_empty()
        {
            let body: Vec<String> = args.iter().map(|a| format!("{{{a}}}")).collect();
            text.push_str(&format!("  {key}: \"{} x\"\n", body.join(" ")));
        }
    }
    assert!(text.matches('{').count() > 1000, "fixture too small");
    let ps = validate_text(&text);
    assert!(ps.is_ok(), "{ps:?}");
}

#[test]
fn a_flood_of_keys_and_documents_is_bounded() {
    let mut text = manifest("");
    for i in 0..20_000 {
        text.push_str(&format!("k{i}: 1\n"));
    }
    assert!(validate_text(&text).is_err());
    assert!(validate_text("---\nschema: 1\n---\nschema: 1\n").is_err());
}
