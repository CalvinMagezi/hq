//! The morning's lines about goals: at most two for each that changed.

use super::*;

/// A goal that moved in the past day: where it stands, and the newest thing that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoalNews {
    pub id: String,
    pub title: String,
    pub done: i64,
    pub total: i64,
    pub news: String,
    /// Changes when there is something new to say.
    pub at: i64,
}

/// At most two lines for each goal that changed: where it stands, and what happened.
pub(super) fn add_goal_rows(groups: &mut Vec<Group>, s: &Signals) {
    for goal in &s.goals {
        add_row(
            groups,
            Section::Lanes,
            Some(row(
                format!("goal:{}:{}", goal.id, goal.done),
                format!(
                    "Goal: {}, {} of {}",
                    one_line(&goal.title),
                    goal.done,
                    goal.total
                ),
                None,
            )),
        );
        add_row(
            groups,
            Section::Lanes,
            Some(row(
                format!("goal-news:{}:{}", goal.id, goal.at),
                one_line(&goal.news),
                None,
            )),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_goal_that_moved_gets_two_lines_in_the_morning() {
        let signals = Signals {
            goals: vec![GoalNews {
                id: "goal-1".into(),
                title: "Twenty guests".into(),
                done: 4,
                total: 20,
                news: "TK-9 passed its check".into(),
                at: 7,
            }],
            ..Signals::default()
        };
        let rows: Vec<String> = morning(&signals)
            .into_iter()
            .flat_map(|g| g.rows)
            .map(|r| r.text)
            .collect();
        assert_eq!(
            rows,
            ["Goal: Twenty guests, 4 of 20", "TK-9 passed its check"]
        );
        assert!(morning(&Signals::default()).is_empty());
    }
}
