//! `hq provision`: someone the person trusts hands this install model access, so a person with
//! no card to pay a model provider can still start HQ. The giver runs `give` on their machine and
//! shows a one-time QR code; the person runs `receive` and reads the six digits on their screen
//! out to the giver, who types them. Only then is the key sent, and it is tested before it is
//! stored, exactly as first-run setup stores a key. How to use it: `docs/FIRST_RUN.md`,
//! "Set up by someone you trust"; the protocol: `docs/security/PAIRING.md`, section 18.

use anyhow::{Result, anyhow, bail};
use clap::Subcommand;
use hq_bridge::{
    Ticket, Tuning,
    code::printable,
    provision::{self, Net, ProvisionPayload, Received},
    qr,
};
use hq_core::config::HqConfig;
use hq_core::setup_provider::{KeyedProviders, SetupProvider, first_key_patch};
use hq_llm::key_check::{scrub_key, try_key};
use std::{net::SocketAddr, path::Path, time::Duration};

const DEFAULT_BIND: &str = "0.0.0.0:0";
const DEFAULT_TTL_SECS: u64 = 300;
const MIN_TTL_SECS: u64 = 10;
const MAX_TTL_SECS: u64 = 3_600;
const SHOWN_CHARS: usize = 120;

#[derive(Subcommand)]
pub enum ProvisionAction {
    /// Hand model access to someone else's HQ: shows a one-time QR code, sends the key only after
    /// you type the six digits their screen shows. Give a key with its own spending limit.
    Give {
        /// openrouter, anthropic or google
        #[arg(long, default_value = "openrouter")]
        provider: String,
        /// Read the key from this environment variable. Without it, the key is asked for and not
        /// shown as it is typed. Never pass a key as an argument: it would land in shell history.
        #[arg(long, value_name = "VAR")]
        key_from_env: Option<String>,
        /// The model they start on (default: the provider's low-cost model)
        #[arg(long)]
        model: Option<String>,
        /// The name their screen shows the access came from
        #[arg(long)]
        name: Option<String>,
        /// How the two machines find each other besides a direct path: none (the default),
        /// default (n0's public relays) or a relay URL
        #[arg(long, default_value = "none")]
        relay: String,
        /// How long the code stays open, in seconds
        #[arg(long, default_value_t = DEFAULT_TTL_SECS)]
        ttl: u64,
    },
    /// Receive model access from someone you trust: scan or paste their code, read them the six
    /// digits, and the key is tested and stored. Refused when this HQ already has a key.
    Receive {
        /// The link from their screen (`hqpair://...`); asked for when left out
        link: Option<String>,
        /// What the giver's screen calls this device
        #[arg(long)]
        name: Option<String>,
        /// none (the default), default (n0's public relays) or a relay URL
        #[arg(long, default_value = "none")]
        relay: String,
    },
}

pub async fn run(action: ProvisionAction) -> Result<()> {
    match action {
        ProvisionAction::Give {
            provider,
            key_from_env,
            model,
            name,
            relay,
            ttl,
        } => give(&provider, key_from_env, model, name, &relay, ttl).await,
        ProvisionAction::Receive { link, name, relay } => receive(link, name, &relay).await,
    }
}

fn machine_name(name: Option<String>) -> String {
    name.unwrap_or_else(|| std::env::var("HOSTNAME").unwrap_or_else(|_| "hq".to_string()))
}

fn net(relay: &str, ttl: Duration) -> Result<Net> {
    let relay = super::bridge::relay_mode(relay)?;
    Ok(Net {
        bind: vec![DEFAULT_BIND.parse::<SocketAddr>()?],
        // With no relay the other side reaches the code only by the addresses in it.
        with_addrs: matches!(relay, hq_bridge::RelayMode::Disabled),
        relay,
        tuning: Tuning {
            ttl,
            ..Tuning::default()
        },
    })
}

fn read_key(from_env: Option<String>) -> Result<String> {
    if let Some(var) = from_env {
        return std::env::var(&var).map_err(|_| anyhow!("{var} is not set"));
    }
    use std::io::Write;
    print!("Paste the key to hand over (it is not shown): ");
    std::io::stdout().flush()?;
    Ok(rpassword::read_password()?)
}

async fn give(
    provider: &str,
    key_from_env: Option<String>,
    model: Option<String>,
    name: Option<String>,
    relay: &str,
    ttl: u64,
) -> Result<()> {
    let provider: SetupProvider = provider.parse().map_err(|e: String| anyhow!(e))?;
    let ttl = Duration::from_secs(ttl.clamp(MIN_TTL_SECS, MAX_TTL_SECS));
    let key = read_key(key_from_env)?;
    let payload = ProvisionPayload::new(provider, &key, model)?;
    println!("Checking the key with the provider...");
    if let Err(e) = try_key(provider, &payload.api_key).await {
        bail!(
            "the provider did not accept that key: {}",
            scrub_key(&e, &payload.api_key)
        );
    }
    let (mut open, registrar) =
        provision::open_gift(payload, &machine_name(name), net(relay, ttl)?).await?;
    let link = open.ticket.link();
    println!(
        "\nOn the other device run `hq provision receive` and scan this, or give it the text below ({} s, one use):\n",
        ttl.as_secs()
    );
    if let Some(art) = qr::render(&link) {
        println!("{art}");
    }
    println!("{link}\n");
    let request = tokio::select! {
        request = open.requests.recv() => request,
        _ = tokio::signal::ctrl_c() => None,
    };
    let Some(request) = request else {
        println!("Nothing was handed over: the code ended.");
        return Ok(());
    };
    println!(
        "\"{}\" asks for model access.",
        printable(&request.name, SHOWN_CHARS)
    );
    let accept = super::bridge_input::typed_digits_match(&request.sas).await;
    if request.decide.send(accept).is_err() {
        println!("Too late: the other device gave up waiting. Nothing was handed over.");
    }
    tokio::select! {
        _ = open.closed() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
    if registrar.handed_over() {
        println!(
            "Handed over. Its use is billed to this key: watch or cap its spending at the provider."
        );
    } else {
        println!("Nothing was handed over.");
    }
    Ok(())
}

async fn receive(link: Option<String>, name: Option<String>, relay: &str) -> Result<()> {
    let path = HqConfig::config_file_path();
    // Checked before the giver spends a code on an install that would refuse it.
    if already_keyed(&path, |n| std::env::var(n).ok())? {
        bail!("{ALREADY_KEYED}");
    }
    let ticket = Ticket::parse(&super::bridge_input::read_link(link)?)?;
    let got = provision::receive(
        &ticket,
        &machine_name(name),
        &net(relay, Duration::from_secs(MAX_TTL_SECS))?,
        |sas| println!("Digits: {sas}   (read them to the person giving access; they type them)"),
    )
    .await?;
    let (from, payload) = match got {
        Received::Given { from, payload } => (from, payload),
        Received::Refused(why) => {
            bail!("refused: {why}. Ask the other side for a new pairing and try again")
        }
        Received::Declined => {
            bail!("the other machine did not accept; ask them to try the pairing again")
        }
    };
    println!(
        "Received model access from \"{}\". Checking it...",
        printable(&from, SHOWN_CHARS)
    );
    let saved = store(&path, payload, |n| std::env::var(n).ok(), try_key_boxed).await?;
    println!(
        "HQ is ready to think, on {}. Restart HQ if it is running.",
        saved.default_model
    );
    Ok(())
}

const ALREADY_KEYED: &str = "this HQ already has a model key; nothing was changed (replace it in Settings or with `hq env`)";

/// Whether the config at `path`, or the provider variables, already give HQ a model.
fn already_keyed(path: &Path, env: impl Fn(&str) -> Option<String>) -> Result<bool> {
    let config = HqConfig::load_from_path(path)?;
    let keyed = KeyedProviders::of(&config, env);
    Ok(keyed.openrouter || keyed.anthropic || keyed.google || !config.providers.is_empty())
}

fn try_key_boxed(
    provider: SetupProvider,
    key: String,
) -> std::pin::Pin<Box<dyn Future<Output = Result<(), String>> + Send>> {
    Box::pin(async move { try_key(provider, &key).await })
}

/// Tests the key, then stores it the way first-run setup does: a stock default model moves to
/// the giver's model (or the provider's low-cost one), the file stays private. A key that fails
/// the test, or an install that already has one, leaves the config untouched.
async fn store<F>(
    path: &Path,
    payload: ProvisionPayload,
    env: impl Fn(&str) -> Option<String>,
    test: impl FnOnce(SetupProvider, String) -> F,
) -> Result<HqConfig>
where
    F: Future<Output = Result<(), String>>,
{
    if already_keyed(path, &env)? {
        bail!("{ALREADY_KEYED}");
    }
    let ProvisionPayload {
        provider,
        api_key,
        default_model,
    } = payload;
    if let Err(e) = test(provider, api_key.clone()).await {
        bail!(
            "the provider did not accept the key you were given, so nothing was stored: {}",
            scrub_key(&e, &api_key)
        );
    }
    HqConfig::save_patch_to_path(path, |c| {
        let before = c.default_model.clone();
        first_key_patch(c, provider, api_key);
        if c.default_model != before
            && let Some(model) = default_model
        {
            c.default_model = model;
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "sk-or-v1-given";

    fn no_env(_: &str) -> Option<String> {
        None
    }

    fn payload(model: Option<&str>) -> ProvisionPayload {
        ProvisionPayload::new(SetupProvider::OpenRouter, KEY, model.map(Into::into)).unwrap()
    }

    async fn accepts(_: SetupProvider, _: String) -> Result<(), String> {
        Ok(())
    }

    #[tokio::test]
    async fn a_good_key_is_stored_private_on_the_givers_model() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let saved = store(&path, payload(Some("openai/gpt-6-luna")), no_env, accepts)
            .await
            .unwrap();
        assert_eq!(saved.openrouter_api_key.as_deref(), Some(KEY));
        assert_eq!(saved.default_model, "openai/gpt-6-luna");
        let read = HqConfig::load_from_path(&path).unwrap();
        assert_eq!(read.openrouter_api_key.as_deref(), Some(KEY));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[tokio::test]
    async fn without_a_model_it_starts_on_the_low_cost_one_and_a_chosen_model_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let saved = store(&path, payload(None), no_env, accepts).await.unwrap();
        assert_eq!(saved.default_model, SetupProvider::OpenRouter.cheap_model());

        std::fs::write(&path, "default_model: my/own-model\n").unwrap();
        let saved = store(&path, payload(Some("x/y")), no_env, accepts)
            .await
            .unwrap();
        assert_eq!(saved.default_model, "my/own-model");
    }

    #[tokio::test]
    async fn a_bad_key_is_not_stored_and_the_error_hides_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        let err = store(&path, payload(None), no_env, |_, key: String| async move {
            Err(format!("401 for key {key}"))
        })
        .await
        .unwrap_err()
        .to_string();
        assert!(!err.contains(KEY), "{err}");
        assert!(err.contains("[key]"), "{err}");
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn receive_refuses_when_a_key_already_exists() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.yaml");
        std::fs::write(&path, "anthropic_api_key: sk-ant-mine\n").unwrap();
        let before = std::fs::read_to_string(&path).unwrap();
        assert!(store(&path, payload(None), no_env, accepts).await.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);

        let empty = dir.path().join("empty.yaml");
        let from_env = |n: &str| (n == "OPENROUTER_API_KEY").then(|| "sk-env".to_string());
        assert!(already_keyed(&empty, from_env).unwrap());
        assert!(!already_keyed(&empty, no_env).unwrap());
    }
}
