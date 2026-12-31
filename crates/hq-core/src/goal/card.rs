//! The words of a goal's cards, built by HQ from the stored record. No model text reaches a card
//! except the fields [`super::Spec::parse`] accepted, and every field that gives authority
//! (repositories, folders, computers, check commands) is shown.

use crate::ask::{AskOption, AskQuestion, AskSpec, Risk, Urgency};

use super::{Check, Spec};

fn option(id: &str, label: &str, recommended: bool) -> AskOption {
    AskOption {
        id: id.into(),
        label: label.into(),
        recommended,
        description: None,
        consequence: None,
    }
}

fn clip(s: &str, max: usize) -> String {
    match s.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &s[..at]),
        None => s.to_string(),
    }
}

/// One single-choice card.
pub fn ask(
    title: &str,
    context: String,
    question: (&str, &str),
    options: &[(&str, &str, bool)],
    risk: Risk,
) -> AskSpec {
    AskSpec {
        title: clip(title, crate::ask::MAX_TITLE_CHARS - 1),
        context,
        task_id: None,
        initiative_id: None,
        urgency: Urgency::Today,
        risk,
        questions: vec![AskQuestion {
            id: question.0.into(),
            header: "Goal".into(),
            question: question.1.into(),
            multi: false,
            options: options
                .iter()
                .map(|(id, label, rec)| option(id, label, *rec))
                .collect(),
            sign_in: None,
        }],
        default_after: None,
        confidence: None,
    }
}

fn bullets(out: &mut String, head: &str, items: &[String]) {
    if items.is_empty() {
        return;
    }
    out.push_str(&format!("\n{head}\n"));
    for i in items {
        out.push_str(&format!("- {i}\n"));
    }
}

/// What the goal card says: the goal, how we will know it is met, what is in and out of bounds,
/// the first tasks, what only the owner can do, and what the one yes allows.
pub fn goal_context(spec: &Spec) -> String {
    let mut out = format!("{}\nWhy: {}\n\nDone when:\n", spec.title, spec.why);
    for (i, l) in spec.done.iter().enumerate() {
        out.push_str(&format!("{}. {}", i + 1, l.text));
        match &l.check {
            Check::Count => out.push_str(&format!(" (HQ counts {} checked items)", l.target)),
            Check::Command {
                host,
                cwd,
                argv,
                frozen,
            } => {
                out.push_str(&format!(
                    " (HQ runs `{}` in {cwd}{})",
                    argv.join(" "),
                    host.as_deref()
                        .map(|h| format!(" on {h}"))
                        .unwrap_or_default()
                ));
                if !frozen.is_empty() {
                    out.push_str(&format!("; {} must not change", frozen.join(", ")));
                }
            }
            Check::File { path, .. } => out.push_str(&format!(" (the file {path} exists)")),
            Check::Link { url } => out.push_str(&format!(" ({url} answers)")),
            Check::Judged => out.push_str(" (a model that did not do the work judges it)"),
        }
        out.push('\n');
    }
    let mut inside = Vec::new();
    if !spec.in_scope.repos.is_empty() {
        inside.push(format!("repositories: {}", spec.in_scope.repos.join(", ")));
    }
    if !spec.in_scope.folders.is_empty() {
        inside.push(format!("folders: {}", spec.in_scope.folders.join(", ")));
    }
    if !spec.in_scope.hosts.is_empty() {
        inside.push(format!("computers: {}", spec.in_scope.hosts.join(", ")));
    }
    inside.extend(spec.in_scope.other.iter().cloned());
    bullets(&mut out, "May touch:", &inside);
    bullets(&mut out, "Must not touch:", &spec.out_of_scope);
    let steps: Vec<String> = spec
        .first_steps
        .iter()
        .map(|s| format!("{} ({})", s.title, s.skill))
        .collect();
    bullets(&mut out, "First tasks:", &steps);
    bullets(&mut out, "Only you can do:", &spec.needs_owner);
    bullets(&mut out, "I'm assuming:", &spec.assumptions);
    out.push_str(&format!(
        "\nOne yes lets HQ start up to {} helpers at once, edit files and run commands inside what it may touch, open pull requests on hq/ branches and file tasks. It asks before merging, pushing to a main branch, spending, sending anything, deleting outside a worktree, using credentials or changing HQ. Ends in {} days, check-in every {} days.",
        spec.helpers_at_once, spec.ends_in_days, spec.review_every_days
    ));
    out
}

pub fn goal_card(spec: &Spec) -> AskSpec {
    ask(
        &format!("Start goal: {}", spec.title),
        goal_context(spec),
        ("start", "Start this goal?"),
        &[
            ("start", "Start", true),
            ("change", "Change something", false),
            ("later", "Not now", false),
        ],
        // Never a lock-screen button: one yes opens a charter.
        Risk::R2,
    )
}

/// After the first three items pass their check.
pub fn first_three_card(title: &str, results: &[String], paused: bool) -> AskSpec {
    let mut context = String::from("The first three results:\n");
    for r in results {
        context.push_str(&format!("- {r}\n"));
    }
    if paused {
        context.push_str("\nNothing beyond the fifth item starts until you answer.");
    }
    ask(
        &format!("First three: {title}"),
        context,
        ("first", "More like these, or change something?"),
        &[
            ("more", "More like these", true),
            ("change", "Change something", false),
            ("stop", "Stop the goal", false),
        ],
        Risk::R1,
    )
}

/// The one open "stuck" card of a goal: what is stuck, what was tried, the options with a
/// recommendation, and what carries on meanwhile.
pub fn blocked_card(
    title: &str,
    stuck: &str,
    tried: &str,
    options: &[String],
    meanwhile: &str,
) -> AskSpec {
    let context = format!("Stuck: {stuck}\nTried: {tried}\nMeanwhile: {meanwhile}");
    let mut opts: Vec<(String, String)> = options
        .iter()
        .take(3)
        .enumerate()
        .map(|(i, o)| {
            (
                format!("o{}", i + 1),
                clip(o, crate::ask::MAX_LABEL_CHARS - 1),
            )
        })
        .collect();
    if opts.len() < 2 {
        opts.push(("skip".into(), "Skip this step".into()));
    }
    if opts.len() < 2 {
        opts.push(("stop".into(), "Stop the goal".into()));
    }
    let opts: Vec<(&str, &str, bool)> = opts
        .iter()
        .enumerate()
        .map(|(i, (id, label))| (id.as_str(), label.as_str(), i == 0))
        .collect();
    ask(
        &format!("Stuck: {title}"),
        context,
        ("unblock", "How should HQ go on?"),
        &opts,
        Risk::R1,
    )
}

/// Several steps stuck after a second attempt, on one card.
pub fn stuck_card(title: &str, stuck: &[String], meanwhile: &str, busy: bool) -> AskSpec {
    let context = format!(
        "Stuck after more than one attempt:\n{}\nMeanwhile: {meanwhile}",
        stuck.join("\n")
    );
    // With other work to carry the goal, leaving these out is the safe choice.
    ask(
        &format!("Stuck: {title}"),
        context,
        ("unblock", "How should HQ go on?"),
        &[
            ("retry", "Try these again", !busy),
            ("skip_all", "Leave these out", busy),
            ("stop", "Stop the goal", false),
        ],
        Risk::R1,
    )
}

pub fn widen_card(title: &str, what: &str) -> AskSpec {
    ask(
        &format!("Widen goal: {title}"),
        format!(
            "A step reaches outside the goal's scope:\n{what}\n\nIt will not run unless you add it."
        ),
        ("widen", "Add this to the goal?"),
        &[("no", "Keep the scope", true), ("yes", "Add it", false)],
        Risk::R2,
    )
}

pub fn review_card(title: &str, progress: &str) -> AskSpec {
    ask(
        &format!("Check-in: {title}"),
        format!("{progress}\n\nStill worth it? Nothing new starts until you answer."),
        ("review", "Carry on?"),
        &[
            ("on", "Carry on", true),
            ("change", "Change something", false),
            ("drop", "Drop it", false),
        ],
        Risk::R1,
    )
}

pub fn met_card(title: &str, proof: &str) -> AskSpec {
    ask(
        &format!("Goal met: {title}"),
        format!("Every done line passed. Work has stopped.\n\n{proof}"),
        ("met", "Close it?"),
        &[
            ("close", "Close the goal", true),
            ("extend", "Extend it", false),
            ("drop", "Drop it", false),
        ],
        Risk::R2,
    )
}

/// A goal paused by HQ: the end date passed, the allowance ran low, or the checker failed.
pub fn paused_card(title: &str, why: &str) -> AskSpec {
    ask(
        &format!("Paused: {title}"),
        why.to_string(),
        ("paused", "What now?"),
        &[
            ("resume", "Resume (two more weeks)", true),
            ("keep", "Keep it paused", false),
            ("drop", "Drop it", false),
        ],
        Risk::R2,
    )
}
