//! `hq phone`: open HQ's web app on a phone from any network, through the owner's forwarder
//! (`docs/PHONE_WEB_APP.md`). `status` walks the whole chain and says the next thing to do, so
//! a person or an agent helping them never has to guess; `on` does every step that needs no
//! second person; `code` prints a fresh sign-in code.

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Subcommand};
use hq_core::config::{HqConfig, PHONE_APP_NAME, safe_write};
use hq_db::Database;
use hq_db::bridge as peers;
use hq_tools::{config_edit::commit, task_lifecycle_settings::edit_config_text};
use serde::Serialize;
use serde_json::{Value, json};
use serde_yaml::Value as Yaml;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// How long `on` waits for the public address to answer: the first certificate takes a moment,
/// and HQ itself takes a while to start on a small machine.
const WAIT_FOR_ADDRESS: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_secs(3);
const ASK_TIMEOUT: Duration = Duration::from_secs(10);
/// The services that run `hq bridge serve` when `scripts/install-hq.sh` set them up by hand;
/// restarted as they are, never doubled.
const HAND_MADE_BRIDGE: &str = "com.agent-hq.bridge";

/// The arguments of `hq phone`.
#[derive(Args, Debug)]
pub struct PhoneArgs {
    #[command(subcommand)]
    action: Option<PhoneAction>,
}

#[derive(Subcommand, Debug)]
pub enum PhoneAction {
    /// Check every link between the phone and this HQ, and say what to do next
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Switch the phone address on: sign-in, the forwarder, the bridge, then a QR code and a code
    On {
        /// The link the forwarder's owner gets from `hq edge invite`; only needed once
        #[arg(long)]
        link: Option<String>,
        /// Agree to Let's Encrypt's subscriber agreement, which getting a certificate needs
        #[arg(long)]
        agree_ca_terms: bool,
    },
    /// Print a fresh one-time code to sign a phone or other device in
    Code,
    /// Switch the phone address off (signed-in devices stay listed in Settings, Devices)
    Off,
}

pub async fn run(config: &HqConfig, PhoneArgs { action }: PhoneArgs) -> Result<()> {
    match action.unwrap_or(PhoneAction::Status { json: false }) {
        PhoneAction::Status { json } => status(config, json).await,
        PhoneAction::On {
            link,
            agree_ca_terms,
        } => on(config, link.as_deref(), agree_ca_terms).await,
        PhoneAction::Code => code(config).await,
        PhoneAction::Off => off(config).await,
    }
}

/// One link of the chain. `next` is what to do when it is not `ok`.
#[derive(Debug, Serialize)]
struct Step {
    name: &'static str,
    ok: bool,
    detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    next: Option<String>,
}

fn step(name: &'static str, ok: bool, detail: impl Into<String>, next: &str) -> Step {
    Step {
        name,
        ok,
        detail: detail.into(),
        next: (!ok).then(|| next.to_string()),
    }
}

/// `https://hq-<label>.<domain>`, from the edge's name for this device.
fn phone_url(edge: &peers::EdgeRecord) -> String {
    format!("https://{PHONE_APP_NAME}-{}", edge.hostname)
}

/// What can be told without asking anything over a network.
fn config_steps(config: &HqConfig, edge: Option<&peers::EdgeRecord>) -> Vec<Step> {
    let token = config
        .web_auth_token
        .as_deref()
        .is_some_and(|t| !t.trim().is_empty());
    let registered = match edge {
        Some(e) => format!("registered with the forwarder {}", e.domain),
        None => "not registered with a forwarder".into(),
    };
    let on = match (config.edge_apps.hq, config.edge_apps_settings(), edge) {
        (false, ..) => Err("the phone address is off".to_string()),
        (true, Err(why), _) => Err(why),
        (true, Ok(Some(set)), Some(e)) if set.domain != e.domain => Err(format!(
            "edge_apps.domain is {}, but this computer is registered with {}",
            set.domain, e.domain
        )),
        (true, ..) => Ok("the phone address is on".to_string()),
    };
    let (on_ok, on_detail) = match on {
        Ok(detail) => (true, detail),
        Err(detail) => (false, detail),
    };
    vec![
        step(
            "sign_in",
            token,
            if token {
                "HQ asks for a sign-in"
            } else {
                "HQ has no web token, so it asks nobody to sign in"
            },
            "run `hq phone on`",
        ),
        step(
            "forwarder",
            edge.is_some(),
            registered,
            "ask the forwarder's owner to run `hq edge invite` and send you the link (it works for \
             10 minutes), then run `hq phone on --link '<link>'` and read them the six digits",
        ),
        step("switched_on", on_ok, on_detail, "run `hq phone on`"),
    ]
}

/// A client for `url`. A loopback address never goes through a proxy from the environment.
fn http(url: &str) -> Result<reqwest::Client> {
    let mut client = reqwest::Client::builder().timeout(ASK_TIMEOUT);
    if url.starts_with("http://127.0.0.1:") {
        client = client.no_proxy();
    }
    Ok(client.build()?)
}

/// The id in `/api/hello`, which names one install of HQ.
async fn hello_id(base: &str) -> Option<String> {
    let answer = http(base)
        .ok()?
        .get(format!("{base}/api/hello"))
        .send()
        .await
        .ok()?;
    let body: Value = answer.error_for_status().ok()?.json().await.ok()?;
    body.get("hq_id")?.as_str().map(str::to_string)
}

async fn all_steps(config: &HqConfig) -> Result<(Vec<Step>, Option<String>)> {
    let db = Database::open(&config.db_path())?;
    let edge = peers::edge_get(&db)?;
    let mut steps = config_steps(config, edge.as_ref());

    let local = hello_id(&format!("http://127.0.0.1:{}", config.ws_port)).await;
    steps.push(step(
        "hq_running",
        local.is_some(),
        if local.is_some() {
            "HQ is running on this computer"
        } else {
            "HQ does not answer on this computer"
        },
        "start it with `hq service install` (keeps it running) or `hq start all`",
    ));
    let door = hello_id(&format!(
        "http://127.0.0.1:{}",
        config.edge_apps.phone_door_port()
    ))
    .await;
    let ours = door.is_some() && door == local;
    steps.push(step(
        "phone_door",
        ours,
        match (ours, door.is_some()) {
            (true, _) => "HQ's phone door is open",
            (false, true) => "another program, or another HQ, holds the phone door's port",
            (false, false) => "HQ's phone door is closed",
        },
        "restart HQ (quit and reopen the HQ app, or `hq restart`) so it reads the new settings, \
         and check `hq logs` for 'phone door'; if the port is taken, set edge_apps.hq_port to a \
         free one",
    ));

    let url = edge.as_ref().filter(|_| config.edge_apps.hq).map(phone_url);
    let public = match &url {
        Some(url) => hello_id(url).await,
        None => None,
    };
    let reachable = public.is_some() && public == local;
    steps.push(step(
        "from_outside",
        reachable,
        match (&url, reachable) {
            (Some(url), true) => format!("{url} reaches this HQ"),
            (Some(url), false) => format!("{url} does not reach this HQ yet"),
            (None, _) => "no address yet".into(),
        },
        "keep this computer awake and online, check that the bridge runs (`hq phone on` installs \
         it; if HQ's desktop app has Devices switched on, switch that off), and give a new \
         certificate a minute; `hq bridge doctor` and ~/Library/Logs/hq-bridge.log say more",
    ));
    Ok((steps, url))
}

fn print_steps(steps: &[Step], url: Option<&str>) {
    for s in steps {
        println!("{} {}", if s.ok { "✓" } else { "✗" }, s.detail);
    }
    match (steps.iter().find(|s| !s.ok), url) {
        (Some(failed), _) => {
            if let Some(next) = &failed.next {
                println!("\nNext: {next}");
            }
        }
        (None, Some(url)) => println!("\nReady: {url}"),
        (None, None) => {}
    }
}

async fn status(config: &HqConfig, as_json: bool) -> Result<()> {
    let (steps, url) = all_steps(config).await?;
    let ready = steps.iter().all(|s| s.ok);
    if as_json {
        println!(
            "{}",
            serde_json::to_string_pretty(&json!({"ready": ready, "url": url, "steps": steps}))?
        );
        return Ok(());
    }
    print_steps(&steps, url.as_deref());
    Ok(())
}

/// Sets `changes` in the config file, keeping everything else (comments included) as it is.
fn write_config(changes: &[(&'static [&'static str], String, Yaml)]) -> Result<()> {
    let path = HqConfig::config_file_path();
    let (content, _held) = safe_write::open_for_edit(&path)?;
    let text = edit_config_text(&content, changes)?;
    commit(&path, &text).map(drop)
}

fn flag(path: &'static [&'static str], on: bool) -> (&'static [&'static str], String, Yaml) {
    (path, on.to_string(), Yaml::Bool(on))
}

fn text(path: &'static [&'static str], value: &str) -> (&'static [&'static str], String, Yaml) {
    (
        path,
        format!("\"{value}\""),
        Yaml::String(value.to_string()),
    )
}

/// A fresh web token: 64 hex characters.
fn new_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

fn agreed(config: &HqConfig, flag: bool) -> Result<bool> {
    if flag || config.edge_apps.agree_to_ca_terms {
        return Ok(true);
    }
    if !std::io::stdin().is_terminal() {
        bail!(
            "getting a certificate accepts Let's Encrypt's subscriber agreement \
             (https://letsencrypt.org/repository/); ask the owner, then run this with \
             --agree-ca-terms"
        );
    }
    print!(
        "A certificate comes from Let's Encrypt, under its subscriber agreement \
         (https://letsencrypt.org/repository/). Agree? [y/N] "
    );
    std::io::stdout().flush()?;
    let mut answer = String::new();
    std::io::stdin().read_line(&mut answer)?;
    Ok(matches!(answer.trim(), "y" | "Y" | "yes"))
}

/// Whether the app list with HQ's own app added can still be served. An invalid one would stop
/// the bridge serving every app, so it is refused before anything is written.
fn servable(config: &HqConfig, domain: &str) -> Result<()> {
    let mut next = config.clone();
    next.edge_apps.domain = Some(domain.to_string());
    next.edge_apps.agree_to_ca_terms = true;
    next.edge_apps.hq = true;
    next.edge_apps_settings()
        .map_err(|why| anyhow!("nothing was changed: {why}"))?;
    Ok(())
}

/// The bridge service set up here, ours or the hand-made one, with the file that defines it.
fn installed_bridge() -> Result<Option<(&'static str, PathBuf)>> {
    let home = super::host_install::home()?;
    let (dir, names): (&str, &[&'static str]) = if cfg!(target_os = "macos") {
        (
            "Library/LaunchAgents",
            &[HAND_MADE_BRIDGE, super::bridge_setup::SERVE_LABEL],
        )
    } else {
        (".config/systemd/user", &[super::bridge_setup::SERVE_UNIT])
    };
    Ok(names.iter().find_map(|name| {
        let file = if cfg!(target_os = "macos") {
            home.join(dir).join(format!("{name}.plist"))
        } else {
            home.join(dir).join(name)
        };
        file.exists().then_some((*name, file))
    }))
}

/// Restarts the bridge so it reads the app list again, or installs it as a login service. A
/// service already there is restarted as it is: its relay and door settings are the owner's.
fn ensure_bridge() -> Result<()> {
    let Some((name, file)) = installed_bridge()? else {
        let path = super::bridge_setup::install_serve("auto")
            .context("could not keep the bridge running as a service")?;
        println!("The bridge runs as a service ({}).", path.display());
        return Ok(());
    };
    if cfg!(target_os = "macos") {
        let domain = super::host_install::user_domain()?;
        super::host_install::reload_launch_agent(&domain, name, &file)?;
    } else {
        super::host_install::run("systemctl", &["--user", "enable", name])?;
        super::host_install::run("systemctl", &["--user", "restart", name])?;
    }
    println!("Restarted the bridge service ({name}).");
    Ok(())
}

async fn restart_hq() -> Result<()> {
    if !super::service::restart_running("all").await? {
        println!(
            "HQ is not run by a service here. Restart it now: quit the HQ app and open it again, \
             or run `hq restart` if you do not use the app."
        );
    }
    Ok(())
}

async fn on(config: &HqConfig, link: Option<&str>, agree_ca_terms: bool) -> Result<()> {
    if config.profile.is_lite() {
        bail!("the phone address is not part of HQ Lite");
    }
    let db = Database::open(&config.db_path())?;
    let mut edge = peers::edge_get(&db)?;
    if edge.is_none() {
        let Some(link) = link else {
            print_steps(&config_steps(config, None), None);
            bail!("this computer is not registered with a forwarder yet");
        };
        let net = super::bridge::NetArgs::default();
        super::bridge::register(&net, db.clone(), link, false, false).await?;
        edge = peers::edge_get(&db)?;
    }
    let edge = edge.ok_or_else(|| anyhow!("the forwarder did not record this computer"))?;
    if !config.edge_apps.apps.is_empty()
        && config.edge_apps.domain.as_deref() != Some(edge.domain.as_str())
    {
        bail!(
            "edge_apps already serves apps under another domain than {}",
            edge.domain
        );
    }
    if !agreed(config, agree_ca_terms)? {
        bail!("without the agreement no certificate can be had, so nothing was changed");
    }

    servable(config, &edge.domain)?;

    let mut changes = Vec::new();
    let has_token = config
        .web_auth_token
        .as_deref()
        .is_some_and(|t| !t.trim().is_empty());
    if !has_token {
        changes.push(text(&["web_auth_token"], &new_token()));
    }
    changes.push(text(&["edge_apps", "domain"], &edge.domain));
    changes.push(flag(&["edge_apps", "agree_to_ca_terms"], true));
    changes.push(flag(&["edge_apps", "hq"], true));
    write_config(&changes)?;
    if !has_token {
        println!(
            "HQ now asks for a sign-in, on this computer too: `hq web link` prints a link for its \
             own browser."
        );
    }

    restart_hq().await?;
    ensure_bridge()?;

    let url = phone_url(&edge);
    println!("Waiting for {url} to answer…");
    let config = HqConfig::load().context("reading the new settings")?;
    let started = Instant::now();
    loop {
        let (steps, _) = all_steps(&config).await?;
        if steps.iter().all(|s| s.ok) {
            break;
        }
        if started.elapsed() >= WAIT_FOR_ADDRESS {
            print_steps(&steps, Some(&url));
            bail!("not ready yet; `hq phone status` checks again");
        }
        tokio::time::sleep(POLL).await;
    }

    println!("\nReady. On the iPhone:\n");
    if let Some(qr) = hq_bridge::qr::render(&url) {
        println!("{qr}");
    }
    println!(
        "  1. Scan this with the camera (or open {url} in Safari).\n  2. Tap Share, then Add to \
         Home Screen.\n  3. Open HQ from the Home Screen. It keeps its own sign-in, so sign in \
         there and not in Safari.\n  4. Type the code below into the Sign in to HQ box.\n"
    );
    code(&config).await
}

async fn code(config: &HqConfig) -> Result<()> {
    let token = config
        .web_auth_token
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| anyhow!("HQ has no web token yet; run `hq phone on`"))?;
    let url = format!("http://127.0.0.1:{}/api/auth/device-code", config.ws_port);
    let answer = http(&url)?
        .post(&url)
        .bearer_auth(token)
        .header("x-hq-client", "cli")
        .send()
        .await
        .context("HQ does not answer on this computer; start it first")?;
    if answer.status() == reqwest::StatusCode::UNAUTHORIZED {
        bail!(
            "the web token was signed out from Settings; on a signed-in device open Settings, \
             Devices, Sign in another device"
        );
    }
    let body: Value = answer.error_for_status()?.json().await?;
    let code = body["code"]
        .as_str()
        .ok_or_else(|| anyhow!("HQ answered without a code"))?;
    println!("Sign-in code: {code}   (works once, for 10 minutes; `hq phone code` makes another)");
    Ok(())
}

async fn off(config: &HqConfig) -> Result<()> {
    if !config.edge_apps.hq {
        println!("The phone address is already off.");
        return Ok(());
    }
    write_config(&[flag(&["edge_apps", "hq"], false)])?;
    restart_hq().await?;
    // The bridge reads its names at start: until then it still pipes the public name to the port.
    if installed_bridge()?.is_some() {
        ensure_bridge()?;
    } else {
        println!("If you run `hq bridge serve` yourself, restart it now.");
    }
    println!(
        "The phone address is off. Devices that signed in are still listed in Settings, Devices; \
         sign out any you no longer want."
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge() -> peers::EdgeRecord {
        peers::EdgeRecord {
            id: "a".repeat(64),
            domain: "edge.example.com".into(),
            hostname: "0123456789abcdef.edge.example.com".into(),
            relay: None,
            registered_at: 0,
        }
    }

    fn config(yaml: &str) -> HqConfig {
        let mut config = HqConfig::default();
        if let Some(rest) = yaml.strip_prefix("token\n") {
            config.web_auth_token = Some("example-web-token".into());
            config.edge_apps = serde_yaml::from_str(rest).unwrap();
        } else {
            config.edge_apps = serde_yaml::from_str(yaml).unwrap();
        }
        config
    }

    fn failed(steps: &[Step]) -> Vec<&'static str> {
        steps.iter().filter(|s| !s.ok).map(|s| s.name).collect()
    }

    #[test]
    fn the_address_is_the_hq_app_under_this_devices_name() {
        assert_eq!(
            phone_url(&edge()),
            "https://hq-0123456789abcdef.edge.example.com"
        );
    }

    #[test]
    fn each_missing_link_is_named_in_order() {
        assert_eq!(
            failed(&config_steps(&config("{}"), None)),
            ["sign_in", "forwarder", "switched_on"]
        );
        let on = "token\ndomain: edge.example.com\nagree_to_ca_terms: true\nhq: true\n";
        assert!(failed(&config_steps(&config(on), Some(&edge()))).is_empty());
        let elsewhere = on.replace("edge.example.com", "other.example.com");
        assert_eq!(
            failed(&config_steps(&config(&elsewhere), Some(&edge()))),
            ["switched_on"]
        );
        let not_agreed = "token\ndomain: edge.example.com\nhq: true\n";
        assert_eq!(
            failed(&config_steps(&config(not_agreed), Some(&edge()))),
            ["switched_on"]
        );
    }

    #[test]
    fn an_app_list_that_could_not_be_served_is_refused_before_anything_is_written() {
        assert!(servable(&config("{}"), "edge.example.com").is_ok());
        let taken = config("apps:\n  hq:\n    port: 8088\n");
        let why = servable(&taken, "edge.example.com")
            .unwrap_err()
            .to_string();
        assert!(why.starts_with("nothing was changed"), "{why}");
    }

    #[test]
    fn the_switch_is_written_without_disturbing_the_rest() {
        let before = "# my notes\nws_port: 5678\n";
        let changes = [
            text(&["edge_apps", "domain"], "edge.example.com"),
            flag(&["edge_apps", "agree_to_ca_terms"], true),
            flag(&["edge_apps", "hq"], true),
        ];
        let after = edit_config_text(before, &changes).unwrap();
        assert!(after.starts_with(before), "{after}");
        let read: HqConfig = serde_yaml::from_str::<serde_yaml::Value>(&after)
            .map(|v| serde_yaml::from_value(v["edge_apps"].clone()).unwrap())
            .map(|edge_apps| HqConfig {
                edge_apps,
                ..HqConfig::default()
            })
            .unwrap();
        assert!(read.edge_apps.hq);
        assert_eq!(read.edge_apps.domain.as_deref(), Some("edge.example.com"));
    }
}
