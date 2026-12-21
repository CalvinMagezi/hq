//! `hq principal`: give each outside agent (Codex, Gemini, a Claude chat) a key of its own, so HQ
//! can say who made a call, give it a tool profile, pause it, or cut it off alone
//! (`docs/security/AGENT_PRINCIPALS.md`).

use anyhow::{Result, bail};
use clap::Subcommand;
use hq_core::config::HqConfig;
use hq_db::principals as store;
use std::io::Write;

#[derive(Subcommand)]
pub enum PrincipalAction {
    /// Make an agent and print its key once
    Add {
        /// A short name, for example codex-laptop
        name: String,
        /// openai, google, anthropic, local or other
        #[arg(long, default_value = "other")]
        vendor: String,
        /// cli-local, cli-remote, chat-cloud, routine-cloud or other
        #[arg(long, default_value = "other")]
        surface: String,
        /// read (look only), notes (also write notes and work tasks) or agent (notes without session logs, plus task history and note provenance)
        #[arg(long, default_value = "notes")]
        profile: String,
    },
    /// Every agent, with its profile, state and last call
    List,
    /// Stop new calls from one agent; its key stays
    Pause { id: String },
    /// Let a paused agent call again
    Resume { id: String },
    /// End one agent for good: its key stops working
    Revoke { id: String },
    /// Give one agent a new key; the old one stops working at once, the agent and its history stay
    Rotate { id: String },
    /// Change what one agent may use: read, notes or agent
    Profile { id: String, profile: String },
}

pub fn run(config: &HqConfig, action: PrincipalAction) -> Result<()> {
    let db = hq_db::Database::open(&config.db_path())?;
    run_with_output(config, &db, action, &mut std::io::stdout())
}

/// `pr_x` and `x` both name the agent made as `x`.
fn full_id(id: &str) -> String {
    let id = id.trim();
    if id.starts_with(store::ID_PREFIX) {
        id.to_string()
    } else {
        format!("{}{id}", store::ID_PREFIX)
    }
}

fn run_with_output(
    config: &HqConfig,
    db: &hq_db::Database,
    action: PrincipalAction,
    out: &mut dyn Write,
) -> Result<()> {
    match action {
        PrincipalAction::Add {
            name,
            vendor,
            surface,
            profile,
        } => {
            let made = db.with_conn(|c| store::create(c, &name, &vendor, &surface, &profile))?;
            let url = config
                .mcp_connector
                .public_url
                .as_deref()
                .map(|u| format!("{}/mcp", u.trim_end_matches('/')))
                .unwrap_or_else(|| "https://<your HQ address>/mcp".to_string());
            writeln!(
                out,
                "Made {} ({} profile).\n\nKey, shown once. Put it where the agent reads it, never in a note or a chat:\n\n  {}\n",
                made.principal.id, made.principal.profile, made.key
            )?;
            writeln!(
                out,
                "Server: {url}\nSend the key as `Authorization: Bearer <key>`. For example:\n\n  Codex   export HQ_AGENT_KEY=<key>, then in ~/.codex/config.toml:\n          [mcp_servers.hq]\n          url = \"{url}\"\n          bearer_token_env_var = \"HQ_AGENT_KEY\"\n  Gemini  settings.json mcpServers.hq: {{ \"httpUrl\": \"{url}\", \"headers\": {{ \"Authorization\": \"Bearer <key>\" }} }}\n  Claude  claude mcp add --transport http hq {url} --header \"Authorization: Bearer <key>\"\n"
            )?;
            Ok(())
        }
        PrincipalAction::List => {
            let all = db.with_conn(store::list)?;
            if all.is_empty() {
                writeln!(
                    out,
                    "No agents have a key of their own. Add one with `hq principal add <name>`."
                )?;
                return Ok(());
            }
            for p in all {
                writeln!(
                    out,
                    "{}  {}  {}/{}  {}  key ...{}  last call {}",
                    p.id,
                    p.state,
                    p.vendor,
                    p.surface,
                    p.profile,
                    p.key_hint,
                    p.last_used_at.as_deref().unwrap_or("never")
                )?;
            }
            Ok(())
        }
        PrincipalAction::Pause { id } => change(db, &id, out, "paused", store::pause),
        PrincipalAction::Resume { id } => change(db, &id, out, "resumed", store::resume),
        PrincipalAction::Revoke { id } => change(db, &id, out, "revoked", store::revoke),
        PrincipalAction::Rotate { id } => {
            let id = full_id(&id);
            let Some(made) = db.with_conn(|c| store::rotate_key(c, &id))? else {
                bail!("no active agent {id}")
            };
            writeln!(
                out,
                "{} has a new key. The old one stopped working just now. Shown once. Put it where the agent reads it, never in a note or a chat:\n\n  {}\n",
                made.principal.id, made.key
            )?;
            Ok(())
        }
        PrincipalAction::Profile { id, profile } => {
            let id = full_id(&id);
            if db.with_conn(|c| store::set_profile(c, &id, &profile))? {
                writeln!(out, "{id} now uses the {profile} profile.")?;
                Ok(())
            } else {
                bail!("no active agent {id}")
            }
        }
    }
}

fn change(
    db: &hq_db::Database,
    id: &str,
    out: &mut dyn Write,
    word: &str,
    f: fn(&rusqlite::Connection, &str) -> Result<bool>,
) -> Result<()> {
    let id = full_id(id);
    if db.with_conn(|c| f(c, &id))? {
        writeln!(out, "{id} {word}.")?;
        Ok(())
    } else {
        let known = db.with_conn(|c| store::get(c, &id))?;
        match known {
            None => bail!("no agent {id}"),
            Some(p) => bail!("{id} is {} already, nothing changed", p.state),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(db: &hq_db::Database, action: PrincipalAction) -> Result<String> {
        let mut out = Vec::new();
        run_with_output(&HqConfig::default(), db, action, &mut out)?;
        Ok(String::from_utf8(out).unwrap())
    }

    fn add(db: &hq_db::Database, name: &str) -> Result<String> {
        run(
            db,
            PrincipalAction::Add {
                name: name.into(),
                vendor: "openai".into(),
                surface: "cli-local".into(),
                profile: "notes".into(),
            },
        )
    }

    #[test]
    fn add_prints_the_key_once_and_list_never_does() {
        let db = hq_db::Database::open_memory().unwrap();
        let shown = add(&db, "codex-laptop").unwrap();
        let key = shown
            .split_whitespace()
            .find(|w| w.starts_with(store::KEY_PREFIX))
            .expect("the key is printed")
            .to_string();
        let listed = run(&db, PrincipalAction::List).unwrap();
        assert!(listed.contains("pr_codex-laptop") && listed.contains("active"));
        assert!(!listed.contains(&key), "{listed}");
    }

    #[test]
    fn rotate_prints_a_new_key_once_and_the_old_one_stops() {
        let db = hq_db::Database::open_memory().unwrap();
        let first = add(&db, "x").unwrap();
        let old = first
            .split_whitespace()
            .find(|w| w.starts_with(store::KEY_PREFIX))
            .unwrap()
            .to_string();
        let shown = run(&db, PrincipalAction::Rotate { id: "x".into() }).unwrap();
        let new = shown
            .split_whitespace()
            .find(|w| w.starts_with(store::KEY_PREFIX))
            .expect("the new key is printed")
            .to_string();
        assert_ne!(new, old);
        db.with_conn(|c| {
            assert!(matches!(
                store::standing(c, &old)?,
                store::Standing::Unknown
            ));
            assert!(matches!(
                store::standing(c, &new)?,
                store::Standing::Active(_)
            ));
            Ok(())
        })
        .unwrap();
        assert!(!run(&db, PrincipalAction::List).unwrap().contains(&new));
        run(&db, PrincipalAction::Revoke { id: "x".into() }).unwrap();
        assert!(run(&db, PrincipalAction::Rotate { id: "x".into() }).is_err());
    }

    #[test]
    fn pause_resume_revoke_take_a_short_or_full_id_and_say_when_nothing_changed() {
        let db = hq_db::Database::open_memory().unwrap();
        add(&db, "x").unwrap();
        assert!(
            run(&db, PrincipalAction::Pause { id: "x".into() })
                .unwrap()
                .contains("paused")
        );
        let again = run(&db, PrincipalAction::Pause { id: "pr_x".into() }).unwrap_err();
        assert!(again.to_string().contains("paused already"), "{again}");
        run(&db, PrincipalAction::Resume { id: "x".into() }).unwrap();
        run(&db, PrincipalAction::Revoke { id: "x".into() }).unwrap();
        assert!(run(&db, PrincipalAction::Resume { id: "x".into() }).is_err());
        assert!(
            run(
                &db,
                PrincipalAction::Revoke {
                    id: "nobody".into()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn a_profile_change_is_checked() {
        let db = hq_db::Database::open_memory().unwrap();
        add(&db, "x").unwrap();
        run(
            &db,
            PrincipalAction::Profile {
                id: "x".into(),
                profile: "read".into(),
            },
        )
        .unwrap();
        assert!(
            run(
                &db,
                PrincipalAction::Profile {
                    id: "x".into(),
                    profile: "full".into()
                }
            )
            .is_err()
        );
    }
}
