//! `hq join <link>`: the one command that takes a computer from "hq is installed" to "in your
//! HQ". The phone shows the link (Pair a device, Add a computer), this computer shows six digits,
//! and they are typed on the phone. Nothing is asked for on this computer, so a coding agent can
//! run it for the owner without being able to approve itself.
//!
//! It is `hq bridge join --setup` followed by the doctor's checks, so the person learns here, not
//! later, that HQ cannot reach the computer.

use super::bridge::{BridgeAction, NetArgs};
use anyhow::{Context, Result, bail};
use hq_core::config::HqConfig;
use hq_db::Database;
use std::time::Duration;

/// How long the services just installed get to start and answer before a check counts as failed.
const SETTLE: Duration = Duration::from_secs(30);

pub async fn run(config: &HqConfig, link: Option<String>, net: NetArgs) -> Result<()> {
    println!(
        "Joining this computer to your HQ. It shows six digits in a moment: type them on the phone \
         that gave you the link, within two minutes. Someone at this computer can read them out."
    );
    println!("A computer in your HQ can use all of it until you remove it on the phone.\n");
    let join = BridgeAction::Join {
        link,
        net,
        setup: true,
        no_setup: false,
    };
    super::bridge::run(config, join).await.context(
        "not joined. hq stays installed here: get a new link from the phone and run `hq join` again",
    )?;

    // Setup wrote the gate into the config, so it is read again.
    let config = HqConfig::load().context("reading the HQ config")?;
    let db = Database::open(&config.db_path())?;
    println!("\nChecking that HQ can reach this computer...");
    if !super::bridge_doctor::settle(&db, &config, SETTLE).await? {
        bail!(
            "joined, but not fully working yet: follow the fix above, then run `hq bridge doctor`"
        );
    }
    Ok(())
}
