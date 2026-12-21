//! What the catalogue's tools cost the model: a cap on how long a description may be, and a
//! report of the bytes the phone's eager set sends on every request.
//!
//! A description rides in every schema the model is sent, so a long one is paid for on each turn
//! it is loaded. The cap is 700 bytes. A tool that was already longer when the cap was set is
//! listed in `LONG_ON_PURPOSE` with a ceiling, which can only go down: grow past it and the test
//! fails, shrink under the cap and the test asks for the row to be deleted. A new tool never
//! joins the list without a reason a reviewer accepts; cut the description first.

use std::path::Path;
use std::sync::Arc;

use hq_core::config::{HqConfig, RemoteMcpServer, SelfUpdateConfig};
use hq_core::self_management::Provenance;
use hq_db::Database;
use hq_tool_api::traits::{self, Trait};
use hq_tool_catalogue::{ChatTurn, FileState, ToolServices, build_tools};
use hq_tools_coding::file_edit::{FileHistory, FileStateCache};
use hq_vault::VaultClient;

const DESCRIPTION_CAP: usize = 700;

/// Tools whose description was over the cap when it was set, with the most bytes each may keep.
const LONG_ON_PURPOSE: &[(&str, usize)] = &[
    ("browser", 2250),
    ("command_request", 750),
    ("charter", 1250),
    ("desktop_mod", 950),
    ("e2e", 1600),
    ("github_read", 750),
    ("harness_session_events", 750),
    ("harness_session_send", 850),
    ("harness_session_spawn", 1450),
    ("helper_setup", 850),
    ("inbox_clear", 750),
    ("hq_ask", 750),
    ("host_overview", 1300),
    ("host_run", 2050),
    ("host_update", 950),
    ("job_card", 1050),
    ("model_switch", 900),
    ("my_tool", 750),
    ("office_create", 1300),
    ("office_edit", 2900),
    ("office_export", 850),
    ("office_open", 900),
    ("office_part", 1150),
    ("pr_merge", 900),
    ("pr_watch", 850),
    ("remind_create", 900),
    ("routine", 800),
    ("sandbox_request", 950),
    ("vault_export", 900),
];

fn config(vault: &Path) -> HqConfig {
    HqConfig {
        vault_path: vault.to_path_buf(),
        self_update: SelfUpdateConfig {
            enabled: true,
            ..SelfUpdateConfig::default()
        },
        topics: hq_core::config::TopicsConfig {
            enabled: true,
            ..Default::default()
        },
        remote_mcp: vec![RemoteMcpServer {
            name: "example".into(),
            url: "https://mcp.example.com/mcp".into(),
            api_key: None,
            live_user_turn_only: true,
        }],
        ..HqConfig::default()
    }
}

/// Every tool either surface builds, as (name, description bytes, schema bytes), once each.
fn every_tool() -> Vec<(String, usize, usize)> {
    let dir = tempfile::TempDir::new().unwrap();
    let config = config(dir.path());
    let mcp = ToolServices::mcp(
        Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap()),
        Arc::new(Database::open_memory().unwrap()),
        dir.path().join("skills"),
        dir.path().join("Agents"),
        Some(&config),
    );
    let chat = ToolServices::chat(
        dir.path(),
        Some(Arc::new(Database::open_memory().unwrap())),
        &config,
        ChatTurn {
            identity: None,
            provenance: Provenance::OwnerTyped,
            allowed: Vec::new(),
        },
        "session-1",
        FileState {
            cache: FileStateCache::default(),
            history: FileHistory::default(),
        },
    );
    let mut seen = std::collections::BTreeMap::new();
    for services in [&mcp, &chat] {
        for t in build_tools(services) {
            seen.entry(t.name().to_string())
                .or_insert((t.description().len(), t.parameters().to_string().len()));
        }
    }
    seen.into_iter().map(|(n, (d, s))| (n, d, s)).collect()
}

#[test]
fn a_description_stays_under_the_cap_unless_its_row_says_why() {
    let tools = every_tool();
    let mut problems = Vec::new();
    for (name, desc, _) in &tools {
        match LONG_ON_PURPOSE.iter().find(|(n, _)| n == name) {
            None if *desc > DESCRIPTION_CAP => problems.push(format!(
                "{name}: description is {desc} bytes, over the {DESCRIPTION_CAP} cap. Shorten it \
                 (what it does, then the one thing a model gets wrong); long guidance belongs in \
                 a usage note or the skill"
            )),
            Some((_, ceiling)) if *desc > *ceiling => problems.push(format!(
                "{name}: description grew to {desc} bytes, past its ceiling of {ceiling}"
            )),
            Some(_) if *desc <= DESCRIPTION_CAP => problems.push(format!(
                "{name}: description is now {desc} bytes, under the cap. Delete its row in \
                 LONG_ON_PURPOSE"
            )),
            _ => {}
        }
    }
    for (name, _) in LONG_ON_PURPOSE {
        // The office tools exist only with the suite feature, so their rows may have no tool.
        if !name.starts_with("office_") && !tools.iter().any(|(n, _, _)| n == name) {
            problems.push(format!(
                "{name}: in LONG_ON_PURPOSE but no tool has that name"
            ));
        }
    }
    assert!(problems.is_empty(), "\n{}", problems.join("\n"));
}

/// The phone's eager set is the tools whose schema is sent on every request. This lists what each
/// costs, biggest first, and writes the table to the job summary in CI. The total is held by the
/// phone budget in hq-agent (`phone_budget`); this is how a reviewer sees where it went.
#[test]
fn the_eager_set_is_reported_in_bytes() {
    let tools = every_tool();
    let mut eager: Vec<(&str, usize)> = traits::names(Trait::EagerPhone)
        .iter()
        .filter_map(|n| {
            tools
                .iter()
                .find(|(name, _, _)| name == n)
                .map(|(name, d, s)| (name.as_str(), d + s))
        })
        .collect();
    assert!(!eager.is_empty(), "no tool is marked eager on the phone");
    eager.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    let total: usize = eager.iter().map(|(_, b)| b).sum();
    let mut table = format!(
        "### Phone eager tools\n\n{} tools, {total} bytes of description and schema\n\n| tool | bytes |\n|---|---|\n",
        eager.len()
    );
    for (name, bytes) in &eager {
        table.push_str(&format!("| {name} | {bytes} |\n"));
    }
    println!("{table}");
    if let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(path) {
            let _ = writeln!(f, "{table}");
        }
    }
}
