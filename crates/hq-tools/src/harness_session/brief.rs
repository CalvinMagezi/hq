//! A driver turn must not paste a session's brief back into it. The session has
//! had its brief since launch; typed again mid-task, it can contradict the
//! instructions given since and stop the agent on a question about which applies.
//! Prompt text alone did not stop this, so the check is here, in code.

use super::*;
use std::collections::HashSet;

/// Everything a caller said about the work, as the one text the helper is given: each `(lead, text)`
/// in order, a part left out when it is blank or an earlier part already says it. HQ holds a helper
/// to its goal and its definition of done, so both have to reach it.
pub(crate) fn whole_ask(parts: &[(&str, &str)]) -> String {
    let mut ask = String::new();
    for (lead, text) in parts {
        let text = text.trim();
        if text.is_empty() || ask.contains(text) {
            continue;
        }
        if !ask.is_empty() {
            ask.push_str("\n\n");
        }
        ask.push_str(lead);
        ask.push_str(text);
    }
    ask
}

/// What a `harness_session_spawn` call with `args` types, before any skills. The approval card
/// quotes this same text.
pub(crate) fn typed_by_spawn(args: &Value) -> String {
    let text = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or_default();
    whole_ask(&[
        ("", text("prompt")),
        ("Goal: ", text("goal")),
        ("Done when: ", text("done_criteria")),
    ])
}

/// What a `work_intake` call types when it writes a prompt of its own; `None` when it does not and
/// the task's stored text is used. The approval card quotes this same text.
pub(crate) fn typed_by_handoff(
    prompt: &str,
    description: &str,
    acceptance: &str,
) -> Option<String> {
    (!prompt.trim().is_empty()).then(|| {
        whole_ask(&[
            ("", prompt),
            ("", description),
            (
                &format!("{}\n", super::handoff::ACCEPTANCE_HEADING),
                acceptance,
            ),
        ])
    })
}

/// Words per shingle: long enough that ordinary phrasing does not collide.
const SHINGLE_WORDS: usize = 6;
/// Shared shingles below this never count: quoting one acceptance line to say it
/// is still unmet is a fair instruction.
const MIN_SHARED: usize = 12;
/// Share of a brief's shingles an instruction must repeat to count as a re-send.
const SHARE_NUMERATOR: usize = 2;
const SHARE_DENOMINATOR: usize = 5;

fn shingles(text: &str) -> HashSet<String> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    words.windows(SHINGLE_WORDS).map(|w| w.join(" ")).collect()
}

/// `text` repeats most of `brief`: at least `MIN_SHARED` of the brief's
/// shingles, and at least two fifths of them.
pub(super) fn repeats(text: &str, brief: &str) -> bool {
    let brief = shingles(brief);
    if brief.len() < MIN_SHARED {
        return false;
    }
    let shared = shingles(text).intersection(&brief).count();
    shared >= MIN_SHARED && shared * SHARE_DENOMINATOR >= brief.len() * SHARE_NUMERATOR
}

/// Refuses a driver instruction that repeats the session's goal, its definition
/// of done or its task's description.
pub(super) fn refuse_repeated_brief(
    db: &Arc<Database>,
    session_id: &str,
    text: &str,
) -> Result<()> {
    let row = get_row(db, session_id)?;
    let task = row
        .mission_id
        .as_deref()
        .and_then(|id| db.with_conn(|c| Ok(task_goal(c, id))).ok().flatten());
    let sources = [
        row.goal.as_deref(),
        row.done_criteria.as_deref(),
        task.as_deref(),
    ];
    if sources
        .into_iter()
        .flatten()
        .any(|brief| repeats(text, brief))
    {
        bail!(
            "this instruction repeats most of session {session_id}'s brief, which it has had since it started. \
             Sending it again mid-task can contradict what it was told since. Send only the next step, in a sentence or two, \
             or name the task to continue."
        );
    }
    Ok(())
}

/// A short fingerprint of an instruction's words, ignoring case and punctuation. It is stored
/// instead of the text, which the audit trail never keeps.
fn fingerprint(text: &str) -> String {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    // FNV-1a over the normalised words: stable across runs, which `DefaultHasher` does not promise.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in words.join(" ").bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Refuses a driver instruction that is the one it already sent this session, when the turn
/// that followed showed nothing new. Typing "continue" again at an agent that made no progress
/// is how a driver and a stuck agent loop until the budget runs out, so the driver is told to
/// say what it needs from the owner instead.
pub(super) fn refuse_repeated_instruction(
    db: &Arc<Database>,
    session_id: &str,
    text: &str,
) -> Result<()> {
    let row = get_row(db, session_id)?;
    if row.no_progress_streak < 1 {
        return Ok(());
    }
    let last =
        db.with_conn(|c| registry::last_event_detail(c, session_id, registry::EVENT_INSTRUCTION))?;
    if last.as_deref() == Some(fingerprint(text).as_str()) {
        bail!(
            "this is the instruction you already sent session {session_id}, and its last turn showed nothing new. \
             Sending it again will not change that. Read the session, send something different that fits what it is \
             stuck on, or answer with `Needs you:` and the one question for the owner."
        );
    }
    Ok(())
}

/// Remember a driver instruction that was sent, as a fingerprint.
pub(super) fn note_instruction(db: &Arc<Database>, session_id: &str, text: &str) {
    let fp = fingerprint(text);
    if let Err(e) = db.with_conn(|c| {
        registry::record_event(
            c,
            session_id,
            registry::EVENT_INSTRUCTION,
            registry::ACTOR_HQ,
            Some(&fp),
        )
    }) {
        tracing::warn!(session = session_id, error = %e, "could not remember the driver's instruction");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BRIEF: &str = "Build plan task 3 of the booking redesign on the feature branch, per the brief file, \
        and commit it without pushing. Booking records gain venue, party size, channel, createdAt and confirmedAt; \
        legacy note fields are optional and no longer written; the cancellation window is enforced at thirty minutes \
        and never in the past; a migration exists with dry run on by default and tests; generated code is \
        regenerated; the targeted tests, typecheck and lint pass.";

    #[test]
    fn the_brief_pasted_back_whole_or_mostly_is_a_repeat() {
        assert!(repeats(BRIEF, BRIEF));
        let mostly: String = BRIEF.split(';').take(4).collect::<Vec<_>>().join(";");
        assert!(repeats(&format!("Reminder of your task: {mostly}"), BRIEF));
    }

    #[test]
    fn a_next_step_or_one_quoted_line_is_not() {
        assert!(!repeats(
            "Continue with task 4. Its acceptance is on the task.",
            BRIEF
        ));
        assert!(!repeats(
            "The cancellation window is enforced at thirty minutes and never in the past: \
             the test for the past case still fails, fix that next.",
            BRIEF
        ));
    }

    #[test]
    fn a_fingerprint_ignores_case_and_punctuation_and_nothing_else() {
        assert_eq!(
            fingerprint("Continue, please!"),
            fingerprint("continue please")
        );
        assert_ne!(fingerprint("continue please"), fingerprint("continue now"));
    }

    fn session(streak: i64) -> Arc<Database> {
        let db = Arc::new(Database::open_memory().unwrap());
        db.with_conn(|c| {
            registry::insert(
                c,
                &registry::NewSession {
                    id: "hs-r",
                    harness: "claude-code",
                    label: "",
                    cwd: "/t",
                    mission_id: None,
                    placement: registry::Placement {
                        host: "native",
                        agent_name: "hs-r",
                        workspace_id: "w",
                        pane_id: "p",
                    },
                    purpose: None,
                },
            )?;
            registry::set_progress(c, "hs-r", streak, None)
        })
        .unwrap();
        db
    }

    #[test]
    fn the_same_instruction_twice_with_nothing_new_in_between_is_refused() {
        let db = session(1);
        refuse_repeated_instruction(&db, "hs-r", "Continue with the tests").unwrap();
        note_instruction(&db, "hs-r", "Continue with the tests");
        let err = refuse_repeated_instruction(&db, "hs-r", "continue with the tests!")
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("already sent") && err.contains("Needs you:"),
            "{err}"
        );
        refuse_repeated_instruction(&db, "hs-r", "Fix the failing login test next").unwrap();
    }

    #[test]
    fn the_same_instruction_is_fine_when_the_last_turn_made_progress() {
        let db = session(0);
        note_instruction(&db, "hs-r", "Run the tests again");
        refuse_repeated_instruction(&db, "hs-r", "Run the tests again").unwrap();
    }

    #[test]
    fn a_short_goal_is_never_matched() {
        let goal = "Add rate limiting to the login endpoint";
        assert!(!repeats(goal, goal));
    }

    #[test]
    fn case_and_punctuation_do_not_hide_a_repeat() {
        assert!(repeats(&BRIEF.to_uppercase().replace(',', " "), BRIEF));
    }
}
