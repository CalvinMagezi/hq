//! `hq browser login add|list|remove`: the owner's saved logins for the `browser` tool.
//!
//! The owner types every value here, on this computer. A model never creates or changes a login
//! (`docs/plans/browser-credentials.md`). The password is read with no echo and is never printed.

use anyhow::{Result, bail};
use clap::Subcommand;

#[derive(Subcommand)]
pub enum BrowserAction {
    /// Saved logins HQ may type into your own Chrome after you approve each use
    #[command(subcommand)]
    Login(LoginAction),
}

#[derive(Subcommand)]
pub enum LoginAction {
    /// Save a login: you type the site list, the account name and the password
    Add {
        /// Short name HQ refers to it by (lowercase letters, digits, underscores)
        name: String,
        /// What you call it, shown on the approval card (for example "Acme admin")
        #[arg(long)]
        label: String,
        /// A site it may be typed on, whole, like https://app.example.com. Repeat for more
        #[arg(long = "origin", required = true)]
        origins: Vec<String>,
    },
    /// List saved logins: names, labels and sites, never a value
    List,
    /// Forget a saved login
    Remove { name: String },
}

#[cfg(unix)]
pub fn run(action: BrowserAction) -> Result<()> {
    use hq_host::browser_logins::{Logins, NewLogin, default_index_path};
    let BrowserAction::Login(action) = action;
    let vault = hq_host::secret_targets::system_vault().map_err(|e| anyhow::anyhow!("{e}"))?;
    let logins = Logins::new(
        vault.as_ref(),
        default_index_path(&hq_core::config::HqConfig::hq_dir()),
    );
    match action {
        LoginAction::Add {
            name,
            label,
            origins,
        } => {
            // Refuse a bad name or site before asking for anything to type.
            hq_host::browser_logins::check_name(&name).map_err(|e| anyhow::anyhow!("{e}"))?;
            for o in &origins {
                hq_host::browser_logins::parse_origin(o).map_err(|e| anyhow::anyhow!("{e}"))?;
            }
            let username = prompt("Account name (shown nowhere, typed into the site): ", false)?;
            let password = prompt("Password (not shown): ", true)?;
            let again = prompt("Password again: ", true)?;
            if password != again {
                bail!("the two passwords differ; nothing was saved");
            }
            let entry = logins
                .add(&NewLogin {
                    name: &name,
                    label: &label,
                    origins: &origins,
                    username: username.trim(),
                    password: &password,
                })
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            println!("Saved login {} ({}).", entry.name, entry.label);
            for o in &entry.origins {
                println!("  may be typed on {o}");
            }
            println!("HQ asks you on a card each time it wants to use it.");
            Ok(())
        }
        LoginAction::List => {
            let all = logins.list().map_err(|e| anyhow::anyhow!("{e}"))?;
            if all.is_empty() {
                println!(
                    "No saved logins. Add one with: hq browser login add <name> --label <text> --origin <https://site>"
                );
            }
            for e in all {
                println!("{}  {}", e.name, e.label);
                for o in e.origins {
                    println!("    {o}");
                }
            }
            Ok(())
        }
        LoginAction::Remove { name } => {
            if logins.remove(&name).map_err(|e| anyhow::anyhow!("{e}"))? {
                println!("Forgot login {name}.");
            } else {
                println!("No saved login named {name}.");
            }
            Ok(())
        }
    }
}

#[cfg(unix)]
pub(super) fn prompt(text: &str, hidden: bool) -> Result<String> {
    use std::io::{self, IsTerminal, Write};
    if !io::stdin().is_terminal() {
        bail!("this asks for a password: run it in a terminal, not from a pipe or a script");
    }
    print!("{text}");
    io::stdout().flush()?;
    let typed = if hidden {
        rpassword::read_password()?
    } else {
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        line
    };
    if hidden {
        println!();
    }
    Ok(typed.trim_end_matches(['\r', '\n']).to_string())
}

#[cfg(not(unix))]
pub fn run(_action: BrowserAction) -> Result<()> {
    bail!("hq browser is only supported on Unix platforms")
}
