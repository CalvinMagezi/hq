//! The plain words for a rule learned from approvals (`docs/security/APPROVAL_RULES.md`): what
//! the card's "Always allow" button says, and what the weekly review asks. One place, so the card,
//! the apps and the review never word the same rule two ways. Built from the store's own columns
//! (project, shape, destination), never from anything a model wrote.

/// The shape a push rule stores.
pub const SHAPE_PUSH: &str = "git push";
/// The shape a rule for one kind of command in one folder stores. Its project is
/// `<computer>:<folder>` and its destination the kind's own words (`git commit`).
pub const SHAPE_KIND: &str = "workspace";

/// A rule made from a streak is reviewed this long after it was made.
pub const REVIEW_DAYS: i64 = 7;

/// `<computer>` and `<folder>` of a kind rule's project.
fn split_project(project: &str) -> (&str, &str) {
    project.split_once(':').unwrap_or(("", project))
}

/// What the rule lets run with no card, in a few words: `pushing acme/widgets:feat-a`,
/// `git commit in /work/app on laptop`.
pub fn what(shape: &str, project: &str, destination: &str) -> String {
    match shape {
        SHAPE_PUSH => format!("pushing {destination}"),
        SHAPE_KIND => {
            let (host, cwd) = split_project(project);
            if host.is_empty() {
                format!("{destination} in {cwd}")
            } else {
                format!("{destination} in {cwd} on {host}")
            }
        }
        _ => "this here".to_string(),
    }
}

/// The button on the approval card.
pub fn offer_label(shape: &str, project: &str, destination: &str) -> String {
    format!("Always allow {}", what(shape, project, destination))
}

/// The title of the review card, a week after the rule was made.
pub fn review_title(shape: &str, project: &str, destination: &str) -> String {
    format!(
        "Keep \"always allow {}\" for good?",
        what(shape, project, destination)
    )
}

/// The body of the review card: what the owner is choosing between.
pub fn review_body(uses: i64) -> String {
    let used = match uses {
        0 => "It has not been used yet.".to_string(),
        1 => "It has been used once.".to_string(),
        n => format!("It has been used {n} times."),
    };
    format!(
        "You made this rule {REVIEW_DAYS} days ago by approving the same thing three times. {used} \
         Approve keeps it with no end date (you can still remove it any time). Reject resets it: \
         HQ asks again, and the rule is earned again by three approvals. Left unanswered, it stops \
         working in a few days and resets."
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_push_rule_and_a_kind_rule_read_plainly() {
        assert_eq!(
            offer_label(SHAPE_PUSH, "acme/widgets", "acme/widgets:feat-a"),
            "Always allow pushing acme/widgets:feat-a"
        );
        assert_eq!(
            offer_label(SHAPE_KIND, "laptop:/work/app", "git commit"),
            "Always allow git commit in /work/app on laptop"
        );
        assert_eq!(
            what(SHAPE_KIND, "/work/app", "git add"),
            "git add in /work/app"
        );
    }

    #[test]
    fn the_review_says_what_each_answer_does() {
        let body = review_body(4);
        assert!(body.contains("used 4 times"));
        assert!(body.contains("Approve keeps it") && body.contains("Reject resets it"));
        assert!(
            review_title(SHAPE_KIND, "laptop:/w/app", "git add")
                .contains("git add in /w/app on laptop")
        );
    }
}
