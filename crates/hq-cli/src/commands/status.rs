use crate::render as ansi;
use crate::render::Theme;
use anyhow::Result;
use hq_core::config::HqConfig;
use hq_db::Database;
use hq_vault::VaultClient;

pub async fn run(config: &HqConfig) -> Result<()> {
    let theme = Theme::dark();

    println!("{}", ansi::bold("Agent-HQ Status", &theme.primary));
    println!("{}\n", ansi::colored(&"=".repeat(15), &theme.border));

    // Vault info
    let vault = VaultClient::new(config.vault_path.clone())?;
    let (note_count, db_size) = vault.get_stats()?;

    println!("HQ:        {}", super::ps::answering(config).await.1);
    let settings = HqConfig::config_read_path();
    let there = if settings.is_file() {
        ""
    } else {
        " (not there, so HQ uses its own defaults)"
    };
    println!("Settings:  {}{there}", settings.display());
    println!("Vault:     {}", config.vault_path.display());
    println!("Files:     {note_count} (HQ's own included)");

    // Database info
    let db_path = config.db_path();
    if db_path.exists() {
        let db = Database::open(&db_path)?;
        let indexed = db.with_conn(hq_db::search::indexed_count)?;
        println!("In search: {indexed} notes");
        println!("DB:        {}", db_path.display());
        println!("DB size:   {:.1} MB", db_size as f64 / 1_048_576.0);
    } else {
        println!("DB:        not created yet (HQ creates it on first start)");
    }

    // Config
    println!();
    println!("Model:     {}", config.default_model);
    println!("WS port:   {}", config.ws_port);
    println!(
        "OpenRouter: {}",
        if config.openrouter_api_key.is_some() {
            "configured"
        } else {
            "not set"
        }
    );
    println!(
        "Discord:   {}",
        if config.relay.discord_enabled {
            "enabled"
        } else {
            "disabled"
        }
    );
    println!(
        "Telegram:  {}",
        if config.relay.telegram_enabled {
            "enabled"
        } else {
            "disabled"
        }
    );

    Ok(())
}
