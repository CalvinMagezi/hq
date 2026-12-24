use crate::render as ansi;
use crate::render::Theme;
use anyhow::Result;
use hq_core::config::HqConfig;
use hq_vault::VaultClient;

use super::web::Probe;

/// The owner's values and limits, which `hq setup` writes.
const SOUL_NOTE: &str = "_system/SOUL.md";

/// Whether HQ already keeps its things in this folder: set up by `hq setup`, or by a first start
/// (a phone's hub, a server), which writes everything but the owner's own note.
pub fn vault_in_use(vault: &std::path::Path) -> bool {
    vault.join(SOUL_NOTE).exists() || vault.join(hq_tools::identity_note::NOTE_PATH).exists()
}

/// System health check — diagnose common issues.
pub async fn run(config: &HqConfig) -> Result<()> {
    let issues = check(config).await;
    print_summary(issues, config, "hq health");
    Ok(())
}

/// The closing line for a report with `issues` failures.
pub fn print_summary(issues: usize, config: &HqConfig, rerun: &str) {
    println!("\n{}\n", summary(issues, config, rerun));
}

fn summary(issues: usize, config: &HqConfig, rerun: &str) -> String {
    if issues > 0 {
        format!("{issues} issue(s) found. Fix the items marked FAIL and re-run `{rerun}`.")
    } else if config.profile.is_lite() {
        "All checks passed.".into()
    } else if config.has_llm_key() || config.has_model() {
        "All checks passed. Run `hq` to start chatting.".into()
    } else {
        "Nothing is broken, but HQ has no model yet, so chat cannot answer. `hq env` sets one up."
            .into()
    }
}

/// Print the health checks and return how many failed.
pub async fn check(config: &HqConfig) -> usize {
    let theme = Theme::dark();

    println!("\n{}", ansi::bold("Agent-HQ Health Check", &theme.primary));
    println!("{}\n", ansi::colored(&"=".repeat(21), &theme.border));

    let mut issues = 0;

    // 1. Vault exists & scaffolded
    let vault_path = &config.vault_path;
    if vault_path.join(SOUL_NOTE).exists() {
        ok(&format!("Vault: {}", vault_path.display()));
    } else if vault_in_use(vault_path) {
        warn(&format!(
            "Vault: {} works, but has no {SOUL_NOTE} (your values and limits for HQ). `hq setup` writes one to start from",
            vault_path.display()
        ));
    } else if vault_path.exists() {
        fail(&format!(
            "The folder {} is there but holds no vault yet. Run `hq setup`",
            vault_path.display()
        ));
        issues += 1;
    } else {
        fail(&format!(
            "No vault found at {}. Run `hq setup`",
            vault_path.display()
        ));
        issues += 1;
    }

    // 2. Config file
    let config_path = HqConfig::config_read_path();
    if config_path.exists() {
        ok(&format!("Config: {}", config_path.display()));
    } else {
        fail("Config file not found. Run `hq setup`");
        issues += 1;
    }

    // 3. API keys
    let has_openrouter = config
        .openrouter_api_key
        .as_ref()
        .is_some_and(|k| !k.is_empty());
    let has_anthropic = config
        .anthropic_api_key
        .as_ref()
        .is_some_and(|k| !k.is_empty());
    let has_google = config
        .google_ai_api_key
        .as_ref()
        .is_some_and(|k| !k.is_empty());

    let mut keys = Vec::new();
    if has_openrouter {
        keys.push("OpenRouter");
    }
    if has_anthropic {
        keys.push("Anthropic");
    }
    if has_google {
        keys.push("Google AI");
    }

    if !keys.is_empty() {
        ok(&format!("API keys configured ({})", keys.join(" + ")));
    } else if config.has_llm_key() {
        ok("API key found in the environment (not saved to the config file)");
    } else if config.has_model() {
        ok("A model is set up through the backend chain (no provider key needed)");
    } else {
        warn("No LLM API keys set. Run `hq env`, or set HQ_OPENROUTER_API_KEY");
    }

    // 4. Database
    let db_path = config.db_path();
    if db_path.exists() {
        let size = std::fs::metadata(&db_path).map(|m| m.len()).unwrap_or(0);
        ok(&format!("Database: {:.1} MB", size as f64 / 1_048_576.0));
    } else {
        ok("Database: not created yet (HQ creates it on first start)");
    }

    // 5. Vault stats
    if vault_path.exists() {
        match VaultClient::new(vault_path.clone()) {
            Ok(vault) => {
                if let Ok((note_count, _db_size)) = vault.get_stats() {
                    ok(&format!("Vault files: {note_count} (HQ's own included)"));
                }
            }
            Err(e) => {
                fail(&format!("Could not read vault: {}", e));
                issues += 1;
            }
        }
    }

    // 6. LLM router
    println!();
    ok("All agent sessions run through HQ's built-in LLM router");

    // 7. Whether it runs
    println!();
    let (probe, said) = super::ps::answering(config).await;
    let said = format!("HQ is {said}");
    match probe {
        Probe::Hq | Probe::Starting => ok(&said),
        Probe::Other => {
            fail(&said);
            issues += 1;
        }
        Probe::Free => dim(&said),
    }

    // 8. MCP
    println!();
    let claude_config = hq_core::paths::claude_desktop_config_path().unwrap_or_default();
    if claude_config.exists()
        && let Ok(content) = std::fs::read_to_string(&claude_config)
    {
        if content.contains("agent-hq") {
            ok("MCP server configured for Claude Desktop");
        } else {
            dim(
                "Claude Desktop does not list the agent-hq MCP server (`hq mcp install --target claude-desktop` adds it; other clients are not checked here)",
            );
        }
    }

    issues
}

fn ok(msg: &str) {
    let theme = Theme::dark();
    println!("{}", ansi::status_ok(msg, &theme.success));
}

fn fail(msg: &str) {
    let theme = Theme::dark();
    println!("{}", ansi::status_fail(msg, &theme.error));
}

fn warn(msg: &str) {
    let theme = Theme::dark();
    println!("{}", ansi::status_warn(msg, &theme.warning));
}

fn dim(msg: &str) {
    let theme = Theme::dark();
    println!("{}", ansi::status_dim(msg, &theme.text_muted));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vault_a_first_start_made_is_a_vault() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!vault_in_use(dir.path()));
        std::fs::create_dir(dir.path().join("_system")).unwrap();
        std::fs::write(dir.path().join(hq_tools::identity_note::NOTE_PATH), "x").unwrap();
        assert!(vault_in_use(dir.path()));
    }

    #[test]
    fn the_verdict_does_not_send_a_person_without_a_model_to_chat() {
        let none = HqConfig::default();
        let said = summary(0, &none, "hq health");
        // A key in the environment of the machine running the test counts as one.
        if !none.has_llm_key() {
            assert!(said.contains("no model yet"), "{said}");
        }
        let keyed = HqConfig {
            openrouter_api_key: Some("test-key".into()),
            ..HqConfig::default()
        };
        assert!(summary(0, &keyed, "hq health").contains("start chatting"));
        assert!(summary(2, &keyed, "hq doctor").starts_with("2 issue(s) found"));
    }
}
