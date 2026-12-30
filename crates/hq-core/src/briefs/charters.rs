//! The brief's lines about charters in force and full passes held.

use super::*;

/// What HQ will do next on its own, inside each charter in force, so the owner can stop it
/// instead of having to approve it. One line per charter, then up to two tasks it will start.
/// Never the reason a brief is made. The goal is the one the owner approved; a task is named only
/// when it passed the same checks as a start offer (`TaskRef::tainted` is never shown).
pub(super) fn add_charter_rows(groups: &mut Vec<Group>, s: &Signals) {
    for (id, line) in &s.passes {
        let shown = row(format!("pass:{id}"), one_line(line), Some("helpers"));
        add_row(groups, Section::Lanes, Some(shown));
    }
    for c in &s.charters {
        add_row(
            groups,
            Section::Lanes,
            Some(row(
                format!("charter:{}", c.id),
                format!("Charter until {}: {}", c.until, one_line(&c.goal)),
                Some("helpers"),
            )),
        );
        for t in c.next.iter().filter(|t| !t.tainted).take(2) {
            add_row(
                groups,
                Section::Lanes,
                Some(row(
                    format!("charter-next:{}:{}", c.id, t.id),
                    format!("HQ will start {} by itself", t.shown()),
                    Some(&format!("task:{}", t.id)),
                )),
            );
        }
    }
}
