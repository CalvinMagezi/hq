//! The owner's yes to a test browser for somebody other than HQ's own chat (`test_browser`).
//!
//! One card names who asks, the computer, every address and every login. The signed yes is itself the
//! permission, for exactly that and for as long as the card lives, so a tester that starts the same run
//! again the same day asks nothing. It is never turned into a lasting permission for the login: outside
//! such a run the caller still cannot use it. Stop everything voids it (`revoke_unspent`).

use super::*;

/// One phone, as the computer it is plugged into tells of it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Phone {
    pub id: String,
    /// The test browser on it, and what the owner calls that.
    pub app: String,
    pub browser: String,
}

/// What a card says of the browser when the run is on a phone.
pub(crate) fn card_line(browser: &str) -> String {
    format!(
        "The test browser is {browser}, a separate app on the phone that is only for tests. HQ closes it first if it is open. The test can reach anything you are signed in to inside {browser}, so stay signed out there and do not browse with it. Your own Chrome, its tabs, history and sign-ins are not touched and cannot be read. Unlock the phone first and leave it on."
    )
}

/// A run somebody else started that the caller asks to get into.
pub(crate) struct Joining {
    pub lane: String,
    /// Who started it, as HQ named them.
    pub owner: String,
    /// `watch`, `drive` or `take_over`.
    pub role: &'static str,
}

impl Joining {
    fn may(&self) -> &'static str {
        match self.role {
            "watch" => "watch it and change nothing",
            "drive" => "watch it, and press and type when handed the turn",
            _ => "take it over",
        }
    }
}

/// What a run may do: all the owner sees on the card, and all the yes covers.
pub(crate) struct Run {
    /// Where it runs, in words: the computer, and the phone when it is on one.
    pub computer: String,
    pub phone: Option<Phone>,
    /// The app's address first, then the others the browser may go to.
    pub addresses: Vec<String>,
    /// Pages may load what they are built on from other public addresses.
    pub services: bool,
    /// A test of a poor connection: the app's service worker runs.
    pub network: bool,
    /// HQ's own engine runs it, and not Chromium.
    pub ours: bool,
    pub logins: Vec<Meta>,
    /// Names of the test files it may put into the app's upload forms.
    pub uploads: Vec<String>,
    /// Set when the run is already going and the caller asks to get into it.
    pub join: Option<Joining>,
}

impl Run {
    /// A login's own time is in it: a yes for one is not a yes for the login that replaces it.
    pub(crate) fn key(&self, who: &Who) -> String {
        let mut others: Vec<&str> = self.addresses.iter().skip(1).map(String::as_str).collect();
        others.sort_unstable();
        let mut logins: Vec<String> = self
            .logins
            .iter()
            .map(|m| format!("{}@{}", m.name, m.created_at))
            .collect();
        logins.sort_unstable();
        let mut key = vec![
            format!("{}test", prefix(who)),
            self.computer.clone(),
            self.addresses.first().cloned().unwrap_or_default(),
            others.join(","),
            self.services.to_string(),
            self.network.to_string(),
            logins.join(","),
            self.phone
                .as_ref()
                .map_or(String::new(), |p| format!("{} {}", p.id, p.app)),
        ];
        // Said only for our engine, so a yes already given for Chromium still stands.
        if self.ours {
            key.push("ekyuma".to_string());
        }
        if !self.uploads.is_empty() {
            key.push(format!("upload {}", self.uploads.join(",")));
        }
        // A yes to start a test is not a yes to get into somebody's run of it, nor the other way.
        if let Some(j) = &self.join {
            key.push(format!("join {} {}", j.lane, j.role));
        }
        key.join(&KEY_SEP.to_string())
    }

    fn title(&self, who: &Who) -> String {
        let site = self.addresses.first().map_or("a web app", String::as_str);
        let site = site.split_once("://").map_or(site, |(_, s)| s);
        if let Some(j) = &self.join {
            return format!("Let {who} join {}'s test of {site}?", j.owner);
        }
        match self.labels().as_str() {
            "" => format!("Let {who} test {site}?"),
            labels => format!("Let {who} test {site}, signed in with {labels}?"),
        }
    }

    fn labels(&self) -> String {
        let labels: Vec<String> = self
            .logins
            .iter()
            .map(|m| format!("\"{}\"", m.label))
            .collect();
        labels.join(" and ")
    }

    /// What the yes covers, in one line. It runs out by itself, so it may be given from a notice.
    fn line(&self, who: &Who) -> PlainLine {
        let login = match self.labels().as_str() {
            "" => "with no saved login".to_string(),
            labels => format!("signed in with {labels}, which it never sees"),
        };
        let services = if self.services {
            " Its pages may load from other public addresses."
        } else {
            ""
        };
        if let Some(j) = &self.join {
            return PlainLine {
                text: opening(&format!(
                    "{who} asks to join {}'s running test of {} on {}, {login}, to {}.",
                    j.owner,
                    hosts(&self.addresses),
                    self.computer,
                    j.may()
                )),
                may_allow: true,
            };
        }
        PlainLine {
            text: opening(&format!(
                "{who} asks to test {} in a test browser on {}, {login}. Not your Chrome.{services} \
                 A yes covers this test for {REQUEST_TTL_HOURS} hours.",
                hosts(&self.addresses),
                self.computer
            )),
            may_allow: true,
        }
    }

    fn words(&self, who: &Who) -> String {
        if let Some(j) = &self.join {
            let files = match self.uploads.join(", ") {
                none if none.is_empty() => none,
                names => {
                    format!(" The run has test files that can be uploaded to the app: {names}.")
                }
            };
            let signed_in = match self.labels().as_str() {
                "" => String::new(),
                labels => format!(
                    " It is signed in, or may sign in, with {labels}: {who} sees what that account shows, never the password."
                ),
            };
            return format!(
                "{} is testing a web app on {}, on {}, and invited {who} into the same browser, to {}. {who} will see the pages and what has happened in the run so far.{signed_in}{files} Your yes covers this one run, and Stop everything ends it. If you did not ask for this, dismiss it.",
                j.owner,
                self.addresses.join(", "),
                self.computer,
                j.may()
            );
        }
        let login = match self.labels().as_str() {
            "" => "It has no saved login, so it cannot sign in.".to_string(),
            labels => format!(
                "HQ signs in with {labels} for it: neither it nor its model ever sees the password."
            ),
        };
        let mut services = if self.services {
            " The pages may load what they are built on from other public addresses.".to_string()
        } else {
            String::new()
        };
        if !self.uploads.is_empty() {
            services.push_str(&format!(
                " It may put test files it wrote into the app's upload forms: {}. HQ takes none from your computer or vault.",
                self.uploads.join(", ")
            ));
        }
        if self.network {
            services.push_str(" It tests a poor connection, and the app may keep a copy of itself in the browser until the test ends.");
        }
        let browser = self.phone.as_ref().map_or_else(
            || {
                if self.ours {
                    "The browser is HQ's own engine (Ekyuma): it starts empty and keeps nothing. It runs the page's scripts, which can reach only that site and any others named here.".to_string()
                } else {
                    "The browser is not your own Chrome: it starts empty and keeps nothing.".to_string()
                }
            },
            |p| card_line(&p.browser),
        );
        // Only Chromium needs a driver.
        let fetches = if self.ours {
            ""
        } else {
            "If that computer has no browser driver yet, HQ fetches one from npm the first time. "
        };
        format!(
            "{who} asks to test a web app in a test browser on {}. There it can read pages, press \
             buttons and fill in forms, only on {}.{services} {login} {browser} {fetches}Your yes covers the same test for {REQUEST_TTL_HOURS} hours, and \
             Stop everything ends it. If you did not ask for this, dismiss it.",
            self.computer,
            self.addresses.join(", ")
        )
    }
}

/// Whether `who` may start `run` now, filing a card when nobody has asked yet.
pub(crate) fn ask(db: &Database, who: &Who, run: &Run) -> Result<Answer> {
    let key = run.key(who);
    match standing(db, &key)? {
        Some(answer) => Ok(answer),
        None => file(db, who, key, run.title(who), run.words(who), run.line(who)),
    }
}

/// One of the run's logins, for the browser that types it. The yes is read again here.
pub(crate) fn open(db: &Database, who: &Who, run: &Run, login: &str, what: &str) -> Result<Opened> {
    if standing(db, &run.key(who))? != Some(Answer::Yes) {
        bail!("the owner's yes to this test is over: start again");
    }
    let opened = hq_lockbox::installed()?.open_approved(login, who, what)?;
    let same = |m: &Meta| m.name == opened.meta.name && m.created_at == opened.meta.created_at;
    if !run.logins.iter().any(same) {
        bail!("{login:?} was changed just now: start again");
    }
    Ok(opened)
}

/// Where a card filed by [`ask`] stands, by its key.
pub(crate) fn answer(db: &Database, key: &str) -> Result<Option<Answer>> {
    standing(db, key)
}
