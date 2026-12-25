//! Links that leave HQ. The web view never follows an address outside its own origin and never opens
//! a second window, so without this a link in a chat or a note does nothing at all. A script in the
//! page's own frame hands the address to the shell, and the system browser opens it.
//!
//! The hand over is a navigation to `hq-desktop://link`, which frames inside the page (an HTML
//! dashboard, a preview) could also try. The script carries a key made afresh for this view, which
//! only the main frame holds, so nothing but a press in HQ's own page opens the browser.

use std::hash::{BuildHasher, Hasher, RandomState};

use reqwest::Url;

/// A key for one view. `RandomState` is seeded by the system, which is what makes it unguessable.
pub fn key() -> String {
    let word = || RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", word(), word())
}

/// The script for the page's main frame: a real click on a link to somewhere else, and `window.open`
/// of one, go to the shell. Links within HQ are left to the page.
pub fn script(key: &str) -> String {
    format!(
        "(() => {{ \
const send = (href) => {{ let u; try {{ u = new URL(href, location.href) }} catch (e) {{ return false }} \
if (!['http:', 'https:', 'mailto:'].includes(u.protocol) || u.origin === location.origin) return false; \
location.href = 'hq-desktop://link?k={key}&url=' + encodeURIComponent(u.href); return true }}; \
addEventListener('click', (e) => {{ if (!e.isTrusted || e.button !== 0 || !(e.target instanceof Element)) return; \
const a = e.target.closest('a[href]'); if (a && send(a.href)) e.preventDefault() }}, true); \
const open = window.open; \
window.open = function (href, ...rest) {{ return href && send(String(href)) ? null : open.call(window, href, ...rest) }}; \
}})();"
    )
}

/// The address to give the system browser, or none. It must carry this view's key, be a web or mail
/// address with no user name in it, and not be HQ's own page on this computer: the browser has no
/// sign-in for that.
pub fn target(url: &str, key: &str, origin: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    if url.scheme() != "hq-desktop" || url.host_str() != Some("link") {
        return None;
    }
    let value = |name: &str| {
        url.query_pairs()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.into_owned())
    };
    if value("k")? != key {
        return None;
    }
    let link = Url::parse(&value("url")?).ok()?;
    match link.scheme() {
        "mailto" => Some(link.into()),
        "http" | "https" => {
            let own = Url::parse(origin).ok()?;
            let here = matches!(
                link.host_str(),
                Some("127.0.0.1" | "localhost" | "[::1]" | "0.0.0.0")
            ) && link.port_or_known_default() == own.port_or_known_default();
            (!here && link.username().is_empty() && link.password().is_none()).then(|| link.into())
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "http://127.0.0.1:47474";

    fn ask(link: &str, k: &str) -> Option<String> {
        let url = Url::parse_with_params("hq-desktop://link", [("k", k), ("url", link)]).unwrap();
        target(url.as_str(), "secret", ORIGIN)
    }

    #[test]
    fn a_web_or_mail_address_with_the_key_opens() {
        for link in [
            "https://example.com/a?x=1&y=2#z",
            "http://localhost:3000/",
            "mailto:someone@example.com",
        ] {
            assert_eq!(ask(link, "secret").as_deref(), Some(link), "{link}");
        }
    }

    #[test]
    fn a_wrong_key_another_scheme_or_hq_itself_does_not() {
        assert_eq!(ask("https://example.com/", "guess"), None);
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "hq://inbox",
            "ssh://example.com",
            "https://user@example.com/",
            "http://127.0.0.1:47474/api/x",
            "http://localhost:47474/",
            "not a url",
        ] {
            assert_eq!(ask(bad, "secret"), None, "{bad}");
        }
        assert_eq!(
            target("hq-desktop://open?path=/tmp/x", "secret", ORIGIN),
            None
        );
    }

    #[test]
    fn each_view_gets_its_own_key_and_it_is_in_the_script() {
        let (a, b) = (key(), key());
        assert_ne!(a, b);
        assert_eq!(a.len(), 32);
        assert!(script(&a).contains(&a));
    }
}
