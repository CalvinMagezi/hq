//! What HQ can say about a computer's copies. Being in a circle copies nothing by itself, so
//! joined, route set, copying, verified and restore tested are kept apart, and a fact the
//! computer did not give is `unknown`, never a yes (`kibiina status --json --probe`).

use serde::Deserialize;
use serde_json::{Value, json};

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const MAX_WHY: usize = 200;

/// One keeper or shared folder, as the computer reports it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Place {
    /// `hub` or `folder`.
    pub route: String,
    #[serde(default)]
    pub unsent_records: u64,
    #[serde(default)]
    pub held_back_pieces: u64,
    #[serde(default)]
    pub waiting_pieces: Option<u64>,
    /// `ok` or `unreachable`.
    #[serde(default)]
    pub reach: Option<String>,
    #[serde(default)]
    pub why: Option<String>,
    #[serde(default)]
    pub sent_ms: Option<u64>,
    #[serde(default)]
    pub checked_ms: Option<u64>,
    #[serde(default)]
    pub check_ok: Option<bool>,
    #[serde(default)]
    pub check_current: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copying {
    UpToDate,
    Behind,
    NotYet,
    Unreachable,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verified {
    Yes,
    OutOfDate,
    Failed,
    Never,
}

impl Place {
    pub fn copying(&self) -> Copying {
        match self.reach.as_deref() {
            Some("unreachable") => Copying::Unreachable,
            Some("ok") => {
                let waiting = self.unsent_records > 0
                    || self.held_back_pieces > 0
                    || self.waiting_pieces != Some(0);
                match (waiting, self.sent_ms) {
                    (_, None) => Copying::NotYet,
                    (true, Some(_)) => Copying::Behind,
                    (false, Some(_)) => Copying::UpToDate,
                }
            }
            _ => Copying::Unknown,
        }
    }

    pub fn verified(&self) -> Verified {
        match (self.check_ok, self.check_current) {
            (None, _) => Verified::Never,
            (Some(false), _) => Verified::Failed,
            (Some(true), Some(true)) => Verified::Yes,
            (Some(true), _) => Verified::OutOfDate,
        }
    }

    pub fn name(&self) -> &'static str {
        match self.route.as_str() {
            "hub" => "the keeper",
            "folder" => "the shared folder",
            _ => "the other place",
        }
    }

    fn reason(&self) -> Option<String> {
        self.why
            .as_deref()
            .map(|w| w.chars().take(MAX_WHY).collect())
    }

    fn json(&self, now_ms: u64) -> Value {
        let mut out = json!({
            "route": self.route,
            "copying": match self.copying() {
                Copying::UpToDate => "up_to_date",
                Copying::Behind => "behind",
                Copying::NotYet => "not_yet",
                Copying::Unreachable => "unreachable",
                Copying::Unknown => "unknown",
            },
            "verified": match self.verified() {
                Verified::Yes => "yes",
                Verified::OutOfDate => "out_of_date",
                Verified::Failed => "failed",
                Verified::Never => "never",
            },
        });
        if self.unsent_records > 0 {
            out["records_waiting"] = json!(self.unsent_records);
        }
        let pieces = self.waiting_pieces.unwrap_or(self.held_back_pieces);
        if pieces > 0 {
            out["file_pieces_waiting"] = json!(pieces);
        }
        if let Some(at) = self.sent_ms {
            out["last_sent"] = json!(ago(at, now_ms));
        }
        if let Some(at) = self.checked_ms {
            out["last_read_back"] = json!(ago(at, now_ms));
        }
        if let Some(why) = self.reason() {
            out["why"] = json!(why);
        }
        out
    }
}

fn ago(at_ms: u64, now_ms: u64) -> String {
    match now_ms.saturating_sub(at_ms) / DAY_MS {
        0 => "today".into(),
        1 => "1 day ago".into(),
        n => format!("{n} days ago"),
    }
}

/// The places in one `status --json` line. `None` when this build does not report them.
pub fn places(stdout: &str) -> Option<Vec<Place>> {
    #[derive(Deserialize)]
    struct Line {
        v: u64,
        #[serde(default)]
        copies: Option<Vec<Place>>,
    }
    let line = super::json_line(stdout)?;
    let line: Line = serde_json::from_str(line).ok()?;
    line.copies.filter(|_| line.v == 1)
}

/// The sentence for the owner, from the best place there is. It says a copy is there only when
/// one was read back.
fn summary(host: &str, places: &[Place], restore_tested: bool) -> String {
    let found = |copying: Copying| places.iter().find(|p| p.copying() == copying);
    let good = places
        .iter()
        .find(|p| p.copying() == Copying::UpToDate && p.verified() == Verified::Yes);
    let mut said = if let Some(p) = good {
        let mut said = format!(
            "{} was read back and held everything {host} keeps, and nothing waits to be sent. HQ cannot tell whether it is on another disk or computer.",
            capital(p.name())
        );
        if !restore_tested {
            said.push_str(
                " The recovery words have not been tried from here: `kibiina restore-test`.",
            );
        }
        said
    } else if let Some(p) = places.iter().find(|p| p.verified() == Verified::Failed) {
        format!(
            "Do not count on {}: when it was read back it could not rebuild everything. Run `kibiina sync`, then `kibiina check-copy` on {host}.",
            p.name()
        )
    } else if let Some(p) = found(Copying::UpToDate) {
        format!(
            "{host} has sent everything to {}, but what is there now has not been read back. Run `kibiina check-copy` there before counting on it.",
            p.name()
        )
    } else if let Some(p) = found(Copying::Behind).or_else(|| found(Copying::NotYet)) {
        format!(
            "Not fully copied: {host} still has records or files waiting for {}.",
            p.name()
        )
    } else if let Some(p) = found(Copying::Unreachable) {
        format!("No copy can be confirmed now: {} did not answer.", p.name())
    } else {
        "Unknown: nothing shows that a copy has arrived.".into()
    };
    // A second place that is in trouble is not hidden by a first one that is fine.
    if good.is_some() {
        for p in places {
            if p.copying() == Copying::Unreachable {
                said.push_str(&format!(" {} did not answer.", capital(p.name())));
            } else if p.verified() == Verified::Failed {
                said.push_str(&format!(" {} failed its last check.", capital(p.name())));
            }
        }
    }
    said
}

fn capital(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(letters).collect()
    })
}

/// The `copy` part of what `look` says about a computer in a circle.
pub fn report(
    host: &str,
    road: &str,
    places: Option<&[Place]>,
    restore_tested_ms: Option<u64>,
    now_ms: u64,
) -> Value {
    let none = || {
        format!(
            "Not backed up: {host} is in the circle, and the circle has no keeper or shared folder, so nothing is copied from it."
        )
    };
    let Some(places) = places else {
        let summary = if road == "none" {
            none()
        } else {
            format!(
                "Unknown: the Kibiina on {host} cannot say what was copied or checked. Update it, and do not count on a copy until it can."
            )
        };
        return json!({ "places": "unknown", "restore_tested": "unknown", "summary": summary });
    };
    let summary = if places.is_empty() {
        none()
    } else {
        summary(host, places, restore_tested_ms.is_some())
    };
    json!({
        "places": places.iter().map(|p| p.json(now_ms)).collect::<Vec<_>>(),
        "restore_tested": restore_tested_ms.map_or_else(|| "never".into(), |at| ago(at, now_ms)),
        "summary": summary,
    })
}
