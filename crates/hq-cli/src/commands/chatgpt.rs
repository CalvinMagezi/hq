//! `hq chatgpt`: connect a ChatGPT plan from a terminal, the same sign-in the phone and the web
//! page offer. The browser may be on this computer, in which case the sign-in finishes by itself,
//! or anywhere else, in which case the address it lands on is pasted here.

use std::io::BufRead;

use anyhow::{Result, bail};
use clap::Subcommand;
use hq_core::config::HqConfig;
use hq_llm::chatgpt::{self, Callback, Failure, Listener, Plan};
use hq_tools::model_control::chatgpt as model;

#[derive(Debug, Subcommand)]
pub enum ChatgptCmd {
    /// Sign in with ChatGPT and answer with the plan
    Signin {
        /// Keep the model HQ answers with now; only add ChatGPT to the list
        #[arg(long)]
        no_answer: bool,
        /// Use the plan only for your own messages, never for work HQ does on its own
        #[arg(long)]
        no_background: bool,
    },
    /// Whether a plan is connected and how HQ uses it
    Status,
    /// Forget the sign-in
    Signout,
    /// List the models the account offers, or pick one
    Model { name: Option<String> },
    /// Allow or stop use of the plan for work HQ does on its own (on or off)
    Background { setting: String },
}

fn fail(f: Failure) -> anyhow::Error {
    anyhow::anyhow!("{f}\n{}", f.next())
}

pub async fn run(config: &HqConfig, cmd: ChatgptCmd) -> Result<()> {
    let plan = Plan::default();
    let path = HqConfig::config_file_path();
    match cmd {
        ChatgptCmd::Signin {
            no_answer,
            no_background,
        } => signin(&plan, !no_answer, !no_background).await,
        ChatgptCmd::Status => {
            show(&model::status(config, &plan));
            Ok(())
        }
        ChatgptCmd::Signout => {
            let withdrawn = model::sign_out(&path, &plan).await?;
            println!("Signed out. HQ no longer uses your ChatGPT plan.");
            if !withdrawn {
                println!(
                    "OpenAI did not confirm it. You can also remove Agent HQ in ChatGPT's settings."
                );
            }
            Ok(())
        }
        ChatgptCmd::Model { name: None } => {
            for m in chatgpt::list_models(&plan).await.map_err(fail)? {
                println!("{}  {}", m.id, m.name);
            }
            Ok(())
        }
        ChatgptCmd::Model { name: Some(name) } => {
            let offered = chatgpt::list_models(&plan).await.map_err(fail)?;
            if !offered.iter().any(|m| m.id == name) {
                bail!(
                    "your plan does not list '{name}'. Run `hq chatgpt model` to see what it has."
                );
            }
            show(&model::update(&path, &plan, Some(&name), None, None).await?);
            Ok(())
        }
        ChatgptCmd::Background { setting } => {
            let on = match setting.as_str() {
                "on" => true,
                "off" => false,
                _ => bail!("say `on` or `off`"),
            };
            show(&model::update(&path, &plan, None, None, Some(on)).await?);
            Ok(())
        }
    }
}

fn show(status: &model::Status) {
    if !status.connected {
        println!("Not connected. Run `hq chatgpt signin`.");
        return;
    }
    if let Some(email) = &status.email {
        println!("Signed in as {email}");
    }
    println!("Model: {}", status.model.as_deref().unwrap_or("not chosen"));
    println!(
        "Answers your messages: {}",
        if status.answering { "yes" } else { "no" }
    );
    println!(
        "Used for work HQ does on its own: {}",
        if status.background { "yes" } else { "no" }
    );
    println!("Usage and limits: {}", chatgpt::USAGE_URL);
}

/// Lines typed here, on their own thread so a finished sign-in does not wait for one more.
fn pasted_lines() -> tokio::sync::mpsc::UnboundedReceiver<String> {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    rx
}

async fn signin(plan: &Plan, answer: bool, background: bool) -> Result<()> {
    let listener = Listener::open().await.map_err(fail)?;
    let pending = plan.begin(listener.port).map_err(fail)?;
    println!("Open this address in a browser and sign in to ChatGPT:\n");
    println!("{}\n", pending.authorize_url);
    println!(
        "If the browser is on this computer, that is all. If it is on another device, it ends on \
         a page that does not load: copy that page's address, paste it here and press Enter."
    );
    let mut lines = pasted_lines();
    let here = listener.callback(&pending);
    tokio::pin!(here);
    let mut typing = true;
    let finished = async {
        loop {
            let callback: Callback = tokio::select! {
                came_back = &mut here => came_back.map_err(fail)?,
                line = lines.recv(), if typing => match line {
                    Some(line) if line.trim().is_empty() => continue,
                    Some(line) => match chatgpt::parse_callback(&line) {
                        Ok(callback) => callback,
                        Err(e) => {
                            println!("{e}\n{}", e.next());
                            continue;
                        }
                    },
                    None => {
                        typing = false;
                        continue;
                    }
                },
            };
            match plan.finish(&pending, &callback).await {
                Ok(_) => return Ok(()),
                Err(e @ Failure::NotOurs) => println!("{e}\n{}", e.next()),
                Err(e) => return Err(fail(e)),
            }
        }
    };
    match tokio::time::timeout(std::time::Duration::from_secs(600), finished).await {
        Ok(done) => done?,
        Err(_) => return Err(fail(Failure::Expired)),
    }
    let status = model::commit(&HqConfig::config_file_path(), plan, answer, background)
        .await
        .map_err(fail)?;
    println!("\nChatGPT is connected.");
    show(&status);
    Ok(())
}
