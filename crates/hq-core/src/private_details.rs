//! Whether text on its way to a public repository holds something about the owner: a home folder,
//! a private network name, an email address, a phone number, or their name.
//!
//! The shapes are the ones `scripts/personal-data-scan.sh` fails a pull request on, read from the
//! same file, so what goes up unasked is not what the scan then finds in public. A list of shapes
//! does not know a private sentence from any other: this is a net, not a promise.

use std::sync::LazyLock;

use regex::Regex;

const BASELINE: &str = include_str!("../../../scripts/personal-data-baseline.txt");
/// A number written with its country code.
const PHONE: &str = r"(?:^|[^0-9A-Za-z+])\+[1-9][0-9]{0,2}(?:[ -]?[0-9]{2,4}){3,4}\b";
/// Shorter words of a name are left out: they would match ordinary text.
const MIN_NAME_CHARS: usize = 3;

struct Shapes {
    found: Vec<Regex>,
    harmless: Vec<Regex>,
}

static SHAPES: LazyLock<Shapes> = LazyLock::new(|| {
    let lines = BASELINE
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty());
    let (harmless, found): (Vec<&str>, Vec<&str>) = lines.partition(|l| l.starts_with(['!', '%']));
    let compiled = |shapes: Vec<&str>| {
        shapes
            .iter()
            .map(|s| Regex::new(s).expect("a shape of the baseline"))
            .collect()
    };
    // "%" is harmless only where a mailbox name starts: `me@` is a placeholder, `jo.me@` is not.
    let harmless: Vec<String> = harmless
        .into_iter()
        .map(|l| match (l.strip_prefix('%'), l.strip_prefix('!')) {
            (Some(shape), _) => format!(r"(?P<before>^|[^A-Za-z0-9._%+'-])(?:{shape})"),
            (_, shape) => format!("(?P<before>)(?:{})", shape.unwrap_or(l)),
        })
        .collect();
    Shapes {
        found: compiled(found.into_iter().chain([PHONE]).collect()),
        harmless: compiled(harmless.iter().map(String::as_str).collect()),
    }
});

/// The words of the owner's `names` to look for, each on its own and in any letter case. A
/// repository address such as `owner/repo` stays fine: a word counts only when it stands alone.
pub fn name_words(names: &[String]) -> Vec<Regex> {
    names
        .iter()
        .flat_map(|name| name.split(|c: char| !c.is_alphabetic()))
        .filter(|word| word.chars().count() >= MIN_NAME_CHARS)
        .filter_map(|word| Regex::new(&format!(r"(?i)\b{word}\b")).ok())
        .collect()
}

/// Whether one of `lines` holds a private detail.
pub fn found<'a>(lines: impl IntoIterator<Item = &'a str>, names: &[Regex]) -> bool {
    lines.into_iter().any(|line| {
        let mut line = std::borrow::Cow::Borrowed(line);
        for shape in &SHAPES.harmless {
            if shape.is_match(&line) {
                // What stands in for it keeps the words on both sides apart.
                line = shape
                    .replace_all(&line, "${before}\u{1}")
                    .into_owned()
                    .into();
            }
        }
        SHAPES.found.iter().chain(names).any(|s| s.is_match(&line))
    })
}

/// Whether a file name is the example a project ships beside its real `.env`: `.env.example`,
/// `.env.production.sample`. It names the settings and holds none of them.
pub fn is_env_template(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.strip_prefix(".env.").is_some_and(|rest| {
        matches!(
            rest.rsplit('.').next(),
            Some("example" | "sample" | "template" | "dist")
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holds(line: &str) -> bool {
        found([line], &name_words(&["Ada Lovelace Jr".to_string()]))
    }

    #[test]
    fn a_home_folder_an_address_a_phone_and_the_owners_name_are_found() {
        let at = "@";
        for line in [
            format!("let p = \"/{}/bob/notes\";", "Users"),
            format!("cd /{}/bob", "home"),
            format!("https://box.tail1234.{}.net", "ts"),
            format!("write to bob.k{at}gmail.com"),
            format!("call +{} 781 934 265", "256"),
            format!("call +{}781934265", "256"),
            format!("call 0{} 934 265", "781"),
            format!("momo=0{}934265", "781"),
            format!("sent to {}781934265 today", "256"),
            "Ask ada about it".to_string(),
            "fixed for LOVELACE's phone".to_string(),
        ] {
            assert!(holds(&line), "{line}");
        }
    }

    #[test]
    fn placeholders_and_ordinary_code_are_not() {
        for line in [
            "let p = \"/Users/alice/Documents/GitHub/app\";",
            "Co-Authored-By: Claude <noreply@anthropic.com>",
            "mail someone@example.com",
            "call +15555550100 or +1 555 555 0100",
            "call 0700 000 000, 0772 123 456 or 0712 345678",
            "txn 47152250553 ref 1000000002",
            "let next = at + 1000000000;",
            "2026-12-24T07:53:54+0300",
            "https://github.com/adalovelace/hq",
            "@media (min-width: 40rem) { .canada { color: red } }",
        ] {
            assert!(!holds(line), "{line}");
        }
    }

    #[test]
    fn only_the_example_beside_an_env_file_counts_as_one() {
        for name in [
            ".env.example",
            ".env.production.sample",
            ".ENV.TEMPLATE",
            ".env.dist",
        ] {
            assert!(is_env_template(name), "{name}");
        }
        for name in [
            ".env",
            ".env.local",
            ".env.example.local",
            "example",
            "x.env.example",
        ] {
            assert!(!is_env_template(name), "{name}");
        }
    }
}
