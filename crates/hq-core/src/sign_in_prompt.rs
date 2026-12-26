//! Reading a sign-in page that waits for the owner's own approval on their phone: a number to
//! enter in an authenticator app, or a request to tap Yes.
//!
//! Pure. The input is the text `browser look` returns, one `role "words"` line at a time. Only
//! pages of the identity providers listed in [`provider_of`] are ever read this way, because the
//! number is what the owner acts on: a page anyone can write could show a number from a sign-in
//! that is not theirs. Other people's words do reach some pages of these providers (an app asking
//! for access, a company's own sign-in branding), so the address is narrowed where it can be and
//! [`read`] reads nothing from a page that asks for anything besides the phone.

/// The provider `url` is on, by scheme and exact host, and the path there.
fn on_provider(url: &str) -> Option<(&'static str, &str)> {
    let rest = url.strip_prefix("https://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(end);
    // `user@host` would put a trusted name in front of another site.
    if authority.contains('@') {
        return None;
    }
    let host = authority
        .strip_suffix(":443")
        .unwrap_or(authority)
        .to_ascii_lowercase();
    let path = &path[..path.find(['?', '#']).unwrap_or(path.len())];
    let site = match host.as_str() {
        "login.microsoftonline.com"
        | "login.microsoft.com"
        | "login.live.com"
        | "login.microsoftonline.us" => "Microsoft",
        "accounts.google.com" => "Google",
        "github.com" => "GitHub",
        _ => return None,
    };
    Some((site, path))
}

/// The provider whose host `url` is on, whatever the page there. Enough to suggest a look, never
/// to read a number: that takes [`provider_of`].
pub fn provider_host(url: &str) -> Option<&'static str> {
    on_provider(url).map(|(site, _)| site)
}

/// The identity provider whose own page for a second step `url` is.
pub fn provider_of(url: &str) -> Option<&'static str> {
    let (site, path) = on_provider(url)?;
    let own = match site {
        // Its consent pages show the name of whoever's app is asking.
        "Google" => path.contains("/challenge/"),
        // The rest of github.com, its `/login` pages for apps too, shows words others wrote.
        "GitHub" => path.starts_with("/sessions/"),
        _ => true,
    };
    own.then_some(site)
}

/// The address the first line of a `look` or `changes` reply names: `page <url> "<title>"`.
pub fn page_address(page: &str) -> Option<&str> {
    page.lines()
        .next()?
        .strip_prefix("page ")?
        .split(' ')
        .next()
}

/// What a sign-in page says right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageSignIn {
    /// It waits for the owner's phone. `number` is what to enter or tap there, when the page
    /// shows exactly one.
    Waiting { number: Option<String> },
    /// The request was refused or ran out of time.
    Failed,
    /// Nothing here waits for a phone.
    Nothing,
}

const FAILED: [&str; 13] = [
    "request denied",
    "request was denied",
    "didn't hear from you",
    "did not hear from you",
    "didn't respond",
    "did not respond",
    "timed out",
    "denied the sign-in",
    "sign-in was denied",
    "couldn't verify it's you",
    "could not verify your identity",
    "too many failed attempts",
    "request expired",
];

/// Words that say the page shows a number to use on the phone.
const NUMBER: [&str; 9] = [
    "enter the number",
    "enter this number",
    "the number shown",
    "number you see",
    "tap the number",
    "select the number",
    "match the number",
    "enter the digits",
    "digits shown",
];

/// Words that say the page waits for the phone, with or without a number.
const APPROVE: [&str; 9] = [
    "approve sign in request",
    "approve sign-in request",
    "approve a request on",
    "approve the request on",
    "check your phone",
    "open your authenticator app",
    "open your microsoft authenticator",
    "open the github mobile app",
    "open github mobile",
];

/// Words of a page that asks for access to be given, or for an account to be chosen.
const ASKS_MORE: [&str; 5] = [
    "permissions requested",
    "wants access to",
    "wants to access",
    "would like permission",
    "pick an account",
];

/// Each line of the page itself as its role and what stands in quotes.
fn parts(page: &str) -> impl Iterator<Item = (&str, &str)> {
    page.lines()
        // What is in a frame may be another site's: only the page itself is read.
        .take_while(|line| !line.starts_with("frame "))
        .filter_map(|line| {
            let line = line.trim_start();
            // `changes` marks what appeared with `+` and what left with `-`.
            let line = line.strip_prefix("+ ").unwrap_or(line);
            // `[e3] heading1 "..."` or `text "..."`.
            let line = match line.strip_prefix('[') {
                Some(after) => after.split_once(']')?.1.trim_start(),
                None => line,
            };
            let (role, quoted) = line.split_once(' ')?;
            let inner = quoted.strip_prefix('"')?;
            Some((role, &inner[..inner.rfind('"')?]))
        })
}

/// The words of the `text` and `heading` lines. Buttons and links are left out: a "send another
/// request" link sits on a page that is still waiting.
fn words(page: &str) -> Vec<String> {
    parts(page)
        .filter(|(role, _)| *role == "text" || role.starts_with("heading"))
        .map(|(_, inner)| inner.replace('’', "'").trim().to_string())
        .collect()
}

/// Whether the page wants something typed or granted. A page that waits for the phone does not.
fn asks_for_more(page: &str, joined: &str) -> bool {
    let grants = |name: &str| {
        let name = name.to_lowercase();
        matches!(name.as_str(), "accept" | "allow" | "authorize" | "grant")
            || name.starts_with("authorize ")
    };
    parts(page).any(|(role, name)| role == "textbox" || (role == "button" && grants(name)))
        || ASKS_MORE.iter().any(|p| joined.contains(p))
}

fn is_number(word: &str) -> bool {
    (1..=3).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_digit())
}

/// The one number the page asks the owner to use, if it names exactly one.
fn number_in(lines: &[String], joined: &str) -> Option<String> {
    // A number drawn on its own, as Microsoft and GitHub show it.
    let mut found: Vec<&str> = lines
        .iter()
        .map(String::as_str)
        .filter(|l| is_number(l))
        .collect();
    // A number inside a sentence, as Google writes it: "tap 57 on your phone".
    let tokens: Vec<&str> = joined
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .collect();
    for pair in tokens.windows(2) {
        if matches!(pair[0], "tap" | "number" | "enter") && is_number(pair[1]) {
            found.push(pair[1]);
        }
    }
    found.sort_unstable();
    found.dedup();
    match found.as_slice() {
        [one] => Some((*one).to_string()),
        _ => None,
    }
}

/// Reads the text of a page [`provider_of`] accepted.
pub fn read(page: &str) -> PageSignIn {
    let lines = words(page);
    let joined = lines.join(" ").to_lowercase();
    if FAILED.iter().any(|p| joined.contains(p)) {
        return PageSignIn::Failed;
    }
    if asks_for_more(page, &joined) {
        return PageSignIn::Nothing;
    }
    let tap_on_phone = joined.contains("on your phone")
        && joined
            .split_whitespace()
            .any(|w| w == "tap" || w == "approve");
    let asks_number = NUMBER.iter().any(|p| joined.contains(p)) || tap_on_phone;
    if asks_number {
        return PageSignIn::Waiting {
            number: number_in(&lines, &joined),
        };
    }
    if APPROVE.iter().any(|p| joined.contains(p)) {
        return PageSignIn::Waiting { number: None };
    }
    PageSignIn::Nothing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting(number: &str) -> PageSignIn {
        PageSignIn::Waiting {
            number: Some(number.into()),
        }
    }

    #[test]
    fn only_a_providers_own_sign_in_pages_count() {
        assert_eq!(
            provider_of("https://login.microsoftonline.com/common/oauth2?x=1"),
            Some("Microsoft")
        );
        assert_eq!(
            provider_of("https://accounts.google.com:443/v3/signin/challenge/dp?x=1"),
            Some("Google")
        );
        assert_eq!(
            provider_of("https://github.com/sessions/two-factor"),
            Some("GitHub")
        );
        for other in [
            "http://login.microsoftonline.com/",
            "https://login.microsoftonline.com.example.com/",
            "https://login.microsoftonline.com@example.com/",
            "https://example.com/?u=https://accounts.google.com/",
            "https://login.microsoftonline.com:8443/",
            "https://github.com/someone/repo",
        ] {
            assert_eq!(provider_of(other), None, "{other}");
        }
    }

    /// Pages of a provider where someone else chose the words, so a number there may be theirs.
    #[test]
    fn a_page_others_can_write_on_shows_no_number() {
        for url in [
            "https://github.com/login/oauth/authorize?client_id=x",
            "https://github.com/login?return_to=/sessions/x",
            "https://accounts.google.com/o/oauth2/v2/auth?next=/challenge/",
            "https://accounts.google.com/signin/oauth/consent",
        ] {
            assert_eq!(provider_of(url), None, "{url}");
            assert!(provider_host(url).is_some(), "{url}");
        }
        let words = "text \"Open your Authenticator app, and enter the number shown to sign in.\"\n\
                     text \"57\"\n";
        for more in [
            "[e1] textbox \"Email, phone, or Skype\"",
            "[e1] button \"Accept\"",
            "[e1] button \"Authorize example\"",
            "[e1] heading1 \"Permissions requested\"",
            "[e1] heading \"Pick an account\"",
        ] {
            assert_eq!(
                read(&format!("{words}{more}")),
                PageSignIn::Nothing,
                "{more}"
            );
        }
        // What a waiting page does have: a box to tick and a way out.
        let waiting_page =
            format!("{words}[e1] checkbox \"Don't ask again for 90 days\"\n[e2] button \"Cancel\"");
        assert_eq!(read(&waiting_page), waiting("57"));
    }

    #[test]
    fn microsoft_number_matching() {
        let page = "[e1] heading1 \"Approve sign in request\"\n\
                    text \"Open your Authenticator app, and enter the number shown to sign in.\"\n\
                    text \"57\"\n\
                    [e2] link \"I can’t use my Microsoft Authenticator app right now\"";
        assert_eq!(read(page), waiting("57"));
    }

    #[test]
    fn google_writes_the_number_in_the_sentence() {
        let page = "[e1] heading1 \"Check your phone\"\n\
                    text \"Tap Yes on the notification, then tap\"\n\
                    text \"42\"\n\
                    text \"on your phone to verify it’s you.\"";
        assert_eq!(read(page), waiting("42"));
        let one_node = "text \"Tap 8 on your phone to verify it's you\"";
        assert_eq!(read(one_node), waiting("8"));
    }

    #[test]
    fn two_numbers_are_not_guessed_at() {
        let page = "text \"Enter the number shown to sign in.\"\ntext \"57\"\ntext \"12\"";
        assert_eq!(read(page), PageSignIn::Waiting { number: None });
    }

    #[test]
    fn an_approval_with_no_number() {
        let page = "[e1] heading \"Approve sign in request\"\ntext \"We sent it to your phone.\"";
        assert_eq!(read(page), PageSignIn::Waiting { number: None });
    }

    #[test]
    fn a_refused_or_late_request_is_failed() {
        let page = "[e1] heading1 \"Approve sign in request\"\n\
                    text \"We didn’t hear from you. We've sent a notification.\"";
        assert_eq!(read(page), PageSignIn::Failed);
        assert_eq!(read("text \"Request denied\""), PageSignIn::Failed);
    }

    #[test]
    fn a_reply_names_its_page_and_frames_are_not_read() {
        let page = "page https://accounts.google.com/x \"Sign in\"\n\
                    + text \"Tap 12 on your phone\"\n\
                    frame f2 https://example.com/\n\
                    text \"Request denied\"";
        assert_eq!(page_address(page), Some("https://accounts.google.com/x"));
        assert_eq!(read(page), waiting("12"));
        assert_eq!(
            page_address("text \"page https://accounts.google.com/\""),
            None
        );
    }

    #[test]
    fn an_ordinary_page_waits_for_nothing() {
        let page = "[e1] heading1 \"Stay signed in?\"\n[e2] button \"Yes\"\ntext \"57\"";
        assert_eq!(read(page), PageSignIn::Nothing);
        // A button's words alone do not make a page wait.
        assert_eq!(
            read("[e3] button \"Open your Authenticator app\""),
            PageSignIn::Nothing
        );
    }
}
