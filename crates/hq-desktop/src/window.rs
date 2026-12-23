//! Which addresses the app's windows may show, and which the app may hand to the system browser.
//! The shell asks these before every navigation, so a link inside HQ's pages cannot take a
//! window anywhere else.

use reqwest::Url;

use crate::links_gen::LINKS;

/// The scheme and host Tauri serves the control window's own files from on macOS.
const APP_SCHEME: &str = "tauri";
const APP_HOST: &str = "localhost";

/// The control window may show its own bundled page and nothing else.
pub fn app_page_allowed(url: &str) -> bool {
    Url::parse(url).is_ok_and(|u| {
        u.scheme() == APP_SCHEME
            && u.host_str() == Some(APP_HOST)
            && u.port().is_none()
            && u.username().is_empty()
            && u.password().is_none()
    })
}

/// A window of HQ's web app may show pages of the proxy's own origin and nothing else. `origin`
/// is `http://127.0.0.1:<port>`; a lookalike (`http://127.0.0.1:474741`, `http://127.0.0.1:47474.evil.com`,
/// `https://…`, userinfo tricks) is another origin and is refused.
pub fn main_page_allowed(url: &str, origin: &str) -> bool {
    let (Ok(url), Ok(origin)) = (Url::parse(url), Url::parse(origin)) else {
        return false;
    };
    url.scheme() == "http"
        && url.scheme() == origin.scheme()
        && url.host_str() == origin.host_str()
        && url.port_or_known_default() == origin.port_or_known_default()
        && url.username().is_empty()
        && url.password().is_none()
}

/// The address a srcdoc frame loads as, such as the HTML dashboard preview.
const SRCDOC_FRAME: &str = "about:srcdoc";

/// What the shell lets a window navigate to: a page of the proxy's origin, or a srcdoc frame, which
/// only a page that is already ours can make.
pub fn navigation_allowed(url: &str, origin: &str) -> bool {
    url == SRCDOC_FRAME || main_page_allowed(url, origin)
}

/// The sign-in link the system browser may open for one helper: https, no user name, no control
/// characters, and a host that is one of the helper's own sites or a subdomain of one.
pub fn signin_target(helper: &str, link: &str) -> Option<String> {
    if link
        .chars()
        .any(|c| c == '\\' || c.is_control() || c.is_whitespace())
    {
        return None;
    }
    let sites = crate::helpers::find_spec(helper)?.sites;
    let url = Url::parse(link).ok()?;
    let host = url.host_str()?;
    let own = sites
        .iter()
        .any(|s| host == *s || host.strip_suffix(s).is_some_and(|h| h.ends_with('.')));
    (url.scheme() == "https" && url.username().is_empty() && url.password().is_none() && own)
        .then(|| String::from(url))
}

/// The title of the control window.
pub const CONTROL_TITLE: &str = "HQ Hub";

/// The title of the window that shows HQ's web app: plain "HQ", or with a note that it is the
/// HQ on the person's phone when a paired hub replaces the one on this computer.
pub fn main_title(hub_web: bool) -> String {
    if hub_web {
        crate::words::word("hub_window_phone")
    } else {
        "HQ".to_string()
    }
}

/// The page of HQ's web app a notice or a card may open, or none. Only these are allowed:
/// `/`, `/chat`, `/notes`, `/inbox`, `/tasks`, `/helpers`, `/settings/devices`, `/helpers/<id>`,
/// `/inbox/<id>` and one vault note (`note_path_allowed`), with no query, no fragment and an id of
/// letters, digits, `-` and `_`. Anything else (a full address, `..`, a backslash) is refused, so a
/// card can never steer the window elsewhere.
pub fn main_path_allowed(path: &str) -> Option<String> {
    let allowed = path == "/"
        || LINKS.iter().any(|(_, web)| match_id(web, path).is_some())
        || note_path_allowed(path);
    allowed.then(|| path.to_string())
}

/// `value` against a row of the link table: the id it carries where the row ends in `{id}` (empty
/// for a row without one), or none when it does not match or the id is not a plain one.
fn match_id<'a>(pattern: &str, value: &'a str) -> Option<&'a str> {
    let id_ok = |id: &str| {
        (1..=64).contains(&id.len())
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    };
    match pattern.strip_suffix("{id}") {
        Some(prefix) => value.strip_prefix(prefix).filter(|id| id_ok(id)),
        None => (value == pattern).then_some(""),
    }
}

/// The longest note address a link may carry.
const MAX_NOTE_PATH: usize = 1024;
/// A note's id, as `note_ids` mints it.
const NOTE_ID_LEN: usize = 16;

/// One vault note's page: `/notes/n/<id>` (the 16 hex characters a note carries) or `/notes/<path>.md`,
/// the path inside the vault with each segment percent-encoded. The address ends up inside a quoted
/// script and the web app's router, so a segment is letters, digits, `-_.~` and `%XX` only, never
/// starts with a dot, and a `%XX` may not stand for a control character, `/` or `\`.
fn note_path_allowed(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/notes/") else {
        return false;
    };
    if rest.len() > MAX_NOTE_PATH {
        return false;
    }
    if let Some(id) = rest.strip_prefix("n/") {
        return id.len() == NOTE_ID_LEN
            && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    }
    rest.ends_with(".md") && rest.split('/').all(note_segment_allowed)
}

fn note_segment_allowed(segment: &str) -> bool {
    if segment.is_empty() || segment.starts_with('.') {
        return false;
    }
    let bytes = segment.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%' {
            let Some(hex) = segment.get(i + 1..i + 3) else {
                return false;
            };
            let Ok(byte) = u8::from_str_radix(hex, 16) else {
                return false;
            };
            if byte < 0x20 || byte == 0x7f || byte == b'/' || byte == b'\\' {
                return false;
            }
            decoded.push(byte);
            i += 3;
        } else if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            decoded.push(b);
            i += 1;
        } else {
            return false;
        }
    }
    String::from_utf8(decoded).is_ok()
}

/// What the desktop shell adds to every page of HQ's web app it shows, before the page runs: the
/// web app's own side rail and bottom bar are hidden. The window's spine is the one navigation
/// (HQ, the floors and the rooms), so a second set of
/// Vault and Chat links under it only contradicted it. The page's own header stays: its title, the
/// connection line, Search, the balance and the gear that leads to Settings (which the gear shows from
/// 360 px up here, since the rail that held it is gone; below that the "more" menu holds Settings and
/// a second gear beside it only repeated it). The page's own clock is hidden: the sidebar has one, in
/// this computer's time, and two clocks side by side could disagree.
///
/// It is a constructed style sheet, which a page's content security policy does not block, and it
/// works with whichever build of the web app the hub serves. The class names are the web app's own;
/// `the_one_navigation_names_what_the_web_app_draws` fails when one of them is renamed.
pub const ONE_NAVIGATION_SCRIPT: &str = "(() => { try { \
const sheet = new CSSStyleSheet(); \
sheet.replaceSync('.a-rail, .a-nav { display: none !important; } \
.a-shell { grid-template-columns: minmax(0, 1fr) !important; grid-template-rows: auto minmax(0, 1fr) !important; grid-template-areas: \"top\" \"main\" !important; } \
.a-top-gear { display: inline-flex !important; } \
.a-clock { display: none !important; } \
@container app (max-width: 359px) { .a-top-gear { display: none !important; } }'); \
document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet]; \
document.documentElement.dataset.hqShell = 'desktop'; \
} catch (e) {} })();";

/// The script that takes a window already showing HQ to `path` without loading it again, so a
/// running reply stays on screen. It does nothing when the window is already there. HQ's router
/// follows `pushState`, so no version of the web app has to know about this.
pub fn move_script(path: &str) -> Option<String> {
    let path = main_path_allowed(path)?;
    // A failed load leaves no app on the page, and only loading again can bring it back.
    Some(format!(
        "if (!document.querySelector('script[type=\"module\"], link[rel=\"modulepreload\"]')) {{ \
         location.pathname === '{path}' ? location.reload() : location.assign('{path}' + location.hash); \
         }} else if (location.pathname !== '{path}') {{ \
         const i = (history.state?.__TSR_index ?? 0) + 1, key = String(Math.random()).slice(2); \
         history.pushState({{ __TSR_index: i, __TSR_key: key, key }}, '', '{path}'); }}"
    ))
}

/// The page an `hq://` link opens, or none. A link comes from any program or web page, so it only
/// ever opens a page: the places of the web route table (`links_gen.rs`) and one vault note
/// (`hq://notes/n/<id>` or `hq://notes/<path>.md`), with no action and no other query. The scheme is
/// the Android app's, so a link copied on the phone lands on the same thing here.
pub fn link_path(link: &str) -> Option<String> {
    let rest = link.strip_prefix("hq://")?;
    // The phone writes `hq://vault/...` for a note; it means the same as `hq://notes/...`.
    let rest = match rest.strip_prefix("vault") {
        Some(tail) if tail.is_empty() || tail.starts_with('/') => format!("notes{tail}"),
        _ => rest.to_string(),
    };
    if rest.starts_with("notes/") {
        return main_path_allowed(&format!("/{rest}"));
    }
    LINKS.iter().find_map(|(phone, web)| {
        let id = match_id(phone, &rest)?;
        Some(web.replace("{id}", id))
    })
}

/// The page of HQ's web app that its document title says is in front, or none. The web app titles
/// every page "{place} · HQ" (with "(3) " in front when things wait), and the page changes by itself
/// (the gear, "Open in Vault", a link inside the Inbox) without the shell having moved it, so the
/// title is how the sidebar learns where the person is. The title is page text and so untrusted:
/// only the web app's own place names count, each for one fixed path, anything else is none. The
/// path only says what the sidebar should show: it is never loaded, and `/settings` is still not a
/// page a card or a link may open (`main_path_allowed`).
pub fn title_page(title: &str) -> Option<&'static str> {
    let rest = match title.strip_prefix('(') {
        Some(after) => after.split_once(") ").map_or(title, |(_, rest)| rest),
        None => title,
    };
    match rest.strip_suffix(" · HQ")? {
        "Chat" => Some("/chat"),
        "Inbox" => Some("/inbox"),
        "Vault" => Some("/notes"),
        "Tasks" => Some("/tasks"),
        // "Coding tools" is what an HQ older than this app still calls them.
        "Helpers" | "Coding tools" => Some("/helpers"),
        "Settings" => Some("/settings"),
        _ => None,
    }
}

/// Whether `shown` (the path the shell last put the window at, such as `/inbox/abc-1`, or `/` for the
/// start) is already inside the place `path` names (such as `/inbox`).
pub fn same_page(shown: &str, path: &str) -> bool {
    let first = |p: &str| match p.trim_start_matches('/').split('/').next() {
        None | Some("") => "chat".to_string(),
        Some(first) => first.to_string(),
    };
    first(shown) == first(path)
}

/// The terminal pane an `hq://terminals/<pane>` link names, or none. Showing a pane is all the link
/// can do: nothing is typed into it.
pub fn link_pane(link: &str) -> Option<&str> {
    let pane = link.strip_prefix("hq://terminals/")?;
    let number = pane.strip_prefix('t')?;
    let plain = (1..=MAX_PANE_DIGITS).contains(&number.len())
        && number.bytes().all(|b| b.is_ascii_alphanumeric());
    plain.then_some(pane)
}

const MAX_PANE_DIGITS: usize = 12;

/// How many things wait for the person, as the web app's page title says it: a leading "(3) " (or
/// "(99+) "). The title is page text and so untrusted: only a short run of digits counts, anything
/// else is none.
pub fn title_waiting(title: &str) -> usize {
    let Some(rest) = title.strip_prefix('(') else {
        return 0;
    };
    let Some((count, _)) = rest.split_once(") ") else {
        return 0;
    };
    let digits = count.strip_suffix('+').unwrap_or(count);
    if digits.is_empty() || digits.len() > 3 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return 0;
    }
    digits.parse().unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGIN: &str = "http://127.0.0.1:47474";

    #[test]
    fn a_sign_in_link_opens_only_on_the_helpers_own_site() {
        let ok = |h, l| signin_target(h, l).is_some();
        assert!(ok("claude-code", "https://claude.ai/login?x=1"));
        assert!(ok("claude-code", "https://console.anthropic.com/oauth"));
        assert!(!ok("claude-code", "http://claude.ai/login"));
        assert!(!ok("claude-code", "https://claude.ai.evil.example/"));
        assert!(!ok("claude-code", "https://evilclaude.ai/"));
        assert!(!ok("claude-code", "https://claude.ai@evil.example/"));
        assert!(!ok("claude-code", "https://auth.openai.com/"));
        assert!(!ok("pi", "https://claude.ai/"));
        assert!(!ok("nobody", "https://claude.ai/"));
    }

    #[test]
    fn a_srcdoc_frame_may_load_but_is_not_a_proxy_page() {
        assert!(navigation_allowed("about:srcdoc", ORIGIN));
        assert!(navigation_allowed("http://127.0.0.1:47474/chat", ORIGIN));
        assert!(!navigation_allowed("about:blank", ORIGIN));
        assert!(!navigation_allowed("about:srcdoc?x=1", ORIGIN));
        assert!(!navigation_allowed("https://example.com/", ORIGIN));
        assert!(!main_page_allowed("about:srcdoc", ORIGIN));
    }

    #[test]
    fn the_control_window_stays_on_its_bundled_page() {
        assert!(app_page_allowed("tauri://localhost/"));
        assert!(app_page_allowed("tauri://localhost/index.html"));
        for bad in [
            "http://tauri.localhost/",
            "tauri://evil.example/",
            "tauri://localhost:8080/",
            "https://example.com/",
            "http://127.0.0.1:47474/",
            "file:///etc/passwd",
            "tauri://user@localhost/",
            "not a url",
        ] {
            assert!(!app_page_allowed(bad), "{bad}");
        }
    }

    #[test]
    fn the_web_window_stays_on_the_proxy_origin() {
        for ok in [
            "http://127.0.0.1:47474/",
            "http://127.0.0.1:47474/connect?request=abc",
            "http://127.0.0.1:47474/#token=t",
        ] {
            assert!(main_page_allowed(ok, ORIGIN), "{ok}");
        }
        for bad in [
            "http://127.0.0.1:474741/",
            "http://127.0.0.1:47474.evil.com/",
            "http://127.0.0.1:5678/",
            "http://localhost:47474/",
            "https://127.0.0.1:47474/",
            "http://user@127.0.0.1:47474/",
            "http://127.0.0.1:47474@evil.example/",
            "http://evil.example/",
            "tauri://localhost/",
            "javascript:alert(1)",
            "",
        ] {
            assert!(!main_page_allowed(bad, ORIGIN), "{bad}");
        }
    }

    #[test]
    fn the_windows_are_titled_for_what_they_show() {
        assert_eq!(CONTROL_TITLE, "HQ Hub");
        assert_eq!(main_title(false), "HQ");
        assert_eq!(main_title(true), "HQ · HQ on your phone");
    }

    #[test]
    fn a_window_is_moved_only_to_an_allowed_page_and_only_when_elsewhere() {
        let script = move_script("/chat").unwrap();
        assert!(script.contains("else if (location.pathname !== '/chat')"));
        assert!(script.contains("history.pushState("));
        assert_eq!(move_script("/chat';alert(1);'"), None);
    }

    #[test]
    fn the_page_title_counts_what_waits_and_nothing_else_does() {
        assert_eq!(title_waiting("(3) Chat · HQ"), 3);
        assert_eq!(title_waiting("(99+) Needs you · HQ"), 99);
        for none in [
            "Chat · HQ",
            "(0) Chat · HQ",
            "(x) Chat",
            "() Chat",
            "(1234) Chat",
            "(-3) Chat",
            "(3)Chat",
            "3 (3) Chat",
            "",
        ] {
            assert_eq!(title_waiting(none), 0, "{none:?}");
        }
    }

    #[test]
    fn the_page_title_says_which_page_is_in_front() {
        for (title, path) in [
            ("Chat · HQ", "/chat"),
            ("(3) Chat · HQ", "/chat"),
            ("(99+) Inbox · HQ", "/inbox"),
            ("Vault · HQ", "/notes"),
            ("Tasks · HQ", "/tasks"),
            ("Helpers · HQ", "/helpers"),
            ("Coding tools · HQ", "/helpers"),
            ("Settings · HQ", "/settings"),
        ] {
            assert_eq!(title_page(title), Some(path), "{title}");
        }
        for none in [
            "Agent HQ · HQ",
            "Chat",
            "Chat · HQ · HQ",
            "chat · HQ",
            "Evil · HQ",
            "(3) · HQ",
            "",
        ] {
            assert_eq!(title_page(none), None, "{none:?}");
        }
    }

    #[test]
    fn the_title_names_in_this_file_are_the_ones_the_web_app_uses() {
        let strings = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../apps/hq-web/src/strings/en.gen.ts"),
        )
        .unwrap();
        for (key, name) in [
            ("place_chat", "Chat"),
            ("place_inbox", "Inbox"),
            ("place_notes", "Vault"),
            ("place_tasks", "Tasks"),
            ("place_helpers", "Helpers"),
            ("place_settings", "Settings"),
        ] {
            assert!(
                strings.contains(&format!("{key}: \"{name}\"")),
                "{key} is no longer \"{name}\": the sidebar would stop following the page"
            );
        }
        assert!(strings.contains("document_title: \"{place} · HQ\""));
    }

    #[test]
    fn a_page_inside_a_place_is_that_place() {
        assert!(same_page("/inbox/abc-1", "/inbox"));
        assert!(same_page("/", "/chat"));
        assert!(same_page("/chat", "/"));
        assert!(!same_page("/chat", "/settings"));
        assert!(!same_page("/notes", "/inbox"));
        assert!(same_page("/settings/devices", "/settings"));
    }

    #[test]
    fn a_pane_link_names_one_pane_and_nothing_else() {
        assert_eq!(link_pane("hq://terminals/t43"), Some("t43"));
        for bad in [
            "hq://terminals",
            "hq://terminals/",
            "hq://terminals/t",
            "hq://terminals/43",
            "hq://terminals/t1/x",
            "hq://terminals/t1?run=x",
            "hq://terminals/t1234567890123",
            "hq://chat",
        ] {
            assert_eq!(link_pane(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_link_opens_one_page_or_one_note_and_nothing_else() {
        for (link, path) in [
            ("hq://chat", "/chat"),
            ("hq://chat/t-1", "/chat/t-1"),
            ("hq://tasks", "/tasks"),
            (
                "hq://tasks/tk-1792633187805-071613",
                "/tasks/tk-1792633187805-071613",
            ),
            ("hq://tasks/away", "/tasks/away"),
            ("hq://helpers/s-42", "/helpers/s-42"),
            ("hq://web/board", "/tasks?view=board"),
            ("hq://web/usage", "/settings/spending"),
            ("hq://settings/reminders", "/reminders"),
            ("hq://settings/devices", "/settings/devices"),
            ("hq://notes", "/notes"),
            ("hq://vault", "/notes"),
            (
                "hq://vault/Notebooks/Projects/a%20b.md",
                "/notes/Notebooks/Projects/a%20b.md",
            ),
            ("hq://inbox", "/inbox"),
            ("hq://inbox/appr_1-X", "/inbox/appr_1-X"),
            (
                "hq://inbox/1b4e28ba-2fa1-41d2-883f-0016d3cca427",
                "/inbox/1b4e28ba-2fa1-41d2-883f-0016d3cca427",
            ),
            ("hq://notes/n/0123456789abcdef", "/notes/n/0123456789abcdef"),
            (
                "hq://notes/Notebooks/Projects/a%20b.md",
                "/notes/Notebooks/Projects/a%20b.md",
            ),
            (
                "hq://notes/Notebooks/Caf%C3%A9%3A%20why%20%27x%27.md",
                "/notes/Notebooks/Caf%C3%A9%3A%20why%20%27x%27.md",
            ),
        ] {
            assert_eq!(link_path(link).as_deref(), Some(path), "{link}");
        }
        for bad in [
            "hq://",
            "hq://notes/",
            "hq://notes/n/0123456789ABCDEF",
            "hq://notes/n/0123",
            "hq://notes/a.txt",
            "hq://notes/../etc/x.md",
            "hq://notes/a/../b.md",
            "hq://notes/.hidden/a.md",
            "hq://notes/a//b.md",
            "hq://notes/a%2Fb.md",
            "hq://notes/a%5Cb.md",
            "hq://notes/a%00b.md",
            "hq://notes/a%0Ab.md",
            "hq://notes/a%ZZ.md",
            "hq://notes/a%.md",
            "hq://notes/a%C3.md",
            "hq://notes/it's.md",
            "hq://notes/a b.md",
            "hq://notes/a.md?x=1",
            "hq://notes/a.md#h",
            "hq://vaultx",
            "hq://helpers/a/b",
            "hq://helpers/a?diff=1",
            "hq://helpers/github/x",
            "hq://tasks/..",
            "hq://tasks/a b",
            "hq://settings",
            "hq://settings/keys",
            "hq://web/home",
            "hq://chat/",
            "hq://chat?q=x",
            "hq://chat#token=t",
            "hq://inbox/",
            "hq://inbox/..",
            "hq://inbox/a/approve",
            "hq://inbox/a?x=1",
            "hq:chat",
            "hq:///chat",
            "hq://user@chat",
            "https://chat",
            "/chat",
        ] {
            assert_eq!(link_path(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_window_opens_only_the_pages_a_card_may_name() {
        for ok in [
            "/",
            "/chat",
            "/notes",
            "/inbox",
            "/tasks",
            "/helpers",
            "/settings/devices",
            "/helpers/abc_12-X",
            "/inbox/9f3",
            "/tasks/abc",
            "/chat/t-1",
            "/tasks?view=board",
        ] {
            assert_eq!(main_path_allowed(ok).as_deref(), Some(ok));
        }
        for bad in [
            "",
            "https://example.com",
            "//example.com",
            "/helpers/",
            "/helpers/..",
            "/helpers/a/b",
            "/helpers/a?x=1",
            "/helpers/a#t",
            "/inbox/a\\b",
            "/settings",
            "/tasks/",
            "/tasks?view=list",
            "/helpers/%2e%2e",
            "chat",
        ] {
            assert_eq!(main_path_allowed(bad), None, "{bad}");
        }
        assert_eq!(
            main_path_allowed(&format!("/helpers/{}", "a".repeat(65))),
            None
        );
    }

    #[test]
    fn the_one_navigation_names_what_the_web_app_draws() {
        let web = |p: &str| {
            std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../apps/hq-web/")
                    .join(p),
            )
            .unwrap_or_else(|e| panic!("{p}: {e}"))
        };
        assert!(web("src/components/AppRail.tsx").contains("className=\"a-rail\""));
        assert!(web("src/components/BottomNav.tsx").contains("\"a-nav\""));
        let root = web("src/routes/__root.tsx");
        for class in ["\"a-shell\"", "\"a-top\"", "a-ib a-top-gear"] {
            assert!(
                root.contains(class),
                "{class} is gone from the web app's shell"
            );
        }
        let css = web("src/styles/aligned-ui.css");
        for rule in [
            ".a-shell{display:grid",
            ".a-rail{",
            ".a-nav{",
            ".a-top-gear{",
            ".a-clock{",
        ] {
            assert!(
                css.contains(rule),
                "{rule} is gone from the web app's styles"
            );
        }
        for hidden in [".a-rail", ".a-nav", ".a-top-gear", ".a-clock"] {
            assert!(ONE_NAVIGATION_SCRIPT.contains(hidden));
        }
        // The page is told it is in the app, which the What's new list reads to put Desktop first.
        assert!(ONE_NAVIGATION_SCRIPT.contains("dataset.hqShell = 'desktop'"));
        assert!(web("src/lib/whatsNew.ts").contains("dataset.hqShell === 'desktop'"));
        // The header is kept and nothing leaves the page.
        assert!(!ONE_NAVIGATION_SCRIPT.contains(".a-top {"));
        for out in ["fetch", "XMLHttpRequest", "http", "invoke", "__TAURI"] {
            assert!(!ONE_NAVIGATION_SCRIPT.contains(out), "{out}");
        }
    }
}
