//! A short "plan it first" note for asks with more than one step, decided on the device.
//!
//! A quick ask gets nothing and stays quick. A bigger one gets a few lines in the per-turn
//! context note (the one just before the message), never in the system prompt, so the cached
//! prefix is untouched and no other turn pays for it. The plan is the model's own: nothing here
//! asks the owner to approve it.
//!
//! The only input is the message: no history, usage or model call. English only, like the rest of
//! HQ's wording rules.

/// Phrases that mark open-ended work on their own.
const OPEN_PHRASES: &[&str] = &[
    "investigate",
    "research",
    "look into",
    "read into",
    "read up on",
    "figure out",
    "find out",
    "find a way",
    "come up with",
    "how possible",
    "feasibility",
    "roadmap",
    "help me plan",
    "plan out",
    "plan for",
    "put together",
    "set up",
    "audit",
    "evals",
    "evaluate",
    "continue the work",
    "continue where",
    "pick up where",
    "pickup where",
    "left off",
    "end to end",
    "in parallel",
    "close on",
    "close out",
    "close off",
    "across all",
    "on all my",
    "brainstorm",
    "what would it take",
    "two things",
    "three things",
    "four things",
    "a few things",
];

/// Verbs that start a piece of work. One alone is a single step ("fix the typo"); two of them, or
/// one over a wide or long ask, is a task with parts.
const WORK_VERBS: &[&str] = &[
    "add",
    "analyse",
    "analyze",
    "build",
    "check",
    "clean",
    "collect",
    "compare",
    "create",
    "deploy",
    "design",
    "draft",
    "finish",
    "fix",
    "gather",
    "implement",
    "improve",
    "install",
    "make",
    "migrate",
    "move",
    "organise",
    "organize",
    "prepare",
    "publish",
    "reconcile",
    "review",
    "send",
    "ship",
    "summarise",
    "summarize",
    "test",
    "tidy",
    "update",
    "verify",
    "write",
];

/// Words that say an ask has more than one part or place.
const BREADTH: &[&str] = &["then", "also", "across", "every", "each"];

/// Shorter than this is a command or an answer, whatever words it holds.
const MIN_WORDS: usize = 5;

/// A work verb in a message at least this long is a brief, not a command.
const LONG_WORDS: usize = 35;

/// The message without what HQ added to it: the quoted message a reply answers, quoted lines and
/// the attachment block.
fn owner_words(message: &str) -> String {
    let mut text = message;
    if let Some(rest) = text.strip_prefix("[Replying to: \"")
        && let Some((_, after)) = rest.split_once("\"]\n")
    {
        text = after;
    }
    if let Some(start) = text.find(crate::fold::ATTACHMENTS_OPEN) {
        text = &text[..start];
    }
    text.lines()
        .filter(|line| !line.trim_start().starts_with('>'))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Lines that are items of a list ("- x", "* x", "2. x", "2) x").
fn list_items(text: &str) -> usize {
    text.lines()
        .map(str::trim_start)
        .filter(|line| {
            let numbered = line.trim_start_matches(|c: char| c.is_ascii_digit());
            line.starts_with("- ")
                || line.starts_with("* ")
                || (numbered.len() < line.len()
                    && (numbered.starts_with(". ") || numbered.starts_with(") ")))
        })
        .count()
}

/// Whether this message asks for work with more than one step.
pub(crate) fn is_big_ask(message: &str) -> bool {
    let text = owner_words(message);
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    // A reminder or a note to keep is one step however much it says to do later.
    if words.len() < MIN_WORDS || words.starts_with(&["remind", "me"]) {
        return false;
    }
    if list_items(&text) >= 2 {
        return true;
    }
    let spaced = format!(" {} ", words.join(" "));
    if OPEN_PHRASES
        .iter()
        .any(|p| spaced.contains(&format!(" {p} ")))
    {
        return true;
    }
    // Each verb counts once: "test the test build" is one step.
    let verbs = WORK_VERBS.iter().filter(|v| words.contains(v)).count();
    let broad = words.iter().any(|w| BREADTH.contains(w));
    verbs >= 2 || (verbs == 1 && (broad || words.len() >= LONG_WORDS))
}

/// Said when the session can run parts of an ask as work streams of their own.
const SPLIT_LINE: &str = "- Parts that each take several steps and don't need each other's results: start them \
side by side with `split_work` and keep one yourself; give `then` if their results must be put together. Looking \
things up only: `spawn_subagents`. Code on a computer: `harness_session_spawn`.\n";

/// The note for a big ask, or `None` for a quick one. `has` says whether this session can call a
/// tool, so the note never names a route the session lacks.
pub(crate) fn plan_note(message: &str, has: impl Fn(&str) -> bool) -> Option<String> {
    if !is_big_ask(message) {
        return None;
    }
    let split = has("split_work");
    let mut routes = vec!["do it now"];
    // With `split_work` the line below says which of the others is for what.
    if !split && has("spawn_subagents") {
        routes.push("`spawn_subagents` to read several things side by side");
    }
    if !split && has("harness_session_spawn") {
        routes.push("`harness_session_spawn` for long work on a computer");
    }
    routes.push("a document or drawing when seeing beats reading");
    let side_by_side = if split { SPLIT_LINE } else { "" };
    Some(format!(
        "This ask has more than one step. Before the first call, settle your own plan (no card, \
         nothing for the owner to approve):\n\
         - The result wanted, which may be more than the step named. If the named way fails, reach \
         the same result another way.\n\
         - The parts, and which wait on something (access, a sign-in, an answer). A waiting part \
         never stops the others.\n\
         - A route for each: {}. Take the one that really settles it, not the first that comes to \
         mind.\n\
         {side_by_side}\
         Then start in this reply, and end by saying what is done and what still waits.",
        routes.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_with_more_than_one_step_are_big() {
        for ask in [
            "Can you look into why the seed orders keep arriving late?",
            "Let's pick up where the choir newsletter stopped last week",
            "Sam says the new menu is printed, so continue the work on the orders page",
            "Compare three phone plans and then make me a sheet of them",
            "Update the price list and send it to the printer",
            "Fix the broken links across the whole allotment club site",
            "For Saturday:\n1. the header photo\n2. a contact page\n3. opening hours",
            "Could you help me plan the move to the new stall next month?",
            "I need two things by Friday, the rota and a note for the landlord",
            "Verify the member list and reconcile it with the fees paid",
        ] {
            assert!(is_big_ask(ask), "{ask}");
        }
    }

    #[test]
    fn quick_asks_are_left_alone() {
        for ask in [
            "Turn the volume down please",
            "Yes go on",
            "Thanks, that looks really good to me",
            "What time is my call with the supplier tomorrow?",
            "Remind me to set up the stall and then send the list on Friday",
            "Can you fix that typo?",
            "How did the meeting with Sam go?",
            "Could you test the speaker and test it once more?",
            "Charge the tablet when you get a moment",
            "",
        ] {
            assert!(!is_big_ask(ask), "{ask}");
        }
    }

    #[test]
    fn only_the_owners_words_are_read() {
        let quoted = "[Replying to: \"I can research and build it, then send it\"]\nyes please do";
        assert!(!is_big_ask(quoted));
        assert!(!is_big_ask(
            "> investigate the outage and then fix it\nnot this one"
        ));
        let attached = format!(
            "here it is for you\n{}[{{\"name\":\"research and audit plan.pdf\"}}]",
            crate::fold::ATTACHMENTS_OPEN
        );
        assert!(!is_big_ask(&attached));
    }

    #[test]
    fn the_note_names_only_routes_the_session_has() {
        let ask = "Research which seed supplier would suit the allotment";
        let all = plan_note(ask, |_| true).unwrap();
        let none = plan_note(ask, |_| false).unwrap();
        assert!(!none.contains('`'), "{none}");
        assert!(all.contains("`split_work`"), "{all}");
        assert_eq!(all.matches("spawn_subagents").count(), 1, "{all}");
        let unsplit = plan_note(ask, |t| t != "split_work").unwrap();
        assert!(!unsplit.contains("split_work"), "{unsplit}");
        assert!(unsplit.contains("spawn_subagents") && unsplit.contains("harness_session_spawn"));
        assert!(plan_note("Yes go on", |_| true).is_none());
        // It is read on every big ask, so it stays short.
        assert!(all.len() < 1000, "{} bytes", all.len());
    }
}
