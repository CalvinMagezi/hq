//! Opens a web link that a person clicked in a terminal, in the default browser. The text came from a
//! program's output, so it is checked first: only `http` and `https`, one line, no spaces or control
//! characters, a host, and a sane length. The address travels as an argument, never inside a script.

const MAX_LEN: usize = 2048;

/// The address if it is safe to hand to the system's opener, else why not.
pub fn checked(url: &str) -> Result<&str, String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .ok_or("only http and https links open from a terminal")?;
    if url.len() > MAX_LEN {
        return Err("that link is too long to open".into());
    }
    if url.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("that link has a space or a control character in it".into());
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.starts_with('@') || host.starts_with(':') {
        return Err("that link has no address in it".into());
    }
    Ok(url)
}

pub fn open_url(url: &str) -> Result<(), String> {
    let url = checked(url)?;
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    std::process::Command::new(opener)
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("could not open the link: {}", crate::plain::io_words(&e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn web_links_pass() {
        for ok in [
            "https://example.com",
            "http://example.com/a/b?c=d#e",
            "https://example.com:8443/x",
            "https://user@example.com/",
        ] {
            assert_eq!(checked(ok), Ok(ok), "{ok}");
        }
    }

    #[test]
    fn anything_else_is_refused() {
        for bad in [
            "file:///etc/passwd",
            "javascript:alert(1)",
            "ftp://example.com",
            "hq://chat",
            "x-apple.systempreferences:com.apple.preference",
            "example.com",
            "https://",
            "https:///path",
            "https://:80/",
            "https://exa mple.com",
            "https://example.com/\nfoo",
            "https://example.com/\u{7}",
            "-a https://example.com",
        ] {
            assert!(checked(bad).is_err(), "{bad:?} should be refused");
        }
        let long = format!("https://example.com/{}", "a".repeat(2100));
        assert!(checked(&long).is_err());
    }
}
