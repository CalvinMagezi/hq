//! `hq connector`: the owner's controls for the claude.ai connector
//! (`docs/plans/claude-connector.md`), the same ones Settings shows.

use anyhow::{Result, bail};
use clap::Subcommand;
use hq_core::config::HqConfig;
use hq_db::{copy_hold, mcp_connector as store};
use std::io::Write;

const DEFAULT_ARM_MINUTES: i64 = 10;
const MAX_ARM_MINUTES: i64 = 60;

#[derive(Subcommand)]
pub enum ConnectorAction {
    /// Whether the connector is on, where Claude reaches it, and who is connected
    Status,
    /// Allow one new connection for a few minutes; then press Connect in Claude
    Arm {
        #[arg(long, default_value_t = DEFAULT_ARM_MINUTES)]
        minutes: i64,
    },
    /// Close the window and drop requests waiting in it
    Disarm,
    /// List connected clients, with revoked ones when asked
    Grants {
        #[arg(long)]
        all: bool,
    },
    /// Disconnect one client by grant id
    Revoke { id: String },
    /// Turn back on a connection that is on hold because HQ was moved or restored from a copy.
    /// Any extra permission it had, such as a running full pass, is not brought back
    Resume { id: String },
    /// Disconnect every client and close the window
    Off,
    /// The newest calls connected clients made: tool, outcome and time, never the arguments
    Log {
        #[arg(long)]
        grant: Option<String>,
        #[arg(long, default_value_t = 30)]
        limit: i64,
    },
    /// Apps other than Claude (Gemini, ChatGPT) that you let connect, each with its own id
    Client {
        #[command(subcommand)]
        action: ClientAction,
    },
}

#[derive(Subcommand)]
pub enum ClientAction {
    /// Make a client. The id and secret are shown once, for you to paste into the app
    Add {
        /// What the consent page calls it, for example "Gemini"
        name: String,
        /// The callback address the app shows you, exactly as written (repeat for more)
        #[arg(long = "redirect-uri", required = true)]
        redirect_uris: Vec<String>,
        /// Make a client with no secret, bound by PKCE alone (the app must allow that)
        #[arg(long)]
        no_secret: bool,
    },
    /// The clients you added, never their secrets
    List,
    /// Remove a client and disconnect everything it was granted
    Remove { id: String },
}

pub fn run(config: &HqConfig, action: ConnectorAction) -> Result<()> {
    let db = hq_db::Database::open(&config.db_path())?;
    run_with_output(
        config,
        &db,
        action,
        chrono::Utc::now().timestamp(),
        &mut std::io::stdout(),
    )
}

fn run_with_output(
    config: &HqConfig,
    db: &hq_db::Database,
    action: ConnectorAction,
    now: i64,
    out: &mut dyn Write,
) -> Result<()> {
    match action {
        ConnectorAction::Status => status(config, db, now, out),
        ConnectorAction::Arm { minutes } => {
            // Same checks the server runs at startup: arming a connector it will not serve helps nobody.
            if config.profile.is_lite() {
                bail!("the connector is not available under profile: lite");
            }
            match config
                .mcp_connector
                .settings(config.web_auth_token.as_deref())
            {
                Ok(Some(_)) => {}
                Ok(None) => bail!(
                    "the connector is off: set mcp_connector.enabled in the config and restart HQ"
                ),
                Err(why) => bail!("the connector cannot start: {why}"),
            }
            let until = now + minutes.clamp(1, MAX_ARM_MINUTES) * 60;
            db.with_conn(|c| store::arm(c, until))?;
            writeln!(
                out,
                "Open until {}. Press Connect in Claude now.",
                super::own_clock_secs(until)
            )?;
            Ok(())
        }
        ConnectorAction::Disarm => {
            db.with_conn(store::close_window)?;
            writeln!(out, "Closed. No new client can connect.")?;
            Ok(())
        }
        ConnectorAction::Grants { all } => grants(db, all, now, out),
        ConnectorAction::Revoke { id } => {
            let revoked =
                db.with_conn(|c| store::revoke_grant(c, &id, "revoked by the owner", now))?;
            if !revoked {
                bail!("no live grant {id}; `hq connector grants` lists them");
            }
            writeln!(out, "Revoked {id}.")?;
            Ok(())
        }
        ConnectorAction::Resume { id } => {
            if !db.with_conn(|c| copy_hold::resume_grant(c, &id, now))? {
                bail!("no held grant {id}; `hq connector grants` lists them");
            }
            writeln!(out, "{id} can use HQ again.")?;
            Ok(())
        }
        ConnectorAction::Log { grant, limit } => {
            let calls = db.with_conn(|c| store::recent_calls(c, grant.as_deref(), limit))?;
            if calls.is_empty() {
                writeln!(out, "No calls logged.")?;
            }
            for c in calls {
                writeln!(
                    out,
                    "{}  {}  {}  {}",
                    super::own_clock_secs(c.at),
                    c.grant_id,
                    c.tool,
                    c.outcome
                )?;
            }
            Ok(())
        }
        ConnectorAction::Client { action } => client(config, db, action, now, out),
        ConnectorAction::Off => {
            let n =
                db.with_conn(|c| store::revoke_all(c, "owner turned the connector off", now))?;
            writeln!(out, "Revoked {n} grant(s) and closed the window.")?;
            Ok(())
        }
    }
}

fn client(
    config: &HqConfig,
    db: &hq_db::Database,
    action: ClientAction,
    now: i64,
    out: &mut dyn Write,
) -> Result<()> {
    match action {
        ClientAction::Add {
            name,
            redirect_uris,
            no_secret,
        } => {
            let added = db.with_conn(|c| {
                store::clients::add_client(c, &name, &redirect_uris, !no_secret, now)
            })?;
            writeln!(out, "Added {}.", added.name)?;
            writeln!(out, "Client id:     {}", added.client_id)?;
            match &added.client_secret {
                Some(secret) => {
                    writeln!(out, "Client secret: {secret}")?;
                    writeln!(
                        out,
                        "The secret is shown only now. HQ keeps a hash, so a lost secret means a new client."
                    )?;
                }
                None => writeln!(out, "No secret: this client is bound by PKCE alone.")?,
            }
            if let Ok(Some(s)) = config
                .mcp_connector
                .settings(config.web_auth_token.as_deref())
            {
                writeln!(out, "Server URL:    {}", s.resource())?;
            } else {
                writeln!(
                    out,
                    "The connector is off, so this client cannot connect yet (`hq connector status`)."
                )?;
            }
            writeln!(
                out,
                "Paste these into the app's custom connector settings, then press Connect and approve it on the consent page. HQ takes the secret in the form or in a Basic header."
            )?;
            Ok(())
        }
        ClientAction::List => {
            let clients = db.with_conn(store::clients::list_clients)?;
            if clients.is_empty() {
                writeln!(out, "No clients added by hand.")?;
            }
            for c in clients {
                let secret = if c.has_secret { "secret" } else { "no secret" };
                writeln!(
                    out,
                    "{}  {}  {secret}  {}",
                    c.client_id,
                    c.name,
                    c.redirect_uris.join(" ")
                )?;
            }
            Ok(())
        }
        ClientAction::Remove { id } => {
            if !db.with_conn(|c| store::clients::remove_client(c, &id, now))? {
                bail!("no client {id}; `hq connector client list` lists them");
            }
            writeln!(
                out,
                "Removed {id} and disconnected everything it was granted."
            )?;
            Ok(())
        }
    }
}

fn status(config: &HqConfig, db: &hq_db::Database, now: i64, out: &mut dyn Write) -> Result<()> {
    let settings = config
        .mcp_connector
        .settings(config.web_auth_token.as_deref());
    match settings {
        Ok(None) => writeln!(out, "Off (mcp_connector.enabled is false).")?,
        Err(why) => writeln!(out, "Off: {why}")?,
        Ok(Some(s)) => {
            writeln!(out, "On. Connector URL for Claude: {}", s.resource())?;
            writeln!(out, "Consent page origin: {}", s.consent)?;
            writeln!(
                out,
                "Scope preselected on the consent page: {}",
                s.default_scope
            )?;
        }
    }
    match db.with_conn(|c| store::armed_until(c, now))? {
        Some(until) => writeln!(
            out,
            "Accepting a new connection until {}.",
            super::own_clock_secs(until)
        )?,
        None => writeln!(out, "Not accepting new connections (`hq connector arm`).")?,
    }
    grants(db, false, now, out)
}

fn grants(db: &hq_db::Database, all: bool, now: i64, out: &mut dyn Write) -> Result<()> {
    let grants = db.with_conn(|c| store::list_grants(c, all, now))?;
    if grants.is_empty() {
        writeln!(out, "No connected clients.")?;
        return Ok(());
    }
    for g in grants {
        let used = g
            .last_used_at
            .map(super::own_clock_secs)
            .unwrap_or_else(|| "never".into());
        let state = match (&g.revoked_at, &g.revoked_reason) {
            (Some(at), reason) => format!(
                "revoked {} ({})",
                super::own_clock_secs(*at),
                reason.as_deref().unwrap_or("no reason")
            ),
            (None, _) if g.held => format!(
                "on hold since HQ was moved or restored (`hq connector resume {}`)",
                g.id
            ),
            (None, _) => "stays connected until you disconnect it".to_string(),
        };
        writeln!(
            out,
            "{}  {}  {}  {}  last used {used}  {state}",
            g.id, g.label, g.client_name, g.grant_scope
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    fn config(enabled: bool) -> HqConfig {
        let mut c = HqConfig::default();
        c.mcp_connector.enabled = enabled;
        c.mcp_connector.public_url = Some("https://hq.example.com".into());
        c.web_auth_token = Some("owner".into());
        c
    }

    fn run(config: &HqConfig, db: &hq_db::Database, action: ConnectorAction) -> Result<String> {
        let mut out = Vec::new();
        run_with_output(config, db, action, NOW, &mut out)?;
        Ok(String::from_utf8(out).unwrap())
    }

    #[test]
    fn status_says_why_the_connector_is_off_or_where_claude_reaches_it() {
        let db = hq_db::Database::open_memory().unwrap();
        assert!(
            run(&config(false), &db, ConnectorAction::Status)
                .unwrap()
                .contains("Off (")
        );
        let mut no_token = config(true);
        no_token.web_auth_token = None;
        assert!(
            run(&no_token, &db, ConnectorAction::Status)
                .unwrap()
                .contains("web_auth_token")
        );
        let on = run(&config(true), &db, ConnectorAction::Status).unwrap();
        assert!(on.contains("https://hq.example.com/mcp"), "{on}");
        assert!(on.contains("Not accepting"), "{on}");
    }

    fn add(db: &hq_db::Database, cfg: &HqConfig, name: &str, no_secret: bool) -> Result<String> {
        run(
            cfg,
            db,
            ConnectorAction::Client {
                action: ClientAction::Add {
                    name: name.into(),
                    redirect_uris: vec!["https://app.example.com/callback".into()],
                    no_secret,
                },
            },
        )
    }

    #[test]
    fn a_client_is_made_once_listed_without_its_secret_and_removed() {
        let db = hq_db::Database::open_memory().unwrap();
        let cfg = config(true);
        let shown = add(&db, &cfg, "Gemini", false).unwrap();
        let id = shown
            .lines()
            .find_map(|l| l.strip_prefix("Client id:     "))
            .unwrap()
            .to_string();
        let secret = shown
            .lines()
            .find_map(|l| l.strip_prefix("Client secret: "))
            .unwrap()
            .to_string();
        assert!(
            id.starts_with("hqclient_") && secret.starts_with("hqs_"),
            "{shown}"
        );
        assert!(shown.contains("https://hq.example.com/mcp"), "{shown}");

        let listed = run(
            &cfg,
            &db,
            ConnectorAction::Client {
                action: ClientAction::List,
            },
        )
        .unwrap();
        assert!(
            listed.contains(&id) && listed.contains("Gemini"),
            "{listed}"
        );
        assert!(
            !listed.contains(&secret),
            "the list must never show a secret"
        );

        let public = add(&db, &cfg, "Other", true).unwrap();
        assert!(public.contains("No secret"), "{public}");

        let removed = run(
            &cfg,
            &db,
            ConnectorAction::Client {
                action: ClientAction::Remove { id: id.clone() },
            },
        )
        .unwrap();
        assert!(removed.contains(&id), "{removed}");
        let again = run(
            &cfg,
            &db,
            ConnectorAction::Client {
                action: ClientAction::Remove { id },
            },
        );
        assert!(again.is_err());
    }

    #[test]
    fn a_client_with_a_bad_callback_is_refused_with_the_reason() {
        let db = hq_db::Database::open_memory().unwrap();
        let err = run(
            &config(true),
            &db,
            ConnectorAction::Client {
                action: ClientAction::Add {
                    name: "Gemini".into(),
                    redirect_uris: vec!["http://app.example.com/*".into()],
                    no_secret: false,
                },
            },
        )
        .unwrap_err();
        assert!(err.to_string().contains("redirect URI"), "{err}");
    }

    #[test]
    fn arming_needs_the_connector_on_and_is_capped() {
        let db = hq_db::Database::open_memory().unwrap();
        assert!(run(&config(false), &db, ConnectorAction::Arm { minutes: 10 }).is_err());
        let mut no_token = config(true);
        no_token.web_auth_token = None;
        let refused = run(&no_token, &db, ConnectorAction::Arm { minutes: 10 }).unwrap_err();
        assert!(refused.to_string().contains("web_auth_token"), "{refused}");
        run(&config(true), &db, ConnectorAction::Arm { minutes: 600 }).unwrap();
        let until = db.with_conn(|c| store::armed_until(c, NOW)).unwrap();
        assert_eq!(until, Some(NOW + MAX_ARM_MINUTES * 60));
        run(&config(true), &db, ConnectorAction::Disarm).unwrap();
        assert_eq!(db.with_conn(|c| store::armed_until(c, NOW)).unwrap(), None);
    }

    #[test]
    fn revoking_an_unknown_grant_is_an_error_and_off_reports_the_count() {
        let db = hq_db::Database::open_memory().unwrap();
        let cfg = config(true);
        assert!(
            run(
                &cfg,
                &db,
                ConnectorAction::Revoke {
                    id: "grant-x".into()
                }
            )
            .is_err()
        );
        assert!(
            run(&cfg, &db, ConnectorAction::Off)
                .unwrap()
                .contains("Revoked 0")
        );
        assert!(
            run(&cfg, &db, ConnectorAction::Grants { all: true })
                .unwrap()
                .contains("No connected")
        );
        db.with_conn(|c| store::record_call(c, "grant-a", "vault_search", "ok", "h", NOW))
            .unwrap();
        let log = run(
            &cfg,
            &db,
            ConnectorAction::Log {
                grant: None,
                limit: 5,
            },
        )
        .unwrap();
        assert!(
            log.contains("grant-a") && log.contains("vault_search"),
            "{log}"
        );
    }
}
