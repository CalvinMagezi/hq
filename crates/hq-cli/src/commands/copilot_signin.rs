//! `hq copilot signin`: connect the Copilot seat from a terminal with a short code, the same
//! sign-in the phone and the web page offer. Works for a personal plan and for an organization's
//! seat; `--host name.ghe.com` is for an organization on GitHub Enterprise Cloud with data
//! residency.

use anyhow::{Result, bail};
use hq_core::config::HqConfig;
use hq_llm::copilot_signin::{self, Endpoints, Event, Failure, POLL_FLOOR, store};
use hq_tools::model_control::{prepare_copilot_link, store_and_commit_copilot_link};

fn fail(f: Failure) -> anyhow::Error {
    anyhow::anyhow!("{}\n{}", f.message(), f.next())
}

pub async fn signin(config: &HqConfig, host: Option<&str>) -> Result<()> {
    if config.profile.is_lite() && !config.lite.allow_unofficial_copilot {
        bail!(
            "this HQ runs the lite profile, which uses only GitHub's documented route for Copilot. \
             Sign in with `gh auth login`, then run `hq copilot link`."
        );
    }
    let ep = Endpoints::for_host(host).map_err(fail)?;
    let linked = copilot_signin::sign_in(&ep, POLL_FLOOR, |e| match e {
        Event::Code {
            user_code,
            verification_uri,
            expires_in,
        } => {
            println!(
                "Open {verification_uri} in a browser, sign in to GitHub, and enter this code:\n"
            );
            println!("    {user_code}\n");
            println!(
                "It works for {} minutes. Waiting for you to finish there...",
                expires_in / 60
            );
        }
        Event::Checking => println!("Code accepted. Checking the Copilot seat..."),
    })
    .await
    .map_err(fail)?;
    println!("{}", linked.seat.line());

    let prepared = prepare_copilot_link(&linked, &config.github_copilot.model_preference)
        .await
        .map_err(fail)?;
    let done =
        store_and_commit_copilot_link(&HqConfig::config_file_path(), &linked.token, &prepared)
            .map_err(fail)?;
    println!(
        "The sign-in is stored in {} (readable by you only).",
        store::token_path().display()
    );
    if done.changed_model {
        println!("HQ will answer with {}.", done.model);
    } else {
        println!("Kept your model choice: {}.", done.model);
    }
    Ok(())
}

pub async fn status(config: &HqConfig) -> Result<()> {
    let ep = copilot_signin::configured();
    let token = match hq_llm::CopilotProvider::resolve_raw_token().await {
        Ok(t) => t,
        Err(_) => {
            println!("Not connected. Run `hq copilot signin`.");
            return Ok(());
        }
    };
    match copilot_signin::check_seat(&ep, &token).await {
        Ok(seat) => {
            println!("{}", seat.line());
            if let Some(h) = ep.host_setting() {
                println!("GitHub address: {h}");
            }
            println!(
                "Model: {}",
                config
                    .backends
                    .backend(&config.backends.primary)
                    .and_then(|b| b.model.as_deref())
                    .unwrap_or("not chosen")
            );
            Ok(())
        }
        Err(f) => {
            println!("{}\n{}", f.message(), f.next());
            bail!("the Copilot seat is not working")
        }
    }
}

pub fn signout() -> Result<()> {
    if store::clear_stored()? {
        println!(
            "Removed the stored sign-in. A token in COPILOT_GITHUB_TOKEN, GH_TOKEN or `gh` is not touched."
        );
    } else {
        println!("There was no stored sign-in.");
    }
    Ok(())
}
