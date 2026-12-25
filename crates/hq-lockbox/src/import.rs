//! Website logins from the file a password manager exports (Google Password Manager, Chrome, Safari,
//! Firefox, Bitwarden): a table with a heading row. Reading it opens nothing and keeps nothing;
//! [`crate::Lockbox::import`] puts what it found away.
//!
//! What can move money and the owner's main Google account are left out, by the owner's own rule: those
//! are signed in to by hand. Everything that comes in starts switched off.

use std::collections::HashMap;

use url::Url;
use zeroize::Zeroizing;

use crate::error::{LockboxError, Result};
use crate::origin::parse_origin;

/// Far more than a person has.
const MAX_ROWS: usize = 5_000;
/// Names stay short enough to add `_12` and still be one the browser tool takes (32).
const MAX_BASE: usize = 28;
/// A shorter password could not be taken out of a page's text again without hitting ordinary words.
const MIN_PASSWORD: usize = 4;

/// One login the file holds.
pub struct Found {
    /// Where it is typed, as `https://host`.
    pub origin: String,
    pub username: Zeroizing<String>,
    pub password: Zeroizing<String>,
}

/// Why a row stays out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftOut {
    /// A bank, mobile money, a payment service.
    Money,
    /// The Google account itself opens everything else.
    Google,
    /// An app's own login, an address with no encryption, or none at all.
    NotASite,
    /// No account name, or no password worth keeping.
    Incomplete,
}

/// What a file of logins holds.
pub struct Export {
    pub logins: Vec<Found>,
    /// What stays out: the site and why.
    pub left_out: Vec<(String, LeftOut)>,
}

/// Reads the file a password manager exported.
pub fn read_export(text: &str) -> Result<Export> {
    let not_one =
        || LockboxError::Invalid("this is not a file of logins from a password manager".into());
    let mut rows = csv::ReaderBuilder::new()
        .flexible(true)
        .from_reader(text.trim_start_matches('\u{feff}').as_bytes());
    let heads: Vec<String> = rows
        .headers()
        .map_err(|_| not_one())?
        .iter()
        .map(|h| h.trim().to_ascii_lowercase())
        .collect();
    let column = |names: &[&str]| heads.iter().position(|h| names.contains(&h.as_str()));
    let (Some(site), Some(user), Some(pass)) = (
        column(&["url", "website", "login_uri"]),
        column(&["username", "login_username"]),
        column(&["password", "login_password"]),
    ) else {
        return Err(not_one());
    };
    let (mut found, mut out): (Vec<Found>, Vec<_>) = (Vec::new(), Vec::new());
    // The same site and account twice: the later row is the newer password.
    let mut seen: HashMap<(String, String), usize> = HashMap::new();
    let mut row = csv::StringRecord::new();
    let mut count = 0;
    while rows.read_record(&mut row).map_err(|_| not_one())? {
        count += 1;
        if count > MAX_ROWS {
            return Err(LockboxError::Invalid(format!(
                "more than {MAX_ROWS} logins in one file"
            )));
        }
        let cell = |at: usize| row.get(at).unwrap_or("").trim();
        let (host, origin) = match site_of(cell(site)) {
            Ok(both) => both,
            Err(shown) => {
                out.push((shown, LeftOut::NotASite));
                continue;
            }
        };
        if let Some(why) = kept_by_hand(&host) {
            out.push((host, why));
            continue;
        }
        let (name, word) = (cell(user), row.get(pass).unwrap_or(""));
        if name.is_empty() || word.chars().count() < MIN_PASSWORD {
            out.push((host, LeftOut::Incomplete));
            continue;
        }
        let one = Found {
            origin: origin.clone(),
            username: Zeroizing::new(name.to_string()),
            password: Zeroizing::new(word.to_string()),
        };
        match seen.entry((origin, name.to_string())) {
            std::collections::hash_map::Entry::Occupied(at) => found[*at.get()] = one,
            std::collections::hash_map::Entry::Vacant(at) => {
                at.insert(found.len());
                found.push(one);
            }
        }
    }
    Ok(Export {
        logins: found,
        left_out: out,
    })
}

/// The host and origin of an exported address, or what to call it when it is no website.
fn site_of(raw: &str) -> std::result::Result<(String, String), String> {
    let short = || raw.chars().take(60).collect::<String>();
    let url = Url::parse(raw)
        .or_else(|_| Url::parse(&format!("https://{raw}")))
        .map_err(|_| short())?;
    let host = url.host_str().unwrap_or_default().to_string();
    if url.scheme() != "https" || !host.contains('.') {
        // An app's login is `android://<signature>@com.example.app/`: its name is enough.
        return Err(if host.is_empty() { short() } else { host });
    }
    let port = url.port().map(|p| format!(":{p}")).unwrap_or_default();
    let origin = parse_origin(&format!("https://{host}{port}")).map_err(|_| host.clone())?;
    Ok((host, origin))
}

/// Whether HQ leaves this site to the owner. By the words of the address, so it is a net and not a
/// wall: the owner still switches each login on by hand.
fn kept_by_hand(host: &str) -> Option<LeftOut> {
    const GOOGLE: &[&str] = &["google", "gmail"];
    const MONEY: &[&str] = &[
        "bank",
        "banking",
        "momo",
        "mobilemoney",
        "wallet",
        "pay",
        "payments",
        "paypal",
        "wise",
        "payoneer",
        "skrill",
        "revolut",
        "remitly",
        "worldremit",
        "westernunion",
        "moneygram",
        "stripe",
        "flutterwave",
        "paystack",
        "pesapal",
        "mpesa",
        "safaricom",
        "mtn",
        "airtel",
        "chippercash",
        "eversend",
        "yo",
        "binance",
        "coinbase",
        "kraken",
        "bybit",
        "okx",
        "yellowcard",
        "metamask",
        "blockchain",
        "stanbic",
        "stanbicbank",
        "centenary",
        "dfcu",
        "absa",
        "equity",
        "equitygroupholdings",
        "kcb",
        "ncba",
        "ecobank",
        "ubagroup",
        "barclays",
        "hsbc",
        "chase",
        "citi",
        "santander",
        "monzo",
        "n26",
        "robinhood",
        "etoro",
    ];
    let labels: Vec<&str> = host.split('.').collect();
    let named = |words: &[&str]| {
        labels
            .iter()
            .flat_map(|l| std::iter::once(*l).chain(l.split('-')))
            .any(|l| words.contains(&l))
    };
    if named(GOOGLE) {
        Some(LeftOut::Google)
    } else if named(MONEY)
        || labels
            .iter()
            .any(|l| l.contains("bank") || l.contains("crypto"))
    {
        Some(LeftOut::Money)
    } else {
        None
    }
}

/// A short name for the login of `origin`: `https://app.example.co.ug` is `app_example`.
pub(crate) fn name_for(origin: &str, taken: impl Fn(&str) -> bool) -> String {
    const SECOND_LEVEL: &[&str] = &[
        "co", "com", "org", "net", "ac", "go", "gov", "or", "ne", "sc",
    ];
    let host = Url::parse(origin)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_default();
    let mut labels: Vec<&str> = host.split('.').filter(|l| *l != "www").collect();
    if labels.len() > 1 {
        labels.pop();
    }
    if labels.len() > 1 && labels.last().is_some_and(|l| SECOND_LEVEL.contains(l)) {
        labels.pop();
    }
    let words: Vec<String> = labels
        .iter()
        .flat_map(|l| l.split(|c: char| !c.is_ascii_alphanumeric()))
        .filter(|w| !w.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    let mut base = words.join("_");
    if !base.starts_with(|c: char| c.is_ascii_lowercase()) {
        base.insert_str(0, "site_");
    }
    base.truncate(MAX_BASE);
    let base = base.trim_end_matches('_');
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}_{n}"))
        .find(|n| !taken(n))
        .expect("some number is free")
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXPORT: &str = "\u{feff}name,url,username,password,note\n\
        shop,https://shop.example.com/login?next=/,sam@example.com,\"pass,with \"\"quotes\"\"\",\n\
        shop,https://shop.example.com/,sam@example.com,newer-pass,\n\
        shop,https://shop.example.com/,other@example.com,third-pass,\n\
        app,android://sig==@com.example.app/,sam,app-pass,\n\
        plain,http://old.example.com/,sam,old-pass,\n\
        bank,https://online.examplebank.co.ug/,sam,bank-pass,\n\
        momo,https://momo.example.com/,sam,momo-pass,\n\
        google,https://accounts.google.com/signin,sam@example.com,main-pass,\n\
        empty,https://news.example.com/,,x-pass,\n\
        short,https://pin.example.com/,sam,123,\n";

    #[test]
    fn an_export_is_read_and_what_moves_money_stays_out() {
        let Export {
            logins: found,
            left_out: out,
        } = read_export(EXPORT).unwrap();
        let got: Vec<(&str, &str, &str)> = found
            .iter()
            .map(|f| (f.origin.as_str(), f.username.as_str(), f.password.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("https://shop.example.com", "sam@example.com", "newer-pass"),
                (
                    "https://shop.example.com",
                    "other@example.com",
                    "third-pass"
                ),
            ]
        );
        let out: Vec<(&str, LeftOut)> = out.iter().map(|(s, w)| (s.as_str(), *w)).collect();
        assert_eq!(
            out,
            [
                ("com.example.app", LeftOut::NotASite),
                ("old.example.com", LeftOut::NotASite),
                ("online.examplebank.co.ug", LeftOut::Money),
                ("momo.example.com", LeftOut::Money),
                ("accounts.google.com", LeftOut::Google),
                ("news.example.com", LeftOut::Incomplete),
                ("pin.example.com", LeftOut::Incomplete),
            ]
        );
    }

    #[test]
    fn other_managers_headings_work_and_another_table_is_refused() {
        for text in [
            "Title,URL,Username,Password,Notes,OTPAuth\nA,https://a.example.com/,sam,pass-1,,\n",
            "folder,name,login_uri,login_username,login_password\n,A,https://a.example.com,sam,pass-1\n",
            "\"url\",\"username\",\"password\"\n\"https://a.example.com\",\"sam\",\"pass-1\"\n",
        ] {
            assert_eq!(read_export(text).unwrap().logins.len(), 1, "{text}");
        }
        for text in ["", "date,amount\n1,2\n", "%PDF-1.7"] {
            let e = read_export(text).err().unwrap().to_string();
            assert!(e.contains("not a file of logins"), "{e}");
        }
    }

    #[test]
    fn names_are_short_and_free() {
        let free = |_: &str| false;
        for (origin, name) in [
            ("https://www.github.com", "github"),
            ("https://app.example.co.ug", "app_example"),
            ("https://my-shop.example.org", "my_shop_example"),
            ("https://9gag.com", "site_9gag"),
            (
                "https://a-very-long-name-for-one-site.example.com",
                "a_very_long_name_for_one_sit",
            ),
        ] {
            assert_eq!(name_for(origin, free), name);
        }
        let taken = |n: &str| matches!(n, "github" | "github_2");
        assert_eq!(name_for("https://github.com", taken), "github_3");
    }
}
