//! Crediting HQ as a contributor on GitHub: one `Co-authored-by` trailer, built from a public
//! GitHub noreply identity the owner configures, and added only where the owner listed the
//! repository. Nothing here rewrites a commit that exists: the trailer goes on text HQ writes
//! itself (a pull request body, the squash message HQ's own merge uses, an edge commit).
//!
//! GitHub counts a commit on the default branch for the account whose verified or noreply email
//! is in the author line or in a `Co-authored-by` trailer. The identity is therefore a GitHub
//! account or app the owner made by hand; this module only checks the shape of what they typed.

use serde::{Deserialize, Serialize};

/// The only email domain a trailer may carry. A private address never leaves the machine.
pub const NOREPLY_DOMAIN: &str = "@users.noreply.github.com";
const TRAILER_KEY: &str = "Co-authored-by: ";
const MAX_NAME_CHARS: usize = 64;
const MAX_LINE_CHARS: usize = 200;

/// `agent_host.publish.contributor`: who HQ's work is credited to. Off until all three are set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContributorConfig {
    /// The name on the trailer, for example the GitHub app's name.
    #[serde(default)]
    pub name: String,
    /// The account's public noreply address, `<id>+<login>@users.noreply.github.com` (an app is
    /// `<id>+<slug>[bot]@users.noreply.github.com`). Any other address is refused.
    #[serde(default)]
    pub email: String,
    /// `<owner>/<repo>` names to credit in. Empty credits nowhere; `"*"` credits everywhere HQ
    /// publishes.
    #[serde(default)]
    pub repos: Vec<String>,
}

impl ContributorConfig {
    /// Why the identity cannot be used, in words the owner can act on.
    pub fn problem(&self) -> Option<String> {
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
            return Some("contributor.name must be 1 to 64 characters".into());
        }
        if name.chars().any(|c| c.is_control() || "<>".contains(c)) {
            return Some("contributor.name must be plain text without < or >".into());
        }
        if !email_ok(self.email.trim()) {
            return Some(format!(
                "contributor.email must be the account's GitHub noreply address, ending in {NOREPLY_DOMAIN}"
            ));
        }
        None
    }

    /// The trailer line to add for `repo`, or `None` when HQ is not credited there.
    pub fn credit_for(&self, repo: &str) -> Option<String> {
        let listed = self
            .repos
            .iter()
            .any(|r| r.trim() == "*" || r.trim().eq_ignore_ascii_case(repo));
        if !listed || self.problem().is_some() {
            return None;
        }
        Some(format!(
            "{TRAILER_KEY}{} <{}>",
            self.name.trim(),
            self.email.trim()
        ))
    }
}

/// The trailer for `repo` from the owner's config file, if any.
pub fn configured_credit(repo: &str) -> Option<String> {
    crate::config::HqConfig::load()
        .ok()?
        .agent_host
        .publish
        .contributor
        .credit_for(repo)
}

fn email_ok(email: &str) -> bool {
    let Some(local) = email.strip_suffix(NOREPLY_DOMAIN) else {
        return false;
    };
    !local.is_empty()
        && local.len() <= 120
        && local
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "+._-[]".contains(c))
}

/// Whether `line` is exactly one trailer of the shape [`ContributorConfig::credit_for`] makes.
/// The host checks this again before it puts a line it was sent into a merge message.
pub fn is_credit_line(line: &str) -> bool {
    let Some(rest) = line.strip_prefix(TRAILER_KEY) else {
        return false;
    };
    let Some((name, email)) = rest.rsplit_once(" <") else {
        return false;
    };
    let Some(email) = email.strip_suffix('>') else {
        return false;
    };
    line.chars().count() <= MAX_LINE_CHARS
        && !name.trim().is_empty()
        && !name.chars().any(|c| c.is_control() || "<>".contains(c))
        && email_ok(email)
}

/// `message` with `line` as the last trailer. A message that already carries it is returned as
/// it was; one that already ends in a trailer block gets the line added to that block, and
/// anything else gets a new final paragraph, which is where GitHub reads trailers from.
pub fn with_credit(message: &str, line: &str) -> String {
    let body = message.trim_end();
    if body
        .lines()
        .any(|l| l.trim().eq_ignore_ascii_case(line.trim()))
    {
        return message.to_string();
    }
    if body.is_empty() {
        return line.to_string();
    }
    let last = body.rsplit("\n\n").next().unwrap_or(body);
    let has_more = body.contains("\n\n");
    if has_more && last.lines().all(is_trailer_shape) {
        format!("{body}\n{line}")
    } else {
        format!("{body}\n\n{line}")
    }
}

fn is_trailer_shape(line: &str) -> bool {
    let Some((key, value)) = line.split_once(": ") else {
        return false;
    };
    !value.trim().is_empty()
        && key.starts_with(|c: char| c.is_ascii_alphabetic())
        && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(repos: &[&str]) -> ContributorConfig {
        ContributorConfig {
            name: "Example HQ".into(),
            email: "12345+example-hq[bot]@users.noreply.github.com".into(),
            repos: repos.iter().map(|r| r.to_string()).collect(),
        }
    }

    const LINE: &str =
        "Co-authored-by: Example HQ <12345+example-hq[bot]@users.noreply.github.com>";

    #[test]
    fn it_is_off_until_a_repository_is_listed() {
        assert_eq!(cfg(&[]).credit_for("acme/widgets"), None);
        assert_eq!(
            ContributorConfig::default().credit_for("acme/widgets"),
            None
        );
        assert_eq!(cfg(&["acme/other"]).credit_for("acme/widgets"), None);
        assert_eq!(
            cfg(&["Acme/Widgets"]).credit_for("acme/widgets").as_deref(),
            Some(LINE)
        );
        assert_eq!(cfg(&["*"]).credit_for("any/thing").as_deref(), Some(LINE));
    }

    #[test]
    fn only_a_public_noreply_address_is_ever_used() {
        for email in [
            "me@example.com",
            "someone@gmail.com",
            "@users.noreply.github.com",
            "a b@users.noreply.github.com",
            "a\n@users.noreply.github.com",
            "a>@users.noreply.github.com",
        ] {
            let c = ContributorConfig {
                email: email.into(),
                ..cfg(&["*"])
            };
            assert!(c.problem().is_some(), "{email}");
            assert_eq!(c.credit_for("a/b"), None, "{email}");
        }
        assert!(cfg(&["*"]).problem().is_none());
        let legacy = ContributorConfig {
            email: "octocat@users.noreply.github.com".into(),
            ..cfg(&["*"])
        };
        assert!(legacy.problem().is_none());
    }

    #[test]
    fn a_name_cannot_break_out_of_the_line() {
        for name in ["", "A\nB", "A <b@x>", &"x".repeat(65)] {
            let c = ContributorConfig {
                name: name.into(),
                ..cfg(&["*"])
            };
            assert_eq!(c.credit_for("a/b"), None, "{name:?}");
        }
    }

    #[test]
    fn the_host_accepts_only_the_line_this_module_makes() {
        assert!(is_credit_line(LINE));
        for bad in [
            "Co-authored-by: A <a@example.com>",
            "Co-authored-by: A <1+a@users.noreply.github.com>\nSigned-off-by: x",
            "Signed-off-by: A <1+a@users.noreply.github.com>",
            "Co-authored-by:  <1+a@users.noreply.github.com>",
            "Co-authored-by: A <1+a@users.noreply.github.com> extra",
            "",
        ] {
            assert!(!is_credit_line(bad), "{bad:?}");
        }
    }

    #[test]
    fn the_trailer_goes_in_the_last_paragraph_and_only_once() {
        assert_eq!(with_credit("", LINE), LINE);
        assert_eq!(with_credit("Body.", LINE), format!("Body.\n\n{LINE}"));
        assert_eq!(with_credit("Body.\n\n", LINE), format!("Body.\n\n{LINE}"));
        let claude = "Body.\n\nClaude-Session: https://example.com/s/1";
        assert_eq!(
            with_credit(claude, LINE),
            format!("{claude}\n{LINE}"),
            "joins an existing trailer block"
        );
        let prose = "Body.\n\nGenerated with a tool.";
        assert_eq!(with_credit(prose, LINE), format!("{prose}\n\n{LINE}"));
        let once = with_credit("Body.", LINE);
        assert_eq!(with_credit(&once, LINE), once, "idempotent");
        assert_eq!(
            with_credit(&format!("x\n\n{}", LINE.to_lowercase()), LINE),
            format!("x\n\n{}", LINE.to_lowercase()),
            "case does not matter for what counts as present"
        );
    }

    #[test]
    fn a_single_paragraph_that_looks_like_a_trailer_is_not_treated_as_a_block() {
        // Git needs a subject before the trailer block.
        assert_eq!(
            with_credit("Fixes: 12", LINE),
            format!("Fixes: 12\n\n{LINE}")
        );
    }

    #[test]
    fn the_config_reads_from_yaml_and_defaults_to_nothing() {
        let c: ContributorConfig = serde_yaml::from_str(
            "name: Example HQ\nemail: 1+hq@users.noreply.github.com\nrepos: [a/b]\n",
        )
        .unwrap();
        assert!(c.credit_for("a/b").is_some());
        let empty: ContributorConfig = serde_yaml::from_str("{}").unwrap();
        assert_eq!(empty, ContributorConfig::default());
    }
}
