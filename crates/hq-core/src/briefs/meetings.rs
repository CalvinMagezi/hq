//! The morning brief's meetings: what is on today, and what earlier meetings proposed.

use super::*;

/// Most meetings listed on a morning brief.
pub const MAX_MEETINGS: usize = 6;

/// One of today's meetings. The title is the sender's words, shown on this device only.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MeetingRef {
    pub event_id: String,
    /// The start on the owner's own clock (`09:00`).
    pub at: String,
    pub title: String,
    /// The newest note from an earlier meeting of the same title: its path and day (`15 Dec`).
    pub last_notes: Option<(String, String)>,
}

/// Proposed tasks start nothing until the owner keeps them, so the brief says they are there.
pub(super) fn proposals_row(s: &Signals) -> Option<Row> {
    let n = s.meeting_proposals;
    (n > 0).then(|| {
        row(
            format!("meetprop:{n}"),
            format!(
                "{} from meetings: keep or drop",
                plural(n, "task proposed", "tasks proposed")
            ),
            Some("tasks"),
        )
    })
}

/// Every meeting of the day is listed, up to the brief's row cap.
pub(super) fn meetings(s: &Signals) -> Option<Group> {
    let rows: Vec<Row> = s
        .meetings
        .iter()
        .take(MAX_MEETINGS)
        .map(|m| {
            let title = match one_line(&m.title) {
                t if t.is_empty() => "Meeting".to_string(),
                t => t,
            };
            let last = m
                .last_notes
                .as_ref()
                .map(|(_, day)| format!(" (last notes {day})"))
                .unwrap_or_default();
            // The note's day stays readable however long the title is.
            let room = MAX_ROW_CHARS.saturating_sub(m.at.len() + last.len() + 1);
            let title: String = title.chars().take(room).collect();
            let mut r = row(
                format!("meet:{}:{}", m.event_id, m.at),
                format!("{} {title}{last}", m.at),
                None,
            );
            r.open = m
                .last_notes
                .as_ref()
                .map(|(path, _)| format!("note:{path}"));
            r
        })
        .collect();
    let more = s.meetings.len().saturating_sub(rows.len());
    (!rows.is_empty()).then_some(Group {
        section: Section::Meetings,
        rows,
        more,
    })
}
