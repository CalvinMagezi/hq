use super::content::{MEMORY, PREFERENCES};
use anyhow::Result;
use hq_core::config::HqConfig;
use std::io::{self, BufRead, Write};
use std::process::Command;

/// Interactive onboarding walkthrough.
///
/// Goes through five steps of progressive feature activation.
/// Progress is tracked in `_system/ONBOARD.md` and can be resumed.
pub async fn run(config: &HqConfig, step: Option<u8>, reset: bool) -> Result<()> {
    let vault_path = &config.vault_path;
    let onboard_path = vault_path.join("_system/ONBOARD.md");

    // Ensure vault is scaffolded
    if !vault_path.join("_system/SOUL.md").exists() {
        println!("\n  HQ has no notes folder yet. Run `hq setup` first.\n");
        return Ok(());
    }

    // Reset if requested
    if reset {
        std::fs::write(&onboard_path, super::content::onboard_template())?;
        println!("\n  Onboarding progress reset. Run `hq onboard` to start fresh.\n");
        return Ok(());
    }

    // Load current progress
    let progress = load_progress(&onboard_path);

    println!();
    println!("  Agent-HQ Onboarding");
    println!("  ====================");
    println!();
    println!("  This walkthrough configures HQ's integrations step by step.");
    println!("  Skip any step with 's'. Your progress is saved automatically.");
    println!();

    // Determine starting step
    let start = match step {
        Some(s) if (1..=STEP_NAMES.len() as u8).contains(&s) => s,
        Some(s) => {
            println!(
                "  There is no step {s}. Steps go from 1 to {}.",
                STEP_NAMES.len()
            );
            return Ok(());
        }
        None => {
            // Find first non-done step
            progress
                .iter()
                .enumerate()
                .find(|(_, status)| *status != "done")
                .map(|(i, _)| (i + 1) as u8)
                .unwrap_or(1)
        }
    };

    if start > 1 {
        println!("  Resuming from step {start}.");
        println!();
    }

    let mut updated_progress = progress.clone();

    for step_num in start..=STEP_NAMES.len() as u8 {
        let result = match step_num {
            1 => step_api_keys(config).await,
            2 => step_google_workspace().await,
            3 => step_mcp_server(config).await,
            4 => step_relay_setup(config).await,
            5 => step_personalization(vault_path).await,
            _ => unreachable!(),
        };

        match result {
            Ok(StepResult::Done) => {
                updated_progress[(step_num - 1) as usize] = "done".to_string();
                save_progress(&onboard_path, &updated_progress)?;
            }
            Ok(StepResult::Skipped) => {
                updated_progress[(step_num - 1) as usize] = "skipped".to_string();
                save_progress(&onboard_path, &updated_progress)?;
            }
            Ok(StepResult::Quit) => {
                save_progress(&onboard_path, &updated_progress)?;
                println!("\n  Progress saved. Run `hq onboard` to continue later.\n");
                return Ok(());
            }
            Err(e) => {
                println!("    Error: {e}");
                println!("    Continuing to next step...");
                println!();
            }
        }
    }

    // Final summary
    println!();
    println!("  ====================");
    println!("  Onboarding Complete!");
    println!("  ====================");
    println!();

    let done_count = updated_progress.iter().filter(|s| *s == "done").count();
    let skipped_count = updated_progress.iter().filter(|s| *s == "skipped").count();
    println!("  {done_count} steps completed, {skipped_count} skipped.");
    if skipped_count > 0 {
        println!("  Run `hq onboard --step N` to revisit skipped steps.");
    }
    println!();
    println!("  You're ready to go! Run `hq` to start chatting.");
    println!();

    Ok(())
}

// ── Step results ────────────────────────────────────────────────────────────

enum StepResult {
    Done,
    Skipped,
    Quit,
}

// ── Step 1: API Keys ────────────────────────────────────────────────────────

async fn step_api_keys(config: &HqConfig) -> Result<StepResult> {
    println!("  Step 1 of 5: API Keys");
    println!("  ---------------------");
    println!();

    use super::env::{ANTHROPIC, GOOGLE_AI, OPENROUTER, is_set, prompt_key, save_keys};
    let keys = [&OPENROUTER, &ANTHROPIC, &GOOGLE_AI];

    println!("    Current status:");
    for (name, key) in ["OpenRouter:  ", "Anthropic:   ", "Google AI:   "]
        .iter()
        .zip(keys)
    {
        let state = if is_set(key, config) {
            "configured"
        } else {
            "not set"
        };
        println!("    {name}{state}");
    }
    println!();

    if keys.iter().any(|k| is_set(k, config)) {
        println!("    At least one API key is configured.");
        match prompt_choice("    Reconfigure? [y/N/s(kip)/q(uit)]: ", 'n')? {
            'y' => {}
            'q' => return Ok(StepResult::Quit),
            _ => return Ok(StepResult::Done),
        }
    }

    println!();
    println!("    You need at least one LLM API key to use HQ.");
    println!("    OpenRouter is recommended (routes to any model).");
    println!();

    let mut typed = Vec::with_capacity(keys.len());
    for (i, key) in keys.into_iter().enumerate() {
        typed.push((key, prompt_key(i + 1, key, config, "    ")?));
    }
    let (updated, has_any_cloud) = save_keys(config, typed, None)?;

    println!();
    println!(
        "    Config updated: {}",
        HqConfig::config_file_path().display()
    );
    if has_any_cloud {
        println!(
            "    Cloud provider configured, local_only: false, default_model: {}",
            updated.default_model
        );
    }
    println!();

    Ok(StepResult::Done)
}

// ── Step 2: Google Workspace ────────────────────────────────────────────────

async fn step_google_workspace() -> Result<StepResult> {
    println!("  Step 2 of 5: Google Workspace (gws CLI)");
    println!("  ----------------------------------------");
    println!();
    println!("    The gws CLI connects HQ to Google Drive, Gmail, Calendar, and Sheets.");
    println!("    This enables calendar-aware briefs, email triage, and document management.");
    println!();

    // Check if gws is installed
    let gws_installed = Command::new("gws")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    if !gws_installed {
        println!("    gws CLI is not installed.");
        println!();
        println!("    Install it with:");
        println!("      brew install googleworkspace-cli");
        println!("      # or download from https://github.com/googleworkspace/cli/releases");
        println!();
        println!("    Install gws now and press Enter when ready, or skip this step.");

        match prompt_choice("    [Enter when ready / s(kip) / q(uit)]: ", 'y')? {
            'q' => return Ok(StepResult::Quit),
            's' => return Ok(StepResult::Skipped),
            _ => {}
        }

        // Re-check
        let rechecked = Command::new("gws")
            .arg("--version")
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);

        if !rechecked {
            println!("    gws still not found. Skipping authentication step.");
            println!();
            return Ok(StepResult::Skipped);
        }
    }

    let gws_ver = Command::new("gws")
        .arg("--version")
        .output()
        .ok()
        .and_then(|o| {
            if o.status.success() {
                Some(String::from_utf8_lossy(&o.stdout).trim().to_string())
            } else {
                None
            }
        })
        .unwrap_or_else(|| "unknown".into());

    println!("    [OK] gws CLI: {gws_ver}");
    println!();

    // Check authentication by trying a quick command
    println!("    Checking authentication...");
    let auth_ok = Command::new("gws")
        .args(["calendar", "+agenda"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    if auth_ok {
        println!("    [OK] Google Workspace authenticated and working.");
        println!();
        return Ok(StepResult::Done);
    }

    println!("    Google Workspace is not authenticated.");
    println!();
    println!("    Running `gws auth login` will open your browser for Google OAuth.");
    println!("    Grant access to Drive, Gmail, Calendar, and Sheets when prompted.");
    println!();

    match prompt_choice("    Launch authentication? [y/s(kip)/q(uit)]: ", 'y')? {
        'q' => return Ok(StepResult::Quit),
        's' => return Ok(StepResult::Skipped),
        _ => {}
    }

    // Launch gws auth
    println!();
    println!("    Launching browser for Google OAuth...");
    let auth_result = Command::new("gws").args(["auth", "login"]).status();

    match auth_result {
        Ok(status) if status.success() => {
            println!("    [OK] Authentication successful!");
        }
        _ => {
            println!("    Authentication may not have completed.");
            println!("    You can retry later with: gws auth login");
        }
    }

    // Verify
    println!();
    println!("    Verifying...");
    let verify = Command::new("gws")
        .args(["calendar", "+agenda"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);

    if verify {
        println!(
            "    [OK] Google Workspace is working. Calendar, Gmail, Drive, and Sheets are accessible."
        );
    } else {
        println!(
            "    [WARN] Verification failed. Authentication may need to be completed in the browser."
        );
        println!("    Try running `gws auth login` manually if issues persist.");
    }

    println!();
    Ok(StepResult::Done)
}

// ── Step 3: MCP Server ─────────────────────────────────────────────────────

async fn step_mcp_server(config: &HqConfig) -> Result<StepResult> {
    println!("  Step 3 of 5: MCP Server");
    println!("  -----------------------");
    println!();
    println!("    This adds HQ to Claude Desktop, so a chat there can search your notes,");
    println!("    write to them and work on your tasks.");
    println!();

    // Check current status
    let claude_config = hq_core::paths::claude_desktop_config_path().unwrap_or_default();

    if claude_config.exists()
        && let Ok(content) = std::fs::read_to_string(&claude_config)
        && (content.contains("agent-hq") || content.contains("hq-rs"))
    {
        println!("    [OK] MCP server already configured for Claude Desktop.");
        match prompt_choice("    Reinstall? [y/N/s(kip)/q(uit)]: ", 'n')? {
            'y' => {}
            'q' => return Ok(StepResult::Quit),
            _ => return Ok(StepResult::Done),
        }
    }

    match prompt_choice("    Install MCP server? [y/s(kip)/q(uit)]: ", 'y')? {
        'q' => return Ok(StepResult::Quit),
        's' => return Ok(StepResult::Skipped),
        _ => {}
    }

    // Run hq mcp install
    println!();
    super::mcp::run(config, "install", super::mcp::Scope::default()).await?;
    println!();

    Ok(StepResult::Done)
}

// ── Step 4: Relay Setup ─────────────────────────────────────────────────────

async fn step_relay_setup(config: &HqConfig) -> Result<StepResult> {
    println!("  Step 4 of 5: Relay Setup (Discord / Telegram)");
    println!("  ----------------------------------------------");
    println!();
    println!("    Relays let you interact with HQ from Discord or Telegram.");
    println!("    This is optional and can be configured later.");
    println!();

    let has_discord = config
        .relay
        .discord_token
        .as_ref()
        .is_some_and(|t| !t.is_empty());
    let has_telegram = config
        .relay
        .telegram_token
        .as_ref()
        .is_some_and(|t| !t.is_empty());

    println!("    Current status:");
    println!(
        "    Discord:  {}",
        if has_discord {
            "configured"
        } else {
            "not configured"
        }
    );
    println!(
        "    Telegram: {}",
        if has_telegram {
            "configured"
        } else {
            "not configured"
        }
    );
    println!();

    match prompt_choice("    Configure relays? [y/s(kip)/q(uit)]: ", 'y')? {
        'q' => return Ok(StepResult::Quit),
        's' => return Ok(StepResult::Skipped),
        _ => {}
    }

    println!();

    // Discord
    println!("    Discord Bot Setup:");
    println!("    Create a bot at https://discord.com/developers/applications");
    let discord_token = prompt_secret("    Bot token (Enter to skip): ")?;

    // Telegram
    println!("    Telegram Bot Setup:");
    println!("    Create a bot via @BotFather on Telegram");
    let telegram_token = prompt_secret("    Bot token (Enter to skip): ")?;

    if !discord_token.is_empty() || !telegram_token.is_empty() {
        // The enable flags matter as much as the tokens: a relay with a token but its flag off
        // never starts, and says nothing about it.
        HqConfig::save_patch(|c| {
            if !discord_token.is_empty() {
                c.relay.discord_token = Some(discord_token.clone());
                c.relay.discord_enabled = true;
            }
            if !telegram_token.is_empty() {
                c.relay.telegram_token = Some(telegram_token.clone());
                c.relay.telegram_enabled = true;
            }
        })?;
        println!();
        println!("    Relay config saved. Restart HQ so the relays start with it.");
        println!();
        println!("    A relay refuses every message until it has an owner. Either set");
        println!("    relay.telegram_authorized_chat_id / relay.discord_allowed_user_ids,");
        println!("    or pair from the chat app with a one-time code:");
        if !telegram_token.is_empty() {
            super::pair::issue(&config.vault_path, hq_core::pairing::PairPlatform::Telegram)?;
        }
        if !discord_token.is_empty() {
            super::pair::issue(&config.vault_path, hq_core::pairing::PairPlatform::Discord)?;
        }
    }

    println!();
    Ok(StepResult::Done)
}

// ── Step 5: Personalization ─────────────────────────────────────────────────

async fn step_personalization(vault_path: &std::path::Path) -> Result<StepResult> {
    println!("  Step 5 of 5: Personalization");
    println!("  ----------------------------");
    println!();
    println!("    Tell HQ about yourself so agents can personalize their responses.");
    println!();

    match prompt_choice("    Configure now? [y/s(kip)/q(uit)]: ", 'y')? {
        'q' => return Ok(StepResult::Quit),
        's' => return Ok(StepResult::Skipped),
        _ => {}
    }

    println!();

    // Name
    let name = prompt_line("    Your name: ")?;

    // Role
    let role = prompt_line("    Your role (e.g., software engineer, data scientist): ")?;

    // Primary use case
    println!();
    println!("    How will you primarily use HQ?");
    println!("      1. Knowledge management (notes, research, memory)");
    println!("      2. Coding assistance (code review, refactoring, generation)");
    println!("      3. Operations (email, calendar, task management)");
    println!("      4. All of the above");
    let use_case = prompt_line("    Choice [1-4]: ")?;

    let use_case_text = match use_case.trim() {
        "1" => "knowledge management",
        "2" => "coding assistance",
        "3" => "operations and productivity",
        _ => "general-purpose (knowledge, coding, and operations)",
    };

    // Both files hold what the person and HQ wrote since, so only these lines change in them.
    let system = vault_path.join("_system");
    let profile = [
        ("Name", name.as_str()),
        ("Role", role.as_str()),
        ("Primary use case", use_case_text),
    ];
    rewrite(&system.join("PREFERENCES.md"), PREFERENCES, |text| {
        with_profile(text, &profile)
    })?;
    let mut facts = Vec::new();
    if !name.is_empty() {
        facts.push(format!("User's name is {name}."));
    }
    if !role.is_empty() {
        facts.push(format!("User's role: {role}."));
    }
    if !facts.is_empty() {
        facts.push(format!("Primary use case: {use_case_text}."));
        rewrite(&system.join("MEMORY.md"), MEMORY, |text| {
            facts.iter().rev().fold(text.to_string(), |text, fact| {
                if text.contains(fact.as_str()) {
                    text
                } else {
                    super::memory::with_fact(&text, fact)
                }
            })
        })?;
    }

    println!();
    println!("    Preferences and memory updated.");
    println!();

    Ok(StepResult::Done)
}

/// Changes a system file in place; one that is not there yet starts from `template`.
fn rewrite(
    path: &std::path::Path,
    template: &str,
    change: impl FnOnce(&str) -> String,
) -> Result<()> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => template.to_string(),
        Err(e) => return Err(e.into()),
    };
    hq_vault::notes::write_atomic(path, change(&text).as_bytes())
}

/// `text` with these lines under "User Profile". A line that is there already is replaced, an
/// empty answer changes nothing, and a missing section goes above the first one.
fn with_profile(text: &str, profile: &[(&str, &str)]) -> String {
    const HEADING: &str = "## User Profile";
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let mut missing = Vec::new();
    for (label, value) in profile.iter().filter(|(_, value)| !value.is_empty()) {
        let start = format!("- **{label}**:");
        match lines.iter_mut().find(|l| l.starts_with(&start)) {
            Some(line) => *line = format!("{start} {value}"),
            None => missing.push(format!("{start} {value}")),
        }
    }
    if !missing.is_empty() {
        let at = match lines.iter().position(|l| l.trim_end() == HEADING) {
            Some(heading) => {
                let blank = lines.get(heading + 1).is_some_and(|l| l.trim().is_empty());
                heading + 1 + usize::from(blank)
            }
            None => {
                let first = lines.iter().position(|l| l.starts_with("## "));
                missing.splice(0..0, [HEADING.to_string(), String::new()]);
                missing.push(String::new());
                first.unwrap_or(lines.len())
            }
        };
        lines.splice(at..at, missing);
    }
    lines.join("\n") + "\n"
}

// ── Progress tracking ───────────────────────────────────────────────────────

const STEP_NAMES: [&str; 5] = [
    "API Keys",
    "Google Workspace",
    "MCP Server",
    "Relay Setup",
    "Personalization",
];

fn load_progress(path: &std::path::Path) -> Vec<String> {
    let content = std::fs::read_to_string(path).unwrap_or_default();
    read_progress(&content)
}

/// Rows like `| 1 | API Keys | done | 2026-03-22 |`, found by name: an older HQ had other steps.
fn read_progress(content: &str) -> Vec<String> {
    let status_of = |step: &str| {
        content.lines().find_map(|line| {
            let cols: Vec<&str> = line.split('|').map(str::trim).collect();
            (cols.len() >= 5 && cols[2] == step).then(|| cols[3].to_string())
        })
    };
    STEP_NAMES
        .iter()
        .map(|step| status_of(step).unwrap_or_else(|| "pending".to_string()))
        .collect()
}

fn save_progress(path: &std::path::Path, progress: &[String]) -> Result<()> {
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();

    let mut table = String::new();
    table.push_str("| Step | Name | Status | Completed |\n");
    table.push_str("|------|------|--------|----------|\n");

    for (i, status) in progress.iter().enumerate() {
        let completed = if status == "done" {
            today.clone()
        } else {
            "—".to_string()
        };
        table.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            i + 1,
            STEP_NAMES[i],
            status,
            completed,
        ));
    }

    let content = format!(
        r#"---
noteType: system-file
fileName: onboard
version: 1
---
# Onboarding Progress

Run `hq onboard` to walk through each step interactively.
Run `hq onboard --step N` to jump to a specific step.
Run `hq onboard --reset` to start fresh.

{table}"#,
        table = table,
    );

    std::fs::write(path, content)?;
    Ok(())
}

// ── Prompt helpers ──────────────────────────────────────────────────────────

fn prompt_line(prompt: &str) -> Result<String> {
    let mut stdout = io::stdout();
    print!("{prompt}");
    stdout.flush()?;
    let mut input = String::new();
    io::stdin().lock().read_line(&mut input)?;
    Ok(input.trim().to_string())
}

fn prompt_secret(prompt: &str) -> Result<String> {
    let mut stdout = io::stdout();
    print!("{prompt}");
    stdout.flush()?;
    let secret = rpassword::read_password()?;
    Ok(secret.trim().to_string())
}

/// The first letter typed, or `enter` when only Enter was pressed.
fn prompt_choice(prompt: &str, enter: char) -> Result<char> {
    let input = prompt_line(prompt)?;
    Ok(choice(&input, enter))
}

fn choice(input: &str, enter: char) -> char {
    match input.chars().next().map(|c| c.to_ascii_lowercase()) {
        // "No" to a step that offers yes, skip and quit means skip it.
        Some('n') if enter == 'y' => 's',
        Some(c) => c,
        None => enter,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn telling_hq_about_yourself_again_keeps_everything_else_you_wrote() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("PREFERENCES.md");
        let tell = |role: &'static str| {
            rewrite(&path, PREFERENCES, |text| {
                with_profile(text, &[("Name", "Ada"), ("Role", role)])
            })
            .unwrap();
            std::fs::read_to_string(&path).unwrap()
        };
        let first = tell("engineer");
        assert!(first.contains("## User Profile\n\n- **Name**: Ada\n- **Role**: engineer\n\n## "));
        std::fs::write(&path, format!("{first}- Never call before nine.\n")).unwrap();
        let again = tell("teacher");
        assert!(again.contains("- **Role**: teacher") && !again.contains("engineer"));
        assert!(again.ends_with("- Never call before nine.\n"));
        assert_eq!(again.matches("User Profile").count(), 1);
        assert_eq!(tell(""), again, "an empty answer changes nothing");
    }

    #[test]
    fn no_and_enter_never_start_what_was_not_asked_for() {
        assert_eq!(choice("no", 'y'), 's');
        assert_eq!(choice("", 'n'), 'n');
        assert_eq!((choice("", 'y'), choice("Quit", 'n')), ('y', 'q'));
    }

    #[test]
    fn progress_of_an_older_hq_is_read_by_the_name_of_the_step() {
        let old = "| Step | Name | Status | Completed |\n|---|---|---|---|\n\
                   | 1 | API Keys | done | 2026-03-22 |\n| 2 | LLM Router | done | 2026-03-22 |\n\
                   | 3 | Google Workspace | skipped | |\n";
        assert_eq!(
            read_progress(old),
            ["done", "skipped", "pending", "pending", "pending"]
        );
        assert_eq!(read_progress(""), ["pending"; 5]);
    }
}
