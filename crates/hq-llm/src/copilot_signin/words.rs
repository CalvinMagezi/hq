//! Why a Copilot sign-in ended without a seat, in plain words. One place, so the phone, the web
//! page and the terminal say the same thing, and every failure ends with something to do.

/// What went wrong, as a short word the apps match on (`word`) and the sentences below.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The enterprise address is not one HQ can sign in to.
    BadHost,
    /// GitHub could not be reached, or stopped answering.
    Unreachable,
    /// The code ran out before it was entered.
    Expired,
    /// The person pressed Cancel on GitHub's page.
    Denied,
    /// GitHub does not offer this kind of sign-in for the address or account.
    DeviceFlowOff,
    /// GitHub refused the sign-in itself.
    TokenRejected,
    /// The account has no Copilot seat.
    NoSeat,
    /// The account has a seat but the organization's rules keep it from working here.
    OrgBlocked,
    /// The organization needs a one-time approval (single sign-on) first.
    SsoRequired,
    /// The seat works but no chat model is turned on for it.
    NoModel,
    /// The sign-in worked but could not be stored.
    NotSaved,
    /// The person stopped it.
    Cancelled,
    Other,
}

impl Reason {
    /// The word apps match on. Stable: a phone built earlier may carry words for these.
    pub fn word(self) -> &'static str {
        match self {
            Reason::BadHost => "bad_host",
            Reason::Unreachable => "unreachable",
            Reason::Expired => "expired",
            Reason::Denied => "denied",
            Reason::DeviceFlowOff => "device_flow_off",
            Reason::TokenRejected => "token_rejected",
            Reason::NoSeat => "no_seat",
            Reason::OrgBlocked => "org_blocked",
            Reason::SsoRequired => "sso_required",
            Reason::NoModel => "no_model",
            Reason::NotSaved => "not_saved",
            Reason::Cancelled => "cancelled",
            Reason::Other => "other",
        }
    }
}

/// A failed sign-in: the reason and the one detail that makes the next step concrete (the
/// organization's name, the approval link, the account, the address the person typed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub reason: Reason,
    pub detail: Option<String>,
}

impl Failure {
    pub fn new(reason: Reason) -> Self {
        Self {
            reason,
            detail: None,
        }
    }

    pub fn with(reason: Reason, detail: impl Into<String>) -> Self {
        let detail = detail.into();
        Self {
            reason,
            detail: Some(detail).filter(|d| !d.trim().is_empty()),
        }
    }

    pub fn word(&self) -> &'static str {
        self.reason.word()
    }

    fn named(&self) -> Option<&str> {
        self.detail.as_deref()
    }

    /// What happened. Every failure leaves things as they were, and the sentence says so.
    pub fn message(&self) -> String {
        match self.reason {
            Reason::BadHost => "That GitHub address is not one HQ can sign in to. Nothing changed.".into(),
            Reason::Unreachable => "HQ could not reach GitHub. Nothing changed.".into(),
            Reason::Expired => "The code ran out before it was entered. Nothing changed.".into(),
            Reason::Denied => "GitHub's page was closed with Cancel, so nothing was connected.".into(),
            Reason::DeviceFlowOff => {
                "GitHub does not allow signing in with a code for this account or address. Nothing changed.".into()
            }
            Reason::TokenRejected => "GitHub did not accept the sign-in. Nothing changed.".into(),
            Reason::NoSeat => match self.named() {
                Some(login) => format!("The GitHub account {login} has no Copilot seat. Nothing changed."),
                None => "This GitHub account has no Copilot seat. Nothing changed.".into(),
            },
            Reason::OrgBlocked => match self.named() {
                Some(org) => format!("{org} has Copilot turned off for this use, so the seat cannot be used here. Nothing changed."),
                None => "Your organization has Copilot turned off for this use, so the seat cannot be used here. Nothing changed.".into(),
            },
            Reason::SsoRequired => {
                "Your organization needs a one-time approval before this sign-in can work. Nothing changed.".into()
            }
            Reason::NoModel => "You are signed in, but no chat model is turned on for this seat. Nothing changed.".into(),
            Reason::NotSaved => "The sign-in worked but could not be stored, so it was not kept.".into(),
            Reason::Cancelled => "Stopped. Nothing changed.".into(),
            Reason::Other => "Something went wrong with the sign-in. Nothing changed.".into(),
        }
    }

    /// The one thing to do next. Never empty.
    pub fn next(&self) -> String {
        match self.reason {
            Reason::BadHost => "Leave the address empty for github.com, or write it as name.ghe.com, the address your organization signs in at.".into(),
            Reason::Unreachable => "Check that this device is online, then start again.".into(),
            Reason::Expired => "Start again and enter the code on GitHub within a few minutes.".into(),
            Reason::Denied => "Start again and choose Authorize on GitHub's page.".into(),
            Reason::DeviceFlowOff => "If your company signs in at name.ghe.com, enter that address and start again. Otherwise ask a GitHub admin to allow signing in with a code.".into(),
            Reason::TokenRejected => "Start again. If it keeps happening, sign out of GitHub in the browser first.".into(),
            Reason::NoSeat => "If Copilot comes from your organization, ask an admin to give this account a seat. For a personal plan, start one at github.com/features/copilot, then start again.".into(),
            Reason::OrgBlocked => "Ask an admin of the organization to allow Copilot Chat for your account (Copilot policies in the organization or enterprise settings), then start again.".into(),
            Reason::SsoRequired => match self.named() {
                Some(url) if url.starts_with("https://") => format!("Open {url}, choose Authorize for your organization, then start again."),
                _ => "On GitHub, open your profile's applications settings, authorize the Copilot sign-in for your organization, then start again.".into(),
            },
            Reason::NoModel => "Ask an admin to turn on at least one model in the organization's Copilot policies, then start again.".into(),
            Reason::NotSaved => "Start again. If it keeps happening, free some space on this device.".into(),
            Reason::Cancelled => "Start again whenever you want to connect.".into(),
            Reason::Other => "Start again. If it keeps happening, run `hq copilot status` for the details.".into(),
        }
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} {}", self.message(), self.next())
    }
}

impl std::error::Error for Failure {}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Reason; 13] = [
        Reason::BadHost,
        Reason::Unreachable,
        Reason::Expired,
        Reason::Denied,
        Reason::DeviceFlowOff,
        Reason::TokenRejected,
        Reason::NoSeat,
        Reason::OrgBlocked,
        Reason::SsoRequired,
        Reason::NoModel,
        Reason::NotSaved,
        Reason::Cancelled,
        Reason::Other,
    ];

    #[test]
    fn every_failure_says_what_happened_and_what_to_do() {
        for r in ALL {
            let f = Failure::new(r);
            assert!(f.message().len() > 10, "{r:?}");
            assert!(f.next().len() > 10, "{r:?} has no next step");
            assert!(!f.word().is_empty());
        }
    }

    #[test]
    fn words_are_unique() {
        let mut words: Vec<_> = ALL.iter().map(|r| r.word()).collect();
        words.sort();
        words.dedup();
        assert_eq!(words.len(), ALL.len());
    }

    #[test]
    fn details_make_the_next_step_concrete() {
        let org = Failure::with(Reason::OrgBlocked, "Acme");
        assert!(org.message().starts_with("Acme "));
        let sso = Failure::with(
            Reason::SsoRequired,
            "https://github.com/orgs/acme/sso?authorization_request=1",
        );
        assert!(sso.next().contains("https://github.com/orgs/acme/sso"));
        let seat = Failure::with(Reason::NoSeat, "octo");
        assert!(seat.message().contains("octo"));
    }

    #[test]
    fn a_link_that_is_not_https_is_never_offered() {
        let sso = Failure::with(Reason::SsoRequired, "javascript:alert(1)");
        assert!(!sso.next().contains("javascript"));
    }
}
