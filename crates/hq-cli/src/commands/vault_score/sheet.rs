//! The question sheet: a note the owner keeps under `Exports/Vault-Score/`, and how one read
//! path's answers are placed against it. Nothing here reads the vault or runs a tool.

use anyhow::{Result, bail};
use chrono::NaiveDate;
use hq_db::note_index::meta::{parse_front_matter, yaml_str_list};

/// How far down a list of answers still counts.
pub const TOP: usize = 5;

/// The accepted-notes column for a question the vault holds no answer to.
const NO_ANSWER: &str = "NONE";
/// The accepted-notes column for a question answered by whatever changed lately.
const CHANGED_SINCE: &str = "any note changed on or after ";

/// What counts as a right answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Accepted {
    /// The vault holds no answer.
    Nothing,
    /// The first answer must be a note changed on or after this day.
    ChangedSince(NaiveDate),
    /// Every group must be met in the top answers; a group is met by any of its path pieces.
    All(Vec<Vec<String>>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Question {
    pub id: String,
    pub text: String,
    pub accepted: Accepted,
    /// The words the keyword path is asked with.
    pub keywords: String,
    /// The places the sheet recorded when it was written, one per read path, where it has them.
    pub baseline: Vec<Option<usize>>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Sheet {
    /// Path pieces never counted as answers (the `leave_out` property): notes that quote the
    /// questions.
    pub leave_out: Vec<String>,
    pub questions: Vec<Question>,
}

fn accepted(column: &str) -> Result<Accepted> {
    let column = column.trim();
    if column == NO_ANSWER {
        return Ok(Accepted::Nothing);
    }
    if let Some(rest) = column.strip_prefix(CHANGED_SINCE) {
        let day = rest.get(..10).unwrap_or(rest);
        return Ok(Accepted::ChangedSince(day.parse()?));
    }
    let groups: Vec<Vec<String>> = column
        .split("&&")
        .map(|group| {
            group
                .split('|')
                .map(|piece| piece.trim().to_string())
                .filter(|piece| !piece.is_empty())
                .collect()
        })
        .collect();
    if groups.iter().any(Vec::is_empty) {
        bail!("an accepted-notes column is empty");
    }
    Ok(Accepted::All(groups))
}

/// Read the sheet. Questions are the lines of its first code block, split by tabs: id, type,
/// question, accepted notes, keywords, then optionally one recorded place per read path.
pub fn parse(note: &str) -> Result<Sheet> {
    let (front, body) = hq_core::frontmatter_utils::split_frontmatter(note.trim_start());
    let mut sheet = Sheet {
        leave_out: yaml_str_list(&parse_front_matter(front), "leave_out"),
        questions: Vec::new(),
    };
    let block = body
        .lines()
        .skip_while(|line| !line.starts_with("```"))
        .skip(1)
        .take_while(|line| !line.starts_with("```"));
    for (number, line) in block.enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let columns: Vec<&str> = line.split('\t').collect();
        let [id, _kind, text, notes, keywords, recorded @ ..] = columns.as_slice() else {
            // The line number only: an error message can end up in a log.
            bail!(
                "question line {} does not have five tab-separated columns",
                number + 1
            );
        };
        sheet.questions.push(Question {
            id: id.trim().to_string(),
            text: text.trim().to_string(),
            accepted: accepted(notes)
                .map_err(|e| e.context(format!("question line {}", number + 1)))?,
            keywords: keywords.trim().to_string(),
            baseline: recorded.iter().map(|p| p.trim().parse().ok()).collect(),
        });
    }
    if sheet.questions.is_empty() {
        bail!("no questions found: they go in a code block, one per line");
    }
    Ok(sheet)
}

/// The place (1 is first) of the answer in `hits`, or 0 when it is not in the top [`TOP`].
/// Where several notes are needed, the place of the lowest of them. `changed` says on which day a
/// hit was last changed.
pub fn place(
    accepted: &Accepted,
    hits: &[String],
    changed: impl Fn(&str) -> Option<NaiveDate>,
) -> usize {
    let top = &hits[..hits.len().min(TOP)];
    match accepted {
        Accepted::Nothing => 0,
        Accepted::ChangedSince(since) => usize::from(
            top.first()
                .and_then(|path| changed(path))
                .is_some_and(|day| day >= *since),
        ),
        Accepted::All(groups) => {
            let mut lowest = 0;
            for group in groups {
                let found = top
                    .iter()
                    .position(|path| group.iter().any(|piece| path.contains(piece.as_str())));
                match found {
                    Some(at) => lowest = lowest.max(at + 1),
                    None => return 0,
                }
            }
            lowest
        }
    }
}

/// What a read path scored over the questions that have an answer.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Totals {
    pub asked: usize,
    pub first: usize,
    pub top: usize,
    /// The sum of one over each place, for the mean.
    reciprocal: f64,
}

impl Totals {
    pub fn add(&mut self, place: usize) {
        self.asked += 1;
        if place == 1 {
            self.first += 1;
        }
        if place > 0 {
            self.top += 1;
            self.reciprocal += 1.0 / place as f64;
        }
    }

    /// Mean reciprocal rank: 1.0 when every answer comes first.
    pub fn mean_reciprocal_rank(&self) -> f64 {
        if self.asked == 0 {
            0.0
        } else {
            self.reciprocal / self.asked as f64
        }
    }
}
