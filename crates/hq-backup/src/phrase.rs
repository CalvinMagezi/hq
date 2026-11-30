//! A backup key from a short phrase that HQ generates: seven words from the EFF short word list 1
//! (<https://www.eff.org/dice>, CC BY 3.0 US, © Electronic Frontier Foundation), kept byte for
//! byte in `eff_short_wordlist_1.txt` with its dice numbers.
//!
//! The phrase is generated, never chosen, so a fixed salt is safe: 7 words is about 72 bits and
//! nobody can precompute 2^72 Argon2id runs. That holds only for phrases from [`generate_phrase`]:
//! the derivation accepts any seven listed words, including a repeated one. Nothing calls the derivation yet; it is the library
//! half of the phone backup plan (`docs/plans/backup-on-a-phone.md`).

use std::sync::OnceLock;

use ring::rand::{SecureRandom, SystemRandom};
use zeroize::Zeroizing;

use crate::error::{BackupError, Result, refused};
use crate::key::Argon2Cost;

/// Seven words from the list: 7 * log2(1296) is about 72.4 bits.
pub const PHRASE_WORDS: usize = 7;
/// Part of the derivation, so it never changes. A new scheme gets a new version and a new salt.
pub(crate) const PHRASE_SALT_V1: &[u8; 16] = b"hq-backup-words1";
// Checked on a phone (docs/plans/backup-on-phone-findings.md); frozen for good once a release uses it.
pub(crate) const PHRASE_COST_V1: Argon2Cost = Argon2Cost {
    memory_kib: 64 * 1024,
    passes: 3,
    lanes: 1,
};

const LIST_TEXT: &str = include_str!("eff_short_wordlist_1.txt");
const LIST_LEN: usize = 1296;
/// The largest multiple of the list length that fits in 16 bits: draws at or above it are redone.
const DRAW_LIMIT: u32 = (65_536 / LIST_LEN as u32) * LIST_LEN as u32;
/// The one list word with a hyphen in it, which a hyphen used as a separator would split.
const HYPHENATED: &str = "yo-yo";

fn words() -> &'static [&'static str] {
    static WORDS: OnceLock<Vec<&'static str>> = OnceLock::new();
    WORDS.get_or_init(|| {
        LIST_TEXT
            .lines()
            .filter_map(|l| l.split_once('\t').map(|(_, w)| w))
            .collect()
    })
}

/// A fresh phrase: [`PHRASE_WORDS`] words joined by single spaces, drawn from the system's random
/// source with rejection sampling so no word is likelier than another.
pub fn generate_phrase() -> Result<Zeroizing<String>> {
    let list = words();
    let rng = SystemRandom::new();
    let mut phrase = Zeroizing::new(String::new());
    for n in 0..PHRASE_WORDS {
        let index = loop {
            let mut draw = [0u8; 2];
            rng.fill(&mut draw).map_err(|_| {
                BackupError::Refused("the system has no source of randomness".into())
            })?;
            let value = u32::from(u16::from_be_bytes(draw));
            if value < DRAW_LIMIT {
                break (value as usize) % LIST_LEN;
            }
        };
        if n > 0 {
            phrase.push(' ');
        }
        phrase.push_str(list[index]);
    }
    Ok(phrase)
}

/// Lowercases, splits on whitespace and hyphens and checks every word is on the list and that
/// there are exactly [`PHRASE_WORDS`]. The result is the canonical text the key is made from. An
/// error names a word's position, never the word.
pub(crate) fn normalise(text: &str) -> Result<Zeroizing<String>> {
    let lower = Zeroizing::new(text.to_lowercase());
    let list = words();
    let mut found: Vec<&str> = Vec::with_capacity(PHRASE_WORDS);
    let mut parts = lower
        .split(|c: char| c.is_whitespace() || c == '-')
        .filter(|p| !p.is_empty())
        .peekable();
    while let Some(part) = parts.next() {
        // "yo-yo" is a list word, so two "yo" parts in a row stand for it.
        let word = if part == "yo" && parts.peek() == Some(&"yo") {
            parts.next();
            HYPHENATED
        } else {
            part
        };
        if !list.contains(&word) {
            return refused(format!(
                "word {} is not on the backup word list",
                found.len() + 1
            ));
        }
        found.push(word);
    }
    if found.len() != PHRASE_WORDS {
        return refused(format!(
            "a backup phrase has {PHRASE_WORDS} words, this one has {}",
            found.len()
        ));
    }
    Ok(Zeroizing::new(found.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    const LIST_SHA256: &str = "8f5ca830b8bffb6fe39c9736c024a00a6a6411adb3f83a9be8bfeeb6e067ae69";

    #[test]
    fn list_has_1296_unique_lowercase_words() {
        let list = words();
        assert_eq!(list.len(), LIST_LEN);
        let unique: std::collections::BTreeSet<_> = list.iter().collect();
        assert_eq!(unique.len(), LIST_LEN);
        assert!(
            list.iter()
                .all(|w| w.chars().all(|c| c.is_ascii_lowercase() || c == '-'))
        );
        assert_eq!(
            hex::encode(Sha256::digest(LIST_TEXT.as_bytes())),
            LIST_SHA256
        );
    }

    #[test]
    fn dice_numbers_run_in_order() {
        for (i, line) in LIST_TEXT.lines().enumerate() {
            let (dice, _) = line.split_once('\t').unwrap();
            let mut n = i;
            let mut want = [b'1'; 4];
            for slot in want.iter_mut().rev() {
                *slot = b'1' + (n % 6) as u8;
                n /= 6;
            }
            assert_eq!(dice.as_bytes(), want, "line {}", i + 1);
        }
    }

    #[test]
    fn only_yo_yo_has_a_hyphen() {
        let hyphenated: Vec<_> = words().iter().filter(|w| w.contains('-')).collect();
        assert_eq!(hyphenated, [&HYPHENATED]);
    }

    #[test]
    fn a_generated_phrase_is_seven_listed_words_and_unique_each_time() {
        let a = generate_phrase().unwrap();
        let b = generate_phrase().unwrap();
        assert_eq!(a.split(' ').count(), PHRASE_WORDS);
        assert!(a.split(' ').all(|w| words().contains(&w)));
        assert_eq!(*normalise(&a).unwrap(), *a);
        assert_ne!(*a, *b);
    }

    #[test]
    fn the_draw_limit_leaves_no_bias() {
        assert_eq!(DRAW_LIMIT % LIST_LEN as u32, 0);
        assert!(65_536 - DRAW_LIMIT < LIST_LEN as u32);
    }

    #[test]
    fn every_word_is_drawn_at_roughly_the_same_rate() {
        let mut counts = std::collections::HashMap::new();
        for _ in 0..4000 {
            for w in generate_phrase().unwrap().split(' ') {
                *counts.entry(w.to_string()).or_insert(0u32) += 1;
            }
        }
        // 28000 draws over 1296 words is about 21.6 each; a bad sampler would leave gaps.
        assert!(counts.len() > 1280, "only {} words drawn", counts.len());
        assert!(counts.values().all(|&c| c < 70));
    }

    #[test]
    fn case_spaces_and_hyphens_do_not_matter() {
        let plain = normalise("acid acorn acre zone zoom junky juror").unwrap();
        for text in [
            "  ACID   Acorn\tacre\nzone zoom junky juror  ",
            "acid-acorn-acre-zone-zoom-junky-juror",
            "Acid - acorn  acre-zone\r\nzoom junky juror\n",
        ] {
            assert_eq!(*normalise(text).unwrap(), *plain, "{text:?}");
        }
    }

    #[test]
    fn yo_yo_survives_a_hyphen_or_a_space() {
        for text in [
            "acid yo-yo acre zone zoom junky juror",
            "acid yo yo acre zone zoom junky juror",
            "acid-yo-yo-acre-zone-zoom-junky-juror",
            "ACID YO-YO acre zone zoom junky juror",
        ] {
            assert_eq!(
                *normalise(text).unwrap(),
                "acid yo-yo acre zone zoom junky juror",
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_word_off_the_list_is_refused_by_position() {
        let err = normalise("acid acorn acre xylophone zoom junky juror").unwrap_err();
        let text = err.to_string();
        assert!(text.contains("word 4"), "{text}");
        assert!(!text.contains("xylophone"));
        assert!(matches!(err, BackupError::Refused(_)));
    }

    #[test]
    fn the_wrong_number_of_words_is_refused_without_naming_any() {
        for text in [
            "",
            "acid",
            "acid acorn acre zone zoom junky",
            "acid acorn acre zone zoom junky juror acid",
        ] {
            let text_err = normalise(text).unwrap_err().to_string();
            assert!(text_err.contains("7 words"), "{text_err}");
            assert!(!text_err.contains("acorn"));
        }
    }

    const TEST_PHRASE: &str = "acid acorn acre zone zoom junky juror";

    #[test]
    fn known_answer_v1() {
        let key = crate::key::phrase_key(TEST_PHRASE).unwrap();
        assert_eq!(
            hex::encode(key.as_ref()),
            "8c2d9a0637f10c11e3e93188effe9d73cc5e38f4fd35c9aaf19c0b53cc2ac7ba"
        );
        // Spelling does not change the key.
        let same = crate::key::phrase_key("ACID-acorn  acre zone zoom junky juror").unwrap();
        assert_eq!(*same, *key);
    }

    #[test]
    fn the_cost_is_inside_what_a_backup_accepts() {
        PHRASE_COST_V1.check().unwrap();
    }

    #[test]
    fn no_error_or_debug_text_holds_the_phrase() {
        let secret = crate::Secret::from_phrase(TEST_PHRASE).unwrap();
        assert_eq!(format!("{secret:?}"), "Secret(key file)");
        let err =
            crate::Secret::from_phrase("acid acorn acre xylophone zoom junky juror").unwrap_err();
        for text in [format!("{err}"), format!("{err:?}")] {
            assert!(
                !text.contains("xylophone") && !text.contains("acorn"),
                "{text}"
            );
        }
    }
}
