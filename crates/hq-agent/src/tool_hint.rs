//! A per-turn "tools you may want" line, worked out on the device.
//!
//! When a message looks like it needs a tool that is not loaded yet, one short line names it, so
//! the model asks `tool_search` for it instead of guessing or doing the job by hand. The ranking
//! is the shared offline scorer in `hq_tool_api::tool_rank`: no model, no network.
//!
//! A tool is named only when it fits the message better than anything already loaded, and by more
//! than one passing word. A weaker suggestion costs more than none: a small model follows it.
//!
//! Inputs are the person's message and the two tool catalogues (loaded and not), nothing else. It
//! reads no history, no usage and no adoption data, so what the model sees can never depend on
//! what the person has or has not used. The line is added to the per-turn context note (the one
//! that goes just before the message), never to the system prompt or the tool list, so the cached
//! prefix is not touched.

use hq_tool_api::tool_rank::{RankDoc, fits_plainly, rank_scored};

/// Most tools named in one line.
pub const MAX_HINTED: usize = 3;

/// Weakest top score that earns a line at all. A word found in the name or hint of a tool few
/// others mention clears it; a common word that only some hint happens to contain does not.
const MIN_TOP_SCORE: f32 = 5.0;

/// A further tool is named only if it scores at least this share of the best one.
const RELATIVE_FLOOR: f32 = 0.8;

/// How much better than the best loaded tool a deferred one must fit to be named.
const OVER_LOADED: f32 = 1.2;

/// Only the start of a long message is read. A pasted document would otherwise match whatever
/// tool shares a few words with it.
const MESSAGE_CHARS: usize = 400;

/// Verbs that say little about which tool is wanted ("write me a poem" is not a note-writing
/// request). They are left out of the message before it is ranked for a hint. An explicit
/// `tool_search` still matches them, since someone typing "write note" there means it.
const GENERIC_WORDS: &[&str] = &[
    "write", "create", "show", "list", "give", "tell", "find", "add", "new", "open", "read",
    "check", "look", "please", "thanks", "thank", "say", "like", "just", "some", "about",
    "tonight", "today", "tomorrow", "week", "month", "year", "short", "long", "big", "small",
    "did", "last", "next", "also", "them", "their", "our", "work", "works", "explain", "more",
    "simply", "again", "put", "done", "load",
];

/// The message with its generic words removed.
fn meaningful_words(message: &str) -> String {
    message
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !GENERIC_WORDS.contains(w))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
thread_local! {
    /// How many times this thread has ranked a message, so a test can see that one message is
    /// ranked once.
    pub(crate) static RANKINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The deferred tools worth naming for `message`, best first, at most [`MAX_HINTED`]. Empty when
/// nothing clearly fits, which is most turns. `loaded` is the tools the model already has: they
/// are never named, and a deferred one that fits no better than the best of them is left out.
pub fn likely_tools(
    message: &str,
    deferred: &[(String, String)],
    loaded: &[(String, String)],
) -> Vec<String> {
    if deferred.is_empty() {
        return Vec::new();
    }
    #[cfg(test)]
    RANKINGS.set(RANKINGS.get() + 1);
    let text = meaningful_words(&message.chars().take(MESSAGE_CHARS).collect::<String>());
    let docs: Vec<RankDoc<'_>> = deferred
        .iter()
        .chain(loaded)
        .map(|(name, hint)| RankDoc {
            name,
            hint,
            description: "",
            keywords: &[],
        })
        .collect();
    let scored = rank_scored(&docs, &text, docs.len());
    let best = |loaded: bool| {
        scored
            .iter()
            .find(|(i, _)| (*i >= deferred.len()) == loaded)
            .map_or(0.0, |&(_, score)| score)
    };
    let (top, best_loaded) = (best(false), best(true));
    if top < MIN_TOP_SCORE {
        return Vec::new();
    }
    scored
        .into_iter()
        .filter(|&(i, score)| {
            i < deferred.len()
                && score >= top * RELATIVE_FLOOR
                && score > best_loaded * OVER_LOADED
                && fits_plainly(&docs[i], &text)
        })
        .take(MAX_HINTED)
        .map(|(i, _)| deferred[i].0.clone())
        .collect()
}

/// The lines for the turn context, from the names [`likely_tools`] returned, or `None` when there
/// are none. `ready` is what the model needs to run the first name straight away. That name is
/// then left out of the "search to load" line, so no tool is told both ways.
pub(crate) fn hint_lines(names: &[String], ready: Option<&str>) -> Option<String> {
    let to_search = &names[usize::from(ready.is_some()).min(names.len())..];
    let search = (!to_search.is_empty()).then(|| {
        let lead = match ready {
            Some(_) => "Others that may fit",
            None => "Tools that may fit this message",
        };
        format!(
            "{lead} (not loaded yet; call tool_search to load): {}",
            to_search.join(", ")
        )
    });
    match (ready, search) {
        (Some(ready), Some(search)) => Some(format!("{ready}\n{search}")),
        (Some(ready), None) => Some(ready.to_string()),
        (None, search) => search,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> Vec<(String, String)> {
        [
            ("office_create", "Make a spreadsheet, document or dashboard"),
            ("office_export", "Export an office file as PDF or Word"),
            ("task_create", "Add a task or reminder"),
            ("task_list", "List your tasks"),
            ("calendar_event_create", "Add an event to the calendar"),
            ("calendar_list", "Show what is on the calendar"),
            ("web_fetch", "Fetch a web page"),
            ("web_search", "Search the web"),
            ("vault_search", "Search notes in the vault"),
            ("vault_write_note", "Save a note to the vault"),
            ("image_generate", "Make an image from a description"),
            ("email_send", "Send an email"),
            ("email_search", "Search your email"),
            ("convert_document", "Convert a document between formats"),
            ("shrink_document", "Make a document smaller"),
            ("harness_session", "Run a coding agent session"),
            ("github_pr", "Open or read a pull request"),
            ("people_find", "Look up a person in your contacts"),
            ("project_status", "Show the status of a project"),
            ("share_file", "Share a file with someone by link"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect()
    }

    fn names(message: &str) -> Vec<String> {
        likely_tools(message, &catalog(), &[])
    }

    #[test]
    fn a_message_that_needs_a_tool_names_it_first() {
        assert_eq!(
            names("make me a spreadsheet of this month's expenses")[0],
            "office_create"
        );
        assert_eq!(names("remind me to call mum tomorrow")[0], "task_create");
        assert_eq!(
            names("send an email to the supplier about the invoice")[0],
            "email_send"
        );
        assert_eq!(
            names("what is on my calendar this week")[0],
            "calendar_event_create"
        );
        assert_eq!(names("share the report with Anna")[0], "share_file");
        assert_eq!(names("give me a picture of a sunset")[0], "image_generate");
        assert_eq!(
            names("make this document smaller so I can email it")[0],
            "shrink_document"
        );
    }

    #[test]
    fn ordinary_talk_names_nothing() {
        for message in [
            "thanks!",
            "how are you today",
            "can you explain how photosynthesis works",
            "write me a short poem about the sea",
            "summarise what we discussed earlier",
            "tell me a joke",
            "what's 15% of 2400",
            "help me write a cover letter",
            "",
        ] {
            assert!(names(message).is_empty(), "{message}: {:?}", names(message));
        }
    }

    #[test]
    fn at_most_three_are_named_and_a_weak_second_is_left_out() {
        assert!(names("convert this pdf to word").len() <= MAX_HINTED);
        let got = names("what is the status of the website project");
        assert_eq!(got, ["project_status"], "web_fetch only shares a word");
    }

    #[test]
    fn a_long_pasted_text_is_read_only_at_its_start() {
        let filler = "lorem ipsum dolor sit amet ".repeat(40);
        let message = format!("{filler} please send an email now");
        assert!(names(&message).is_empty(), "the request is past the cut");
    }

    #[test]
    fn the_line_is_built_from_the_message_and_the_catalogue_alone() {
        let line = hint_lines(&names("remind me to call mum tomorrow"), None).unwrap();
        assert!(line.contains("tool_search"), "{line}");
        assert!(line.ends_with("task_create"), "{line}");
        assert_eq!(hint_lines(&names("thanks!"), None), None);
        assert_eq!(
            likely_tools("send an email", &[], &[]),
            Vec::<String>::new(),
            "nothing deferred, nothing to hint"
        );
        // Same inputs, same names: nothing else is read.
        assert_eq!(
            names("send an email to Anna"),
            names("send an email to Anna")
        );
    }

    #[test]
    fn a_ready_tool_is_never_also_listed_as_one_to_search_for() {
        let named = |list: &[&str]| list.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        let ready = "No search needed for `email_send`.";

        assert_eq!(hint_lines(&[], None), None);
        assert_eq!(
            hint_lines(&named(&["email_send"]), Some(ready)).as_deref(),
            Some(ready),
            "one ready tool: no line that says to search"
        );
        assert_eq!(
            hint_lines(
                &named(&["email_send", "email_search", "share_file"]),
                Some(ready)
            )
            .unwrap(),
            format!(
                "{ready}\nOthers that may fit (not loaded yet; call tool_search to load): \
                 email_search, share_file"
            )
        );
        assert_eq!(
            hint_lines(&named(&["email_send", "share_file"]), None).unwrap(),
            "Tools that may fit this message (not loaded yet; call tool_search to load): \
             email_send, share_file"
        );
    }

    #[test]
    fn turning_on_task_housekeeping_points_at_the_settings_tool() {
        use hq_tool_api::registry::HqTool;
        let settings = hq_tools::task_lifecycle_settings::TaskLifecycleSetTool;
        let mut deferred = catalog();
        deferred.push(("task_stale".into(), "Tasks that look abandoned".into()));
        deferred.push((
            settings.name().to_string(),
            settings.effective_hint().into_owned(),
        ));
        for message in [
            "Could you turn on task housekeeping?",
            "turn on task housekeeping",
        ] {
            let tools = likely_tools(message, &deferred, &[]);
            assert!(
                tools.iter().any(|t| t == "task_lifecycle_set"),
                "{message}: {tools:?}"
            );
        }
    }

    #[test]
    fn asking_to_watch_or_recheck_ci_points_at_the_watch_not_a_polling_loop() {
        use hq_tool_api::registry::HqTool;
        let db = std::sync::Arc::new(hq_db::Database::open_memory().unwrap());
        let watch = hq_tools::pr_watch::PrWatchTool::new(db.clone());
        let merge = hq_tools::pr_merge::PrMergeTool::new(db);
        let mut deferred = catalog();
        for tool in [&watch as &dyn HqTool, &merge as &dyn HqTool] {
            deferred.push((tool.name().to_string(), tool.effective_hint().into_owned()));
        }
        for message in [
            "Watch CI and ping me when green",
            "Check CI again in a few minutes",
            "watch the CI on #1187 and tell me when it is green",
        ] {
            let tools = likely_tools(message, &deferred, &[]);
            assert_eq!(
                tools.first().map(String::as_str),
                Some("pr_watch"),
                "{message}: {tools:?}"
            );
        }
    }
}
