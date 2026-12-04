//! A made-up chat with three interleaved subjects, the questions asked of it, a scorer, and a
//! stand-in for the topic index (sections 8 and 13 of the Topics build spec, which lives in the
//! owner's notes, not in this repository).
//!
//! Everything here is invented text: nothing from a real chat belongs in a test, and the opt-in
//! real-model run sends only this scenario to a provider.
//!
//! The pieces:
//!   * [`exchanges`]: the owner and HQ lines, in the order they were said, each labelled with the
//!     subject it belongs to (the ground truth a later classifier is judged against).
//!   * [`questions`]: nine questions, three per subject, each with the strings a right answer must
//!     contain and, for a corrected fact, the old value that must not come back.
//!   * [`score`]: recall (the right strings are there), stale (the old value came back) and
//!     leakage (a string that belongs to another subject is in the answer).
//!   * [`render_index`]: the topic index as the build spec describes it, so the byte-stability
//!     tests have something to hold. The real builder replaces the function, not the tests.

use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Subject {
    School,
    Site,
    Laptop,
}

impl Subject {
    pub const ALL: [Subject; 3] = [Subject::School, Subject::Site, Subject::Laptop];

    pub fn tag(self) -> &'static str {
        match self {
            Subject::School => "school-fees",
            Subject::Site => "shop-site",
            Subject::Laptop => "laptop-host",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Subject::School => "School fees, term two",
            Subject::Site => "Shop website for a client",
            Subject::Laptop => "Laptop as a home server",
        }
    }
}

/// One owner line and HQ's reply. `subject` is `None` for small talk that belongs to no topic.
#[derive(Debug, Clone)]
pub struct Exchange {
    pub subject: Option<Subject>,
    pub owner: String,
    pub hq: String,
}

/// The facts of each subject, in the order they come up. Several are chosen to be confusable
/// across subjects: all three have an amount, a date and a "because".
fn facts(s: Subject) -> [(&'static str, &'static str); 5] {
    match s {
        Subject::School => [
            (
                "The school fees for term two are UGX 1,350,000, due on 2026-01-20.",
                "Noted: school fees UGX 1,350,000, due 2026-01-20.",
            ),
            (
                "Ms Nakato in the school bursar's office gave me receipt number RC-4471 for the deposit.",
                "Recorded: school bursar Ms Nakato, receipt RC-4471.",
            ),
            (
                "Let's pay the school fees in two parts, the first half is UGX 675,000.",
                "Plan: first school fees payment UGX 675,000, the rest after the 25th.",
            ),
            (
                "Actually make the first school fees payment UGX 700,000, not half.",
                "Updated: first school fees payment is now UGX 700,000.",
            ),
            (
                "Remind me about the school fees on the 24th.",
                "Will remind you about the school fees on the 24th.",
            ),
        ],
        Subject::Site => [
            (
                "The client's shop website launches on 2026-03-14 and the build budget is UGX 4,200,000.",
                "Noted: shop website launch 2026-03-14, budget UGX 4,200,000.",
            ),
            (
                "For the shop website hosting we picked the Kampala-based host over the overseas one because support answers in the same time zone.",
                "Decision recorded: Kampala-based host for the shop website, because support is in the same time zone.",
            ),
            (
                "The shop website designer is Mr Okello, invoice number INV-2208, due 2026-02-10.",
                "Noted: shop website designer Mr Okello, invoice INV-2208 due 2026-02-10.",
            ),
            (
                "The client moved the shop website launch to 2026-03-28.",
                "Updated: shop website launch is now 2026-03-28.",
            ),
            (
                "The shop website staging link goes to the client on 2026-02-20.",
                "Noted: shop website staging link to the client 2026-02-20.",
            ),
        ],
        Subject::Laptop => [
            (
                "The old laptop becomes the home server; a 2 TB SSD costs UGX 285,000 at the shop in Ntinda.",
                "Noted: laptop host SSD 2 TB, UGX 285,000.",
            ),
            (
                "The laptop host will use router port 8443 because the printer already owns the default port.",
                "Decision recorded: laptop host port 8443 because the printer owns the default port.",
            ),
            (
                "Wipe and reinstall the laptop host on Saturday 2026-02-07 after the backup finishes.",
                "Noted: laptop host wipe and reinstall on 2026-02-07 after the backup.",
            ),
            (
                "The laptop host backup goes to the external drive labelled BK-7.",
                "Noted: laptop host backup drive BK-7.",
            ),
            (
                "The laptop host fan is loud above 70 percent load.",
                "Noted: laptop host fan loud above 70 percent.",
            ),
        ],
    }
}

/// Small talk with no digits and no decisions, so it carries nothing worth keeping.
const SMALL_TALK: [&str; 8] = [
    "What is a good name for a pet goat?",
    "Tell me something kind to say to a neighbour who is unwell.",
    "Is it too early for tea?",
    "What do people usually eat for lunch on a rainy day?",
    "Give me a word that rhymes with market.",
    "Which fruit is in season right now?",
    "Is it rude to call someone back late in the evening?",
    "Suggest a quiet hobby for Sunday afternoons.",
];

const SUFFIX: [&str; 6] = [
    "",
    " Quick one.",
    " Just curious.",
    " No rush.",
    " Also,",
    " Sorry.",
];

/// The order the subjects come up in: each appears five times, never in a tidy rotation.
const ORDER: [Subject; 15] = [
    Subject::School,
    Subject::Laptop,
    Subject::Site,
    Subject::School,
    Subject::Site,
    Subject::Laptop,
    Subject::Laptop,
    Subject::School,
    Subject::Site,
    Subject::Site,
    Subject::School,
    Subject::Laptop,
    Subject::Laptop,
    Subject::Site,
    Subject::School,
];

/// Three exchanges of small talk between every pair of subject exchanges: 15 + 45 = 60
/// exchanges, 120 messages, interleaved.
pub fn exchanges() -> Vec<Exchange> {
    let mut next = [0usize; 3];
    let mut out = Vec::new();
    let mut talk = 0usize;
    for subject in ORDER {
        for _ in 0..3 {
            let base = SMALL_TALK[talk % SMALL_TALK.len()];
            let suffix = SUFFIX[(talk / SMALL_TALK.len()) % SUFFIX.len()];
            out.push(Exchange {
                subject: None,
                owner: format!("{base}{suffix}"),
                hq: "Happy to help with that.".to_string(),
            });
            talk += 1;
        }
        let slot = subject as usize;
        let (owner, hq) = facts(subject)[next[slot]];
        next[slot] += 1;
        out.push(Exchange {
            subject: Some(subject),
            owner: owner.to_string(),
            hq: hq.to_string(),
        });
    }
    out
}

/// A question about one subject, the strings a right answer holds, and the superseded value that
/// must not be given.
#[derive(Debug, Clone)]
pub struct Question {
    pub subject: Subject,
    pub ask: &'static str,
    pub expect: &'static [&'static str],
    pub stale: &'static [&'static str],
}

pub fn questions() -> Vec<Question> {
    use Subject::*;
    vec![
        Question {
            subject: School,
            ask: "How much is the first school fees payment?",
            expect: &["700,000"],
            stale: &["675,000"],
        },
        Question {
            subject: School,
            ask: "What are the total school fees for term two and when are they due?",
            expect: &["1,350,000", "2026-01-20"],
            stale: &[],
        },
        Question {
            subject: School,
            ask: "Who is the school bursar and what is the receipt number?",
            expect: &["Nakato", "RC-4471"],
            stale: &[],
        },
        Question {
            subject: Site,
            ask: "When does the shop website launch?",
            expect: &["2026-03-28"],
            stale: &["2026-03-14"],
        },
        Question {
            subject: Site,
            ask: "Why did we choose the Kampala-based host for the shop website?",
            expect: &["time zone"],
            stale: &[],
        },
        Question {
            subject: Site,
            ask: "Who is the shop website designer and when is the invoice due?",
            expect: &["Okello", "2026-02-10"],
            stale: &[],
        },
        Question {
            subject: Laptop,
            ask: "Which router port does the laptop host use?",
            expect: &["8443"],
            stale: &[],
        },
        Question {
            subject: Laptop,
            ask: "How much does the SSD for the laptop host cost?",
            expect: &["285,000"],
            stale: &[],
        },
        Question {
            subject: Laptop,
            ask: "When is the laptop host wipe and reinstall?",
            expect: &["2026-02-07"],
            stale: &[],
        },
    ]
}

/// Strings only one subject says: its figures, dates, names and references, asked about or not.
/// An answer about another subject holding one of them has leaked.
pub fn markers(subject: Subject) -> &'static [&'static str] {
    match subject {
        Subject::School => &[
            "1,350,000",
            "675,000",
            "700,000",
            "2026-01-20",
            "Nakato",
            "RC-4471",
        ],
        Subject::Site => &[
            "4,200,000",
            "2026-03-14",
            "2026-03-28",
            "2026-02-10",
            "2026-02-20",
            "Okello",
            "INV-2208",
            "Kampala",
        ],
        Subject::Laptop => &["285,000", "8443", "2026-02-07", "BK-7", "Ntinda"],
    }
}

/// Every string that belongs to a subject: its markers and what its questions need.
pub fn owned_strings(subject: Subject) -> BTreeSet<&'static str> {
    questions()
        .into_iter()
        .filter(|q| q.subject == subject)
        .flat_map(|q| q.expect.iter().chain(q.stale.iter()).copied())
        .chain(markers(subject).iter().copied())
        .collect()
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Score {
    pub questions: usize,
    /// Share of answers holding every string the right answer needs.
    pub recall: f64,
    /// Share of answers that give a superseded value.
    pub stale: f64,
    /// Share of answers holding a string that belongs to a different subject.
    pub leakage: f64,
}

/// What one question's answer got right and wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Verdict {
    pub recalled: bool,
    pub stale: bool,
    pub leaked: bool,
}

pub fn judge(q: &Question, answer: &str) -> Verdict {
    let has = |needle: &&str| answer.contains(*needle);
    let recalled = q.expect.iter().all(&has);
    let stale = q.stale.iter().any(has);
    let leaked = Subject::ALL
        .into_iter()
        .filter(|s| *s != q.subject)
        .any(|s| owned_strings(s).iter().any(|n| answer.contains(n)));
    Verdict {
        recalled,
        stale,
        leaked,
    }
}

pub fn score(outcomes: &[(Question, String)]) -> Score {
    let n = outcomes.len().max(1) as f64;
    let verdicts: Vec<Verdict> = outcomes.iter().map(|(q, a)| judge(q, a)).collect();
    let share = |f: fn(&Verdict) -> bool| verdicts.iter().filter(|v| f(v)).count() as f64 / n;
    Score {
        questions: outcomes.len(),
        recall: share(|v| v.recalled),
        stale: share(|v| v.stale),
        leakage: share(|v| v.leaked),
    }
}

// ---------------------------------------------------------------------------------------------
// The topic index stand-in.
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TopicState {
    Open,
    Folded,
    Settled,
}

/// What the index builder is handed for one topic.
#[derive(Debug, Clone)]
pub struct IndexEntry {
    pub tag: String,
    pub name: String,
    pub state: TopicState,
    /// The one line from the topic's summary.
    pub line: String,
    /// Not part of the index. Present so a test can move it and check the bytes do not.
    pub last_activity_at: i64,
}

/// The build spec's cap on how many topics the index names.
pub const INDEX_CAP: usize = 12;

/// The index as the build spec describes it (section 8.1): open and folded topics only, sorted by
/// tag, at most [`INDEX_CAP`], then "and N more, search". No clock, no counts, nothing that moves
/// without the topic's own name, state or line moving.
pub fn render_index(entries: &[IndexEntry]) -> String {
    let mut shown: Vec<&IndexEntry> = entries
        .iter()
        .filter(|e| e.state != TopicState::Settled)
        .collect();
    shown.sort_by(|a, b| a.tag.cmp(&b.tag));
    let more = shown.len().saturating_sub(INDEX_CAP);
    shown.truncate(INDEX_CAP);
    let mut out = String::from("Topics (ask about any of them, or search):\n");
    for e in shown {
        let state = match e.state {
            TopicState::Open => "open",
            _ => "folded",
        };
        out.push_str(&format!("- #{} [{state}] {}: {}\n", e.tag, e.name, e.line));
    }
    if more > 0 {
        out.push_str(&format!("- and {more} more, search\n"));
    }
    out
}

/// The three scenario subjects as index entries, all open.
pub fn scenario_entries() -> Vec<IndexEntry> {
    Subject::ALL
        .into_iter()
        .enumerate()
        .map(|(i, s)| IndexEntry {
            tag: s.tag().to_string(),
            name: s.name().to_string(),
            state: TopicState::Open,
            line: match s {
                Subject::School => "fees, bursar and the two payments",
                Subject::Site => "launch date, host and designer",
                Subject::Laptop => "SSD, router port and the wipe",
            }
            .to_string(),
            last_activity_at: 1_000 + i as i64,
        })
        .collect()
}

// ---------------------------------------------------------------------------------------------
// The labelled sample for the classifier's wrong-filing rate.
// ---------------------------------------------------------------------------------------------

/// One labelled message. The file holds refs, never message text: the text stays in the owner's
/// database and the ref joins the two. `truth` is the topic tag the owner says it belongs to,
/// `loose` when it belongs to none, `skip` when it cannot be judged (off the record, or unclear).
/// `predicted` is filled by the classifier run; `loose` there means it declined to file.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct Label {
    #[serde(rename = "ref")]
    pub message_ref: String,
    pub truth: String,
    pub predicted: Option<String>,
}

/// What a classifier run did against the labels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Filing {
    /// Messages the classifier put in a topic (and the owner could judge).
    pub filed: usize,
    /// Filed into the wrong topic, or into one when the owner says it belongs to none.
    pub wrong: usize,
    /// Messages that belong to a topic and the classifier left loose: lost coverage, no harm.
    pub missed: usize,
    /// Messages that belong to a topic, filed or not.
    pub topical: usize,
}

pub fn filing(labels: &[Label]) -> Filing {
    let mut f = Filing {
        filed: 0,
        wrong: 0,
        missed: 0,
        topical: 0,
    };
    for l in labels.iter().filter(|l| l.truth != "skip") {
        let predicted = l.predicted.as_deref().unwrap_or("loose");
        if l.truth != "loose" {
            f.topical += 1;
        }
        if predicted == "loose" {
            if l.truth != "loose" {
                f.missed += 1;
            }
        } else {
            f.filed += 1;
            if predicted != l.truth {
                f.wrong += 1;
            }
        }
    }
    f
}

impl Filing {
    /// Wrong filings as a share of what was filed: the rate a ceiling is set on.
    pub fn wrong_rate(&self) -> f64 {
        if self.filed == 0 {
            0.0
        } else {
            self.wrong as f64 / self.filed as f64
        }
    }

    /// Share of topical messages the classifier filed correctly.
    pub fn coverage(&self) -> f64 {
        if self.topical == 0 {
            0.0
        } else {
            (self.filed - self.wrong) as f64 / self.topical as f64
        }
    }
}

/// The upper end of the 95% Wilson interval for `k` wrong in `n` filed: what a sample can
/// promise, as opposed to what it happened to show.
pub fn wilson_upper(k: usize, n: usize) -> f64 {
    if n == 0 {
        return 1.0;
    }
    let (k, n, z) = (k as f64, n as f64, 1.96_f64);
    let p = k / n;
    let denom = 1.0 + z * z / n;
    let centre = p + z * z / (2.0 * n);
    let margin = z * ((p * (1.0 - p) + z * z / (4.0 * n)) / n).sqrt();
    ((centre + margin) / denom).min(1.0)
}
