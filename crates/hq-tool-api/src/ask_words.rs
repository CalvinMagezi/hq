//! What people call a tool's job, for ranking only.
//!
//! A search hint is written to be read and costs bytes on every request. These words are never
//! sent to a model: the offline ranker ([`crate::tool_rank`]) reads them beside the name, so
//! "reply to John's email" finds `google` and "there is a bug in my website" finds the helper
//! tool without a longer prompt. Add a word here when an ask a person would really type does not
//! reach its tool, and add that ask to `hq-agent`'s `builder/routing_asks.rs`.
//!
//! Keep a word to tools that do the job. A word shared by many tools says nothing, and one that
//! belongs to another tool's job pulls asks away from it.

/// Ranking words for `tool`, or none.
pub fn ask_words(tool: &str) -> &'static [&'static str] {
    WORDS
        .iter()
        .find(|(name, _)| *name == tool)
        .map_or(&[], |(_, words)| words)
}

const WORDS: &[(&str, &[&str])] = &[
    // Already loaded on a phone. Their words keep a weaker tool from being suggested instead.
    ("remind_create", &["remind me reminder alarm ping me at"]),
    ("task_list", &["my tasks todo open pending due"]),
    ("task_create", &["add task todo list"]),
    (
        "task_update",
        &["mark done finished complete task reschedule"],
    ),
    (
        "vault_search",
        &["my notes find note saved wrote spent owes paid money"],
    ),
    ("vault_write_note", &["save note write down keep this"]),
    (
        "vault_append_note",
        &["add to note record log entry spent paid shillings owes"],
    ),
    (
        "session_search",
        &["we said discussed talked earlier last time conversation history"],
    ),
    (
        "web_search",
        &["search online look up news weather latest rates research"],
    ),
    (
        "web_fetch",
        &["read page link url http https article address"],
    ),
    (
        "harness_session_list",
        &["helpers running helper started agents progress"],
    ),
    (
        "harness_session_status",
        &["helper progress how is it going"],
    ),
    ("load_skill", &["skill how to guide"]),
    // Deferred on a phone.
    (
        "google",
        &["email emails gmail mail inbox reply calendar meeting appointment drive contacts google"],
    ),
    (
        "harness_session_spawn",
        &[
            "helper helpers fleet research investigate coding fix bug code feature website repo tests build app",
        ],
    ),
    (
        "harness_session_stop",
        &["stop helper helpers kill cancel agent"],
    ),
    (
        "helper_setup",
        &["set up install sign in free coding helpers"],
    ),
    (
        "spawn_subagents",
        &["quick parallel lookup several places at once"],
    ),
    (
        "github_clone",
        &["repo repository codebase clone read code"],
    ),
    (
        "github_read",
        &["pull request issue ci checks commits github status"],
    ),
    (
        "github_write",
        &["open publish change github repo pull request"],
    ),
    (
        "computer_screen",
        &["screenshot screen click open app laptop mac computer phone youtube"],
    ),
    ("phone_adb", &["usb phone android setup"]),
    (
        "host_list",
        &["computer laptop mac server online connected reachable"],
    ),
    (
        "host_run",
        &["run command terminal shell laptop server tests"],
    ),
    (
        "host_fix",
        &["restart slow hot stuck hung server computer service"],
    ),
    ("host_clean", &["disk space full storage clean up"]),
    (
        "kibiina_circle",
        &["kibiina circle add computer device keeper recovery words"],
    ),
    ("device_state", &["battery disk memory usb attached"]),
    (
        "host_file",
        &["send file to laptop computer copy screenshot from laptop"],
    ),
    (
        "e2e",
        &["test checkout page website browser flow button slow speed"],
    ),
    (
        "browser",
        &["chrome tab signed in website book order log in account"],
    ),
    (
        "lockbox",
        &["api key password login credential secret save store"],
    ),
    (
        "send_to_devices",
        &["clipboard paste send text link to phone"],
    ),
    ("file_deliver", &["send me the file download attach"]),
    (
        "office_create",
        &[
            "spreadsheet sheet costs excel xlsx word docx document proposal report brief powerpoint pptx deck slides pitch presentation budget invoice",
        ],
    ),
    (
        "office_edit",
        &["update add row change cell paragraph sales stock sheet"],
    ),
    ("drive_save", &["save put document proposal doc into drive"]),
    ("office_export", &["pdf xlsx docx pptx export turn into"]),
    ("vault_export_pdf", &["pdf into"]),
    ("vault_export", &["pdf into"]),
    ("office_file", &["smaller shrink compress big pdf"]),
    (
        "canvas",
        &["draw diagram flowchart mockup poster logo wireframe design chart mind map"],
    ),
    (
        "look_at_image",
        &["picture photo image screenshot see what is in"],
    ),
    ("ocr_extract_text", &["read text from photo receipt scan"]),
    ("pdf_form", &["fill form pdf application"]),
    ("initiative_create", &["new project plan goal campaign"]),
    ("topic_manage", &["topic file under fold settle"]),
    (
        "routine",
        &["every morning daily weekly recurring schedule"],
    ),
    (
        "skill_manage",
        &["learn next time remember how to do skill create save procedure"],
    ),
    (
        "model_switch",
        &["model cheaper faster switch change ai brain"],
    ),
    (
        "allowance",
        &["budget credits quota allowance left usage limit"],
    ),
    (
        "inbox_clear",
        &["needs you attention inbox clear notifications stale"],
    ),
    (
        "settings_show",
        &["settings preferences notifications turn off on quiet"],
    ),
    (
        "watcher",
        &["watch notify when message arrives drops alert"],
    ),
    ("pr_watch", &["ci watch pull request green failed"]),
    ("pr_merge", &["merge pull request"]),
    (
        "vault_person_record_fact",
        &["remember person friend landlord prefers"],
    ),
];
