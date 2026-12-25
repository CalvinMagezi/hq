//! `hq lockbox`: the owner's keys on this machine, from a terminal (`docs/security/LOCKBOX.md`).
//!
//! It works on the Lockbox of the machine it is typed on. When HQ itself runs on another device,
//! the phone say, a key is put in from the app instead.

use anyhow::{Result, bail};
use clap::Subcommand;

#[derive(Subcommand)]
pub enum LockboxAction {
    /// Put a key in: you type it, and it is not shown
    Add {
        /// Short name HQ calls it by (lowercase letters, digits, '_' and '-')
        name: String,
        /// A site it may be sent to, whole, like https://api.example.com. Repeat for more
        #[arg(long = "site", required = true)]
        sites: Vec<String>,
        /// What you call it, shown on cards
        #[arg(long, default_value = "")]
        label: String,
        /// How the service takes it: bearer, basic, header:<name>, or typed for a website login
        #[arg(long, default_value = "bearer")]
        send: String,
        /// Take the place of one that is there
        #[arg(long)]
        replace: bool,
    },
    /// Bring in website logins from the file a password manager exported (CSV). They start switched
    /// off; banks, mobile money and your Google account are left out
    Import { file: std::path::PathBuf },
    /// What is in it: names and sites, never a value
    List,
    /// What was used, when and by whom
    Uses,
    /// Take a key out for good
    Remove { name: String },
    /// Let HQ use a key again
    On { name: String },
    /// Keep a key but let nobody use it
    Off { name: String },
    /// Shut the whole Lockbox
    Shut,
    /// Open it again after `shut` or Stop everything
    Open,
    /// Run a program with a one-hour pass to your Google account, such as `hq lockbox run -- gws
    /// drive files list`. The pass can only look
    Run {
        /// Which Google sign-in, when there are several
        #[arg(long, default_value = "")]
        account: String,
        /// The variable the program reads its pass from
        #[arg(long = "env", default_value = "GOOGLE_WORKSPACE_CLI_TOKEN")]
        variable: String,
        /// The program and its words, after `--`
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
}

#[cfg(not(unix))]
pub fn run(_action: LockboxAction) -> Result<()> {
    bail!("hq lockbox works on macOS and Linux")
}

#[cfg(unix)]
pub fn run(action: LockboxAction) -> Result<()> {
    use hq_lockbox::{LeftOut, SendAs, check_name, parse_origin};
    use hq_tools::secret_intake::LockboxTarget;
    let lockbox = hq_lockbox::installed()?;
    match action {
        LockboxAction::Add {
            name,
            sites,
            label,
            send,
            replace,
        } => {
            // Everything that can be wrong is said before a key is typed.
            check_name(&name)?;
            let send_as = SendAs::parse(&send)?;
            for s in &sites {
                parse_origin(s)?;
            }
            if !replace && lockbox.meta(&name).is_ok() {
                bail!(
                    "{name:?} is already in the Lockbox; add --replace to put a new key in its place"
                );
            }
            let mut typed = Vec::new();
            for (field, words) in send_as.fields() {
                let value = super::browser_login::prompt(&format!("{words} (not shown): "), true)?;
                typed.push((*field, zeroize::Zeroizing::new(value)));
            }
            let values: Vec<(&str, &str)> = typed.iter().map(|(f, v)| (*f, v.as_str())).collect();
            LockboxTarget {
                name: name.clone(),
                label,
                sites,
                send_as,
                replaces: replace,
                account: None,
                more: Vec::new(),
            }
            .store(&lockbox, &values)?;
            let meta = lockbox.meta(&name)?;
            println!("{} is in the Lockbox on this computer.", meta.label);
            for o in &meta.origins {
                println!("  used only at {o}");
            }
        }
        LockboxAction::Import { file } => {
            let text = zeroize::Zeroizing::new(std::fs::read_to_string(&file)?);
            let export = hq_lockbox::read_export(&text)?;
            let done = lockbox.import(&export.logins)?;
            println!(
                "{} added, {} updated, {} already here. Each new one is off until you switch it on: \
                 hq lockbox on <name>",
                done.added, done.changed, done.same
            );
            for (site, why) in &export.left_out {
                let why = match why {
                    LeftOut::Money => "banks and payments stay with you",
                    LeftOut::Google => "your Google account stays with you",
                    LeftOut::NotASite => "not a website HQ can sign in to",
                    LeftOut::Incomplete => "no account name, or no password worth keeping",
                };
                println!("  left out {site}: {why}");
            }
            println!(
                "{} holds your passwords in plain text. Delete it now.",
                file.display()
            );
        }
        LockboxAction::List => {
            let items = lockbox.list();
            if items.is_empty() {
                println!("The Lockbox on this computer is empty.");
            }
            let accounts = lockbox.accounts_for_owner().unwrap_or_default();
            for m in items {
                let whose = accounts
                    .get(&m.name)
                    .map(|a| format!(" ({a})"))
                    .unwrap_or_default();
                println!(
                    "{}{}: {}{whose}, {}",
                    m.name,
                    if m.on { "" } else { " (off)" },
                    m.label,
                    m.origins.join(" ")
                );
            }
            if let Some(why) = lockbox.trouble() {
                println!("Not usable now: {why}.");
            }
        }
        LockboxAction::Uses => {
            for u in lockbox.uses(100) {
                let when = chrono::DateTime::from_timestamp(u.at, 0)
                    .map(|t| {
                        t.with_timezone(&chrono::Local)
                            .format("%Y-%m-%d %H:%M")
                            .to_string()
                    })
                    .unwrap_or_default();
                println!(
                    "{when}  {}  {}  {}{}",
                    u.item,
                    u.who,
                    u.what,
                    if u.ok { "" } else { "  (refused)" }
                );
            }
        }
        LockboxAction::Remove { name } => {
            lockbox.remove(&name)?;
            println!(
                "{name} is out of the Lockbox. The key itself still works until you end it at its service."
            );
        }
        LockboxAction::On { name } => {
            lockbox.set_on(&name, true)?;
            println!("HQ may use {name}.");
        }
        LockboxAction::Off { name } => {
            lockbox.set_on(&name, false)?;
            println!("Nobody uses {name} until you switch it on.");
        }
        LockboxAction::Shut => {
            lockbox.freeze()?;
            println!("The Lockbox is shut.");
        }
        LockboxAction::Run { .. } => bail!("run by `lockbox_run`"),
        LockboxAction::Open => {
            lockbox.unfreeze()?;
            println!("The Lockbox is open.");
        }
    }
    Ok(())
}
