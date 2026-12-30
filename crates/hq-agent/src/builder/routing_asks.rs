//! Plain asks, and the tool each one should reach on a phone chat.
//!
//! A small model does what the suggestion line says, so this holds both halves: the tool that does
//! the job is loaded or named, and nothing is named that does not do it. Every ask is invented.
//! When an ask a person would type misses its tool, add it here and give the tool the word in
//! `hq_tool_api::ask_words`.

#[cfg(feature = "suite")]
use super::tests::build_session_for;
#[cfg(feature = "suite")]
use super::*;

#[cfg_attr(not(feature = "suite"), allow(dead_code))]
/// The ask, the tools that do it (one of them must be loaded or named) and others that may be
/// named without harm. No tools at all means plain talk: nothing may be named.
type Ask = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
);

const HELPERS: &[&str] = &["harness_session_spawn", "spawn_subagents", "helper_setup"];
const SCREEN: &[&str] = &[
    "computer_screen",
    "phone_adb",
    "host_file",
    "host_list",
    "e2e",
];

const ASKS: &[Ask] = &[
    // Reminders, tasks and memory: all loaded already.
    (
        "remind me to pay the rent on Friday at 9am",
        &["remind_create"],
        &[],
    ),
    (
        "set an alarm to call the vet tomorrow",
        &["remind_create"],
        &[],
    ),
    ("what are my open tasks", &["task_list"], &[]),
    ("mark the rent task done", &["task_update"], &[]),
    ("put buy seedlings on my todo list", &["task_create"], &[]),
    (
        "what did we say about the Kampala trip last week",
        &["session_search"],
        &[],
    ),
    ("save this as a note", &["vault_write_note"], &[]),
    (
        "find my note about school fees",
        &["vault_search", "find"],
        &[],
    ),
    (
        "how much have I spent on transport this month",
        &["vault_search", "find"],
        &[],
    ),
    (
        "record 20000 shillings spent on airtime",
        &["vault_append_note", "vault_write_note"],
        &[],
    ),
    ("who owes me money", &["vault_search", "find"], &[]),
    // The web.
    ("what's the weather in Kampala today", &["web_search"], &[]),
    (
        "look up the price of a solar panel in Uganda",
        &["web_search"],
        &[],
    ),
    (
        "read this page https://example.com/article",
        &["web_fetch"],
        &[],
    ),
    // Mail and calendar.
    ("what's on my calendar tomorrow", &["google"], &[]),
    (
        "add a meeting with Sarah on Thursday at 3pm",
        &["google"],
        &[],
    ),
    ("any new emails from the bank?", &["google"], &[]),
    ("reply to John's email and say yes", &["google"], &[]),
    ("connect my Google Drive", &["google"], &[]),
    // Documents and pictures.
    ("make me a budget spreadsheet", &["office_create"], &[]),
    (
        "write a proposal for the dairy project as a Word document",
        &["office_create"],
        &["office_export"],
    ),
    (
        "make a pitch deck about the dairy project",
        &["office_create"],
        &[],
    ),
    (
        "turn that note into a PDF",
        &["office_export", "vault_export_pdf", "vault_export"],
        &[],
    ),
    (
        "save the pump proposal to my Google Drive",
        &["drive_save"],
        &["google", "office_create"],
    ),
    (
        "put that document in my drive",
        &["drive_save"],
        &["google", "office_create"],
    ),
    (
        "send me that file",
        &["file_deliver"],
        &["host_file", "office_export"],
    ),
    ("fill in this PDF form", &["pdf_form"], &["pdf_sign"]),
    (
        "this pdf is too big, make it smaller",
        &["office_file"],
        &[],
    ),
    (
        "what's in the picture I just sent",
        &["look_at_image"],
        &["ocr_extract_text", "office_open"],
    ),
    (
        "draw a flowchart of how orders move",
        &["canvas"],
        &["canvas_look"],
    ),
    (
        "design a poster for the church event",
        &["canvas"],
        &["canvas_look"],
    ),
    // Devices and computers.
    (
        "send the text on my clipboard to the laptop",
        &["send_to_devices"],
        &["host_send"],
    ),
    (
        "open YouTube on my phone",
        &["computer_screen", "phone_adb"],
        &[],
    ),
    (
        "take a screenshot of my laptop",
        &["computer_screen"],
        SCREEN,
    ),
    (
        "is my laptop online",
        &["host_list"],
        &["host_check", "host_overview"],
    ),
    ("free up disk space on my computer", &["host_clean"], &[]),
    (
        "add my other laptop to the kibiina circle",
        &["kibiina_circle"],
        &[],
    ),
    ("restart the HQ service on the server", &["host_fix"], &[]),
    // Code and helpers.
    ("run the tests on my shop repo", HELPERS, &["host_run"]),
    (
        "fix the bug in the login page of my website",
        HELPERS,
        &["github_clone", "github_write", "e2e"],
    ),
    (
        "merge my pull request",
        &["pr_merge"],
        &["harness_session_request_merge"],
    ),
    (
        "did the CI pass on my last pull request",
        &["github_read", "pr_merge", "pr_watch"],
        &[],
    ),
    (
        "clone the kibiina repo and tell me how sync works",
        &["github_clone"],
        HELPERS,
    ),
    (
        "use a few helpers to research these three suppliers",
        HELPERS,
        &[],
    ),
    (
        "check on the helper I started earlier",
        &["harness_session_list", "harness_session_status"],
        &[],
    ),
    (
        "stop all the helpers",
        &["harness_session_stop", "host_lockdown"],
        &["helper_handover"],
    ),
    (
        "test the checkout page of my site",
        &["e2e"],
        &["app_test", "device_run", "browser"],
    ),
    (
        "open the browser and book a bus ticket",
        &["browser"],
        &["e2e"],
    ),
    // Keys, settings and HQ itself.
    (
        "save my API key for Stripe",
        &["lockbox"],
        &["chat_scrub_secret", "lockbox_from_file"],
    ),
    (
        "change your model to something cheaper",
        &["model_switch"],
        &["copilot_models"],
    ),
    ("how much of my budget is left", &["allowance"], &[]),
    (
        "turn off notifications at night",
        &["settings_show", "config_edit"],
        &[],
    ),
    ("clear the needs you list", &["inbox_clear"], &[]),
    ("show me the settings", &["settings_show"], &[]),
    (
        "make a new project for the farm",
        &["initiative_create", "space_create"],
        &[],
    ),
    ("file this under the school topic", &["topic_manage"], &[]),
    (
        "every morning at 7 send me a summary of my tasks",
        &["routine"],
        &[],
    ),
    (
        "remember that my supplier prefers Mondays",
        &["vault_person_record_fact"],
        &[],
    ),
    // Plain talk.
    ("thanks, that's great", &[], &[]),
    ("how are you today", &[], &[]),
    ("explain how photosynthesis works", &[], &[]),
    ("write me a short poem about the sea", &[], &[]),
    ("translate this letter into Luganda", &[], &[]),
    ("what's 15% of 24000", &[], &[]),
    ("I had a long day", &[], &[]),
    ("can you say that again more simply", &[], &[]),
];

#[cfg(feature = "suite")]
#[tokio::test]
async fn plain_asks_reach_their_tool_and_name_no_other() {
    let session = build_session_for(SessionProfile::Standard, true, |c| {
        c.profile = hq_core::config::Profile::Mobile;
    })
    .await;
    let mut deferred = session.deferred_tool_catalog().await;
    let loaded = session.loaded_tool_catalog().await;
    // The measurement session has no database, so the tools that need one are added by name, with
    // the hint each carries.
    let db = std::sync::Arc::new(hq_db::Database::open_memory().unwrap());
    let needs_db: [Box<dyn hq_tool_api::registry::HqTool>; 2] = [
        Box::new(hq_tools::pr_merge::PrMergeTool::new(db.clone())),
        Box::new(hq_tools::pr_watch::PrWatchTool::new(db)),
    ];
    for tool in needs_db {
        if !deferred.iter().any(|(n, _)| n == tool.name()) {
            deferred.push((tool.name().to_string(), tool.effective_hint().into_owned()));
        }
    }
    let here = |name: &str| {
        deferred.iter().any(|(n, _)| n == name) || loaded.iter().any(|(n, _)| n == name)
    };

    let mut missed = Vec::new();
    let mut noisy = Vec::new();
    for (ask, wanted, also) in ASKS {
        // A tool this build does not register cannot be judged.
        if !wanted.is_empty() && !wanted.iter().any(|t| here(t)) {
            continue;
        }
        let named = crate::tool_hint::likely_tools(ask, &deferred, &loaded);
        let reached = wanted.is_empty()
            || wanted
                .iter()
                .any(|t| loaded.iter().any(|(n, _)| n == t) || named.iter().any(|n| n == t));
        if !reached {
            missed.push(format!("{ask:?} names {named:?}, wanted one of {wanted:?}"));
        }
        let extra: Vec<&String> = named
            .iter()
            .filter(|n| !wanted.contains(&n.as_str()) && !also.contains(&n.as_str()))
            .collect();
        if !extra.is_empty() {
            noisy.push(format!("{ask:?} also names {extra:?}"));
        }
    }
    assert!(
        missed.is_empty() && noisy.is_empty(),
        "missed:\n{}\nnamed for no reason:\n{}",
        missed.join("\n"),
        noisy.join("\n")
    );
}
