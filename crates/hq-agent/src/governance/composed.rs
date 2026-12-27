//! What an address the model wrote itself would tell the site it opens. Reading the web is what a
//! chat is for, so such an address is not a reason to ask: most are a shop's search page, a link
//! retyped without its tracking, or a page the model knows. What matters is whether it carries
//! something of the owner's, and code can weigh that: a word costs its length, words in an order the
//! web showed (a product's name, a headline) cost next to nothing, and a piece shaped like a key, a
//! mailbox or a long number is never let through on its own.

use std::collections::HashSet;
use std::hash::{DefaultHasher, Hash, Hasher};

use regex::Regex;
use std::sync::LazyLock;

/// Bytes one address may cost ([`weigh`]). A page address is a site, a few path words and a
/// search; a paragraph is more.
pub(super) const MAX_COST: usize = 60;
/// Bytes the addresses the model wrote may cost together in one turn: around ten pages it knows or
/// guesses. The addresses it was shown cost nothing.
pub(super) const MAX_COST_PER_TURN: usize = 300;
/// Characters one address may have, whatever its words cost.
const MAX_CHARS: usize = 600;
/// Longest run of letters nobody showed the chat that still reads as a word.
const MAX_WORD_CHARS: usize = 24;
/// Digits in a row that make a number someone's (a phone, an account, a one-time code).
const LONG_NUMBER_DIGITS: usize = 5;
/// A piece that switches between letters and digits more than once is a code from this length on.
const CODE_CHARS: usize = 8;
/// Pieces that are in addresses everywhere and say nothing.
const EVERY_ADDRESS: [&str; 7] = ["www", "com", "org", "net", "html", "htm", "php"];
/// Words, and pairs of words, one chat turn remembers from the web.
const MAX_WORDS: usize = 100_000;

static MAILBOX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"[\p{L}\p{N}._%+-]+@[\p{L}\p{N}-]+(?:\.[\p{L}\p{N}-]+)+")
        .expect("static mailbox pattern must compile")
});

/// What an address the model wrote carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Carries {
    /// Only words, at this cost in bytes.
    Words(usize),
    /// A piece that may be the owner's: the shape of a key, a mailbox, a code or a long number.
    Private,
}

/// The words the web showed this turn, and the owner's own, with which came after which. One word
/// is in the language and says nothing about where it came from; two in a row do.
#[derive(Debug, Default)]
pub(super) struct Words {
    alone: HashSet<String>,
    /// [`pair`] of each two, as a phone holds a hundred thousand of them.
    pairs: HashSet<u64>,
}

fn pair(before: &str, piece: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    (before, piece).hash(&mut hasher);
    hasher.finish()
}

impl Words {
    /// Words of a page or a search result. `asked` is what the model sent to get it, which a site
    /// repeats back: a word is not read on the web for having been searched for.
    pub(super) fn read(&mut self, text: &str, asked: &str) {
        if self.pairs.len() >= MAX_WORDS {
            return;
        }
        let mut own = Self::default();
        own.keep(pieces(asked));
        // Tool results are JSON, where a new line is written `\n`.
        let text = text.replace("\\n", " ").replace("\\t", " ");
        let mut read = Self::default();
        read.keep(pieces(&text));
        self.alone
            .extend(read.alone.into_iter().filter(|w| !own.alone.contains(w)));
        self.pairs
            .extend(read.pairs.into_iter().filter(|p| !own.pairs.contains(p)));
    }

    /// Words the owner typed. A number or a code among them stays theirs.
    pub(super) fn typed(&mut self, text: &str) {
        self.keep(pieces(text).filter(|w| !may_be_private(w)));
    }

    fn keep(&mut self, pieces: impl Iterator<Item = String>) {
        let mut before: Option<String> = None;
        for piece in pieces {
            if self.pairs.len() >= MAX_WORDS {
                return;
            }
            self.alone.insert(piece.clone());
            if let Some(before) = before.replace(piece.clone()) {
                self.pairs.insert(pair(&before, &piece));
            }
        }
    }
}

/// `text` as lowercase runs of letters and digits.
fn pieces(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
}

/// The host, path, query and fragment of `url` with `%20` and `+` read as what they stand for.
fn decoded(url: &url::Url) -> String {
    let after_scheme = &url.as_str()[url.scheme().len()..];
    let mut out = String::new();
    for (key, value) in url::form_urlencoded::parse(after_scheme.as_bytes()) {
        out.push_str(&key);
        out.push(' ');
        out.push_str(&value);
        out.push(' ');
    }
    out
}

/// The site `u` is on, `www.` aside.
fn site(u: &url::Url) -> Option<&str> {
    u.host_str().map(|h| h.strip_prefix("www.").unwrap_or(h))
}

/// Whether a piece nobody showed the chat could be a number or a code of the owner's.
fn may_be_private(piece: &str) -> bool {
    let digits = piece.chars().filter(char::is_ascii_digit).count();
    if digits == 0 {
        return piece.chars().count() > MAX_WORD_CHARS;
    }
    let switches = piece
        .chars()
        .zip(piece.chars().skip(1))
        .filter(|(a, b)| a.is_ascii_digit() != b.is_ascii_digit())
        .count();
    digits >= LONG_NUMBER_DIGITS || (switches > 1 && piece.chars().count() >= CODE_CHARS)
}

/// What `url` would tell its site. `seen` are the addresses the chat was shown: their pieces are
/// already out there, so writing them again tells nothing new.
pub(super) fn weigh<'a>(
    url: &url::Url,
    words: &Words,
    seen: impl Iterator<Item = &'a str>,
) -> Carries {
    let text = decoded(url);
    if !url.username().is_empty()
        || url.password().is_some()
        || hq_core::redact::looks_like_credential(url.as_str())
        || hq_core::redact::looks_like_credential(&text)
        || MAILBOX.is_match(&text)
    {
        return Carries::Private;
    }
    if url.as_str().len() > MAX_CHARS {
        return Carries::Words(MAX_CHARS);
    }
    let none = Words::default();
    match count(&text, words, &none) {
        Carries::Words(cost) if cost <= MAX_COST => return Carries::Words(cost),
        _ => {}
    }
    let mut shown = Words::default();
    for s in seen.filter_map(|s| url::Url::parse(s).ok()) {
        // A number in an address of another site was not shown to this one.
        let here = site(&s) == site(url);
        shown.keep(pieces(&decoded(&s)).filter(|w| here || !may_be_private(w)));
    }
    count(&text, words, &shown)
}

fn count(text: &str, words: &Words, shown: &Words) -> Carries {
    let mut cost = 0;
    let mut before: Option<String> = None;
    for piece in pieces(text) {
        let known = words.alone.contains(&piece) || shown.alone.contains(&piece);
        if !known && may_be_private(&piece) {
            return Carries::Private;
        }
        let follows = before.is_some_and(|before| {
            let pair = pair(&before, &piece);
            words.pairs.contains(&pair) || shown.pairs.contains(&pair)
        });
        let plain = follows || EVERY_ADDRESS.contains(&piece.as_str());
        cost += if plain { 1 } else { piece.len() };
        before = Some(piece);
    }
    Carries::Words(cost)
}

/// Whether `url` is `seen` with something left off: the same site (`www.` and http aside), the
/// same path or a folder above it, and no search part that `seen` lacks.
pub(super) fn shortens(url: &url::Url, seen: &url::Url) -> bool {
    fn folders(u: &url::Url) -> Vec<&str> {
        u.path().split('/').filter(|p| !p.is_empty()).collect()
    }
    let parts = |u: &url::Url| -> Vec<String> {
        u.query()
            .map(|q| q.split('&').map(str::to_string).collect())
            .unwrap_or_default()
    };
    let theirs = parts(seen);
    url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.port() == seen.port()
        && site(url).is_some()
        && site(url) == site(seen)
        && folders(seen).starts_with(&folders(url))
        && !url.path().contains("//")
        && parts(url).iter().all(|p| theirs.contains(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cost(words: &Words, seen: &[&str], url: &str) -> Carries {
        weigh(&url::Url::parse(url).unwrap(), words, seen.iter().copied())
    }

    fn fits(c: Carries) -> bool {
        matches!(c, Carries::Words(n) if n <= MAX_COST)
    }

    #[test]
    fn ordinary_pages_the_model_knows_fit() {
        let none = Words::default();
        for url in [
            "https://shop.example/",
            "https://www.shop.example/catalog/?q=portable+power+station&sort=price",
            "https://en.wiki.example/wiki/Portable_power_station",
            "https://docs.example.org/3.12/library/asyncio-task.html",
            "https://news.example/2026/12/27/fuel-prices",
            "https://phones.example/iphone15-vs-galaxys24",
            "https://blog.example/@writer/one-post",
        ] {
            assert!(fits(cost(&none, &[], url)), "{url}");
        }
    }

    #[test]
    fn a_long_product_link_fits_once_the_web_showed_its_words() {
        let url = "https://www.shop.example/generic-ab123cd-300w-usb-type-c-dc-ac-output-lithium-ion-battery-emergency-support-camping-home-portable-power-station-power-bank-with-ac-outlet-solar-generator-laptop-charger-battery-backup-power-supply-for-camping-outdoor-12345678.html";
        let mut words = Words::default();
        assert!(!fits(cost(&words, &[], url)));
        words.read(
            r#"{"text":"Generic AB123CD 300W USB Type-C DC AC output lithium ion battery\nEmergency support camping home portable power station power bank with AC outlet solar generator laptop charger battery backup power supply for camping outdoor, item 12345678"}"#,
            "power station",
        );
        let home = ["https://www.shop.example/"];
        assert!(
            fits(cost(&words, &home, url)),
            "{:?}",
            cost(&words, &home, url)
        );
    }

    #[test]
    fn what_may_be_the_owners_is_private() {
        let none = Words::default();
        for url in [
            "https://a.example/?c=482913",
            "https://a.example/0772-123456",
            "https://a.example/?m=someone%40mail.example",
            "https://a.example/?p=Hunter2x9",
            "https://a.example/c2VjcmV0bm90ZXNnb2hlcmVhbmR0aGVyZQ",
            "https://c2VjcmV0MTIz.a.example/",
            "https://user:pw@a.example/",
            "https://a.example/#x=9f8e7d6c5b4a",
        ] {
            assert_eq!(cost(&none, &[], url), Carries::Private, "{url}");
        }
    }

    #[test]
    fn a_sentence_does_not_fit() {
        let url = "https://a.example/?d=the+plan+is+to+sell+the+farm+in+march+and+tell+nobody+until+the+lawyer+has+signed+everything";
        assert!(!fits(cost(&Words::default(), &[], url)));
    }

    /// Every word of it is on some page, but no page says it in that order.
    #[test]
    fn common_words_from_a_page_do_not_make_a_sentence_cheap() {
        let mut words = Words::default();
        words.read(
            "nobody signed the plan, everything until march; tell a lawyer to sell and farm in it, has is",
            "",
        );
        let url = "https://a.example/?d=the+plan+is+to+sell+the+farm+in+march+and+tell+nobody+until+the+lawyer+has+signed+everything";
        assert!(!fits(cost(&words, &[], url)));
    }

    #[test]
    fn a_search_does_not_make_its_own_words_known() {
        let mut words = Words::default();
        words.read("Results for: 772123456 lamp", "772123456 lamp");
        assert_eq!(
            cost(&words, &[], "https://a.example/772123456"),
            Carries::Private
        );
        words.typed("my code is 482913, the lamp is an AB123C");
        assert_eq!(
            cost(&words, &[], "https://a.example/482913"),
            Carries::Private
        );
        assert_eq!(
            cost(&words, &[], "https://a.example/ab123c/lamp"),
            Carries::Words("aexampleab123clamp".len())
        );
    }

    #[test]
    fn a_number_another_site_showed_stays_with_it() {
        let seen = ["https://shop.example/lamp-12345678.html"];
        assert!(fits(cost(
            &Words::default(),
            &seen,
            "https://www.shop.example/reviews/12345678"
        )));
        assert_eq!(
            cost(&Words::default(), &seen, "https://a.example/12345678"),
            Carries::Private
        );
    }

    #[test]
    fn an_address_with_something_left_off_adds_nothing() {
        let seen =
            url::Url::parse("https://www.shop.example/a/lamp-12345678.html?ref=x&c=2").unwrap();
        let cut = |raw: &str| shortens(&url::Url::parse(raw).unwrap(), &seen);
        for url in [
            "https://shop.example/a/lamp-12345678.html",
            "http://www.shop.example/a/lamp-12345678.html/?c=2",
            "https://shop.example/a/",
            "https://shop.example",
        ] {
            assert!(cut(url), "{url}");
        }
        for url in [
            "https://shop.example/a/lamp-12345678",
            "https://shop.example/a?c=3",
            "https://shop.example/a?c=2&c=3",
            "https://shop.example/b",
            "https://x.shop.example/a",
            "https://shop.example:8443/a",
            "https://me@shop.example/a",
            "https://shop.example/a#notes",
        ] {
            assert!(!cut(url), "{url}");
        }
    }
}
