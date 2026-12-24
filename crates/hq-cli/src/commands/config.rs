use anyhow::Result;
use hq_core::config::HqConfig;

/// Show or edit HQ configuration.
pub async fn run(config: &HqConfig, key: Option<&str>, value: Option<&str>) -> Result<()> {
    if let (Some(key), Some(value)) = (key, value) {
        // Set a config value
        HqConfig::set_key(key, value)?;
        // A key or token is not repeated on the screen.
        if is_secret(key) {
            println!("Set {key}.");
        } else {
            println!("Set {key} = {value}");
        }
        return Ok(());
    }

    if let Some(key) = key {
        // Show a specific key
        println!("{key}: {}", get_config_value(config, key)?);
        return Ok(());
    }

    // Show all config
    println!("Agent-HQ Configuration");
    println!("======================");
    println!();
    println!("Config file: {}", HqConfig::config_read_path().display());
    println!();
    println!("vault_path:        {}", config.vault_path.display());
    println!("default_model:     {}", config.default_model);
    println!("ws_port:           {}", config.ws_port);
    println!(
        "openrouter_api_key: {}",
        mask_key(&config.openrouter_api_key)
    );
    println!(
        "anthropic_api_key:  {}",
        mask_key(&config.anthropic_api_key)
    );
    println!(
        "google_ai_api_key:  {}",
        mask_key(&config.google_ai_api_key)
    );
    println!();
    print_backends(config);
    println!();
    println!("Agent:");
    println!("  name:                  {}", config.agent.name);
    println!("  context_meter:         {}", config.agent.context_meter);
    println!();
    println!("Relay:");
    println!("  discord_enabled:       {}", config.relay.discord_enabled);
    println!("  telegram_enabled:      {}", config.relay.telegram_enabled);
    println!(
        "  discord_token:         {}",
        mask_key(&config.relay.discord_token)
    );
    println!(
        "  telegram_token:        {}",
        mask_key(&config.relay.telegram_token)
    );

    Ok(())
}

fn print_backends(config: &HqConfig) {
    let backends = &config.backends;
    println!("Backends (versioned provider chain):");
    if !backends.is_configured() {
        println!("  (not configured — using legacy providers / *_api_key fields)");
        return;
    }
    println!("  schema_version:  {}", backends.version);
    println!("  primary:         {}", backends.primary);
    if backends.fallbacks.is_empty() {
        println!("  fallbacks:       (none)");
    } else {
        println!("  fallbacks:       {}", backends.fallbacks.join(" -> "));
    }
    println!("  entries:");
    for entry in &backends.backends {
        let cred = match &entry.credential_env {
            Some(env) => {
                let present = std::env::var(env).map(|v| !v.is_empty()).unwrap_or(false);
                format!("{env} [{}]", if present { "set" } else { "unset" })
            }
            None => "(none)".to_string(),
        };
        let mut endpoint = entry
            .resolved_endpoint()
            .unwrap_or_else(|| "(n/a)".to_string());
        if let Some(path) = &entry.unix_socket {
            endpoint = format!("{endpoint} via unix:{}", path.display());
        }
        println!(
            "    - {:<16} kind={:?} enabled={} endpoint={} credential={}",
            entry.name, entry.kind, entry.enabled, endpoint, cred
        );
    }
    match backends.validate() {
        Ok(()) => println!("  validation:      ok"),
        Err(problems) => {
            println!("  validation:      {} problem(s)", problems.len());
            for p in problems {
                println!("    ! {p}");
            }
        }
    }
}

fn mask_key(key: &Option<String>) -> String {
    match key {
        Some(k) if k.chars().count() > 8 => format!("{}...", hq_core::text::truncate_chars(k, 8)),
        Some(k) if !k.is_empty() => format!("{}...", k),
        _ => "(not set)".to_string(),
    }
}

fn is_secret(key: &str) -> bool {
    ["key", "token", "secret", "password"]
        .iter()
        .any(|word| key.contains(word))
}

fn get_config_value(config: &HqConfig, key: &str) -> Result<String> {
    Ok(match key {
        "vault_path" => config.vault_path.display().to_string(),
        "default_model" => config.default_model.clone(),
        "ws_port" => config.ws_port.to_string(),
        "openrouter_api_key" => mask_key(&config.openrouter_api_key),
        "anthropic_api_key" => mask_key(&config.anthropic_api_key),
        "google_ai_api_key" => mask_key(&config.google_ai_api_key),
        "backends.primary" => config.backends.primary.clone(),
        "backends.version" => config.backends.version.to_string(),
        "agent.name" => config.agent.name.clone(),
        "agent.context_meter" => config.agent.context_meter.to_string(),
        "discord_enabled" => config.relay.discord_enabled.to_string(),
        "telegram_enabled" => config.relay.telegram_enabled.to_string(),
        _ => {
            HqConfig::check_key(key)?;
            match serde_json::to_value(config)?.get(key) {
                // A number or a switch is never a secret, so it can be shown without a rule for it.
                Some(v @ (serde_json::Value::Bool(_) | serde_json::Value::Number(_))) => {
                    v.to_string()
                }
                Some(serde_json::Value::Null) | None => "(not set)".to_string(),
                _ => format!(
                    "(set in {}, not shown here)",
                    HqConfig::config_read_path().display()
                ),
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setting_is_shown_only_when_it_exists_and_is_no_secret() {
        let config = HqConfig {
            web_auth_token: Some("throwaway".into()),
            ..HqConfig::default()
        };
        assert_eq!(get_config_value(&config, "local_only").unwrap(), "false");
        let token = get_config_value(&config, "web_auth_token").unwrap();
        assert!(!token.contains("throwaway"), "{token}");
        assert!(get_config_value(&config, "show").is_err());
        assert!(is_secret("web_auth_token") && !is_secret("ws_port"));
    }

    #[test]
    fn a_key_is_masked_by_characters_not_bytes() {
        assert_eq!(mask_key(&Some("sk-or-v1-abcdef".into())), "sk-or-v1...");
        // Byte 8 falls inside the third 3-byte character, where a byte cut used to panic.
        let odd = "€€€abcdefgh".to_string();
        assert!(!odd.is_char_boundary(8));
        assert_eq!(mask_key(&Some(odd)), "€€€abcde...");
        assert_eq!(mask_key(&None), "(not set)");
    }
}
