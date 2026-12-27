//! The two ends of a standby machine's live copy (`docs/plans/hub-follow-and-failover.md`,
//! "Live copy"): the hub answers the devices in `bridge.standbys`, and a standby keeps asking.
//! What goes into the copy is `hq_backup::mirror`; the bridge carries it (`hq_bridge::replica`).

use super::bridge_carried::Carried;
use anyhow::{Result, anyhow};
use hq_backup::mirror::{self, Outcome, Source, Standby};
use hq_bridge::{
    Bridge, EndpointId, Services,
    replica::{self, ReplicaListener},
};
use hq_core::config::HqConfig;
use hq_db::{Database, bridge as peers};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// Beside the config file on a hub: when each device's copy was last current.
const SEEN_FILE: &str = "standby-seen.json";
const EVERY: Duration = Duration::from_secs(60);
/// After a hub that does not list this device there is no need to ask each minute.
const REFUSED_PAUSE: Duration = Duration::from_secs(10 * 60);
/// On mobile data, how long one catch-up may go on once `backup.warm_mobile_hours` allows it.
const MOBILE_WINDOW: Duration = Duration::from_secs(10 * 60);
/// Rounds asked for back to back before pausing: 2 GB, far more than a first copy. Only a file
/// that changes faster than it can be sent gets this far.
const MOST_AT_ONCE: u32 = 256;
/// A phone below this and off its charger keeps its battery for being looked at.
const LOW_PERCENT: u8 = 20;

/// One writer at a time, also when a new loop starts while an old one is still on the disk.
static COPY: LazyLock<Arc<tokio::sync::Mutex<()>>> = LazyLock::new(Default::default);

fn beside_config(name: &str) -> PathBuf {
    HqConfig::config_file_path().with_file_name(name)
}

/// What `hub` sent beside the copy kept next to the config at `config_path`, when the copy there
/// is that hub's.
pub(crate) fn carried_from(config_path: &Path, hub: &str) -> Option<Carried> {
    let dir = config_path.with_file_name("standby-copy");
    if !mirror::hub_of(&dir)?.eq_ignore_ascii_case(hub) {
        return None;
    }
    Carried::from_text(&mirror::carried(&dir)?)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// When mobile data may be spent on a copy, by `backup.warm_mobile_hours`: never at 0, else one
/// catch-up every so many hours.
#[derive(Default)]
struct Mobile {
    opened: Option<Instant>,
}

impl Mobile {
    fn may_send(&mut self, hours: u64, now: Instant) -> bool {
        if hours == 0 {
            return false;
        }
        let since = self.opened.map(|at| now.saturating_duration_since(at));
        match since {
            Some(since) if since < MOBILE_WINDOW => true,
            Some(since) if since < Duration::from_secs(hours.saturating_mul(3600)) => false,
            _ => {
                self.opened = Some(now);
                true
            }
        }
    }
}

/// Whether this hub is a phone spending mobile data. A phone that cannot say is taken to be, as
/// `/backup/fresh` does, since a wrong guess the other way spends the owner's money.
fn on_mobile_data() -> bool {
    use hq_tools::machines::{on_phone_hub, own_device};
    if !on_phone_hub() {
        return false;
    }
    let read = || {
        let body = std::fs::read(own_device::report_path()).ok()?;
        let app = own_device::parse(&body)?;
        let now = now_ms() / 1000;
        own_device::merge(Default::default(), Some(&app), now)
            .network?
            .metered
    };
    read()
        .or_else(|| {
            own_device::ask_app_now();
            read()
        })
        .unwrap_or(true)
}

fn read_seen(path: &Path) -> BTreeMap<String, i64> {
    std::fs::read(path)
        .ok()
        .and_then(|body| serde_json::from_slice(&body).ok())
        .unwrap_or_default()
}

fn note_seen(path: &Path, device: &str, at_ms: i64) {
    let mut seen = read_seen(path);
    seen.insert(device.to_string(), at_ms);
    let part = path.with_extension("part");
    let written = serde_json::to_vec(&seen)
        .map_err(std::io::Error::from)
        .and_then(|body| std::fs::write(&part, body))
        .and_then(|()| std::fs::rename(&part, path));
    if let Err(e) = written {
        eprintln!("Could not note a standby's copy: {e}");
    }
}

/// Offers a live copy to the devices in `bridge.standbys`, as the service `hub-replica`. Nothing
/// is offered while the list is empty.
pub(crate) fn offer(
    config: Option<&HqConfig>,
    services: &mut Option<Services>,
) -> Result<Option<ReplicaListener>> {
    let Some(config) = config else {
        return Ok(None);
    };
    let ids = config.bridge.standbys().map_err(|e| anyhow!(e))?;
    if ids.is_empty() {
        return Ok(None);
    }
    let peers = ids
        .iter()
        .map(|id| id.parse::<EndpointId>())
        .collect::<Result<BTreeSet<_>, _>>()
        .map_err(|_| anyhow!("bridge.standbys: not a machine id"))?;
    let hub = Mutex::new((
        Source::new(&config.vault_path, &config.db_path()),
        Mobile::default(),
    ));
    let hours = config.backup.warm_mobile_hours;
    let seen = beside_config(SEEN_FILE);
    let config_path = HqConfig::config_file_path();
    let listener = ReplicaListener::serve(Arc::new(move |ask: &[u8]| {
        let mobile = on_mobile_data();
        let mut hub = hub.lock().unwrap_or_else(PoisonError::into_inner);
        let (source, gate) = &mut *hub;
        if mobile && !gate.may_send(hours, Instant::now()) {
            return mirror::held("mobile_data");
        }
        // Read each time: the owner changes these rules from the chat while this runs. A config
        // that cannot be read sends nothing, so the standby keeps what it has.
        source.carry(
            HqConfig::load_from_path(&config_path)
                .ok()
                .and_then(|c| Carried::from_config(&c).to_text()),
        );
        let answer = source.answer(ask, now_ms());
        if let Some(at) = answer.current_ms {
            note_seen(&seen, &answer.device, at);
        }
        answer.bytes
    }));
    let services = services.get_or_insert_with(|| Services::new(BTreeMap::new()));
    listener.offer(services, peers);
    Ok(Some(listener))
}

fn spare_battery() -> bool {
    let state = super::bridge::own_state();
    state.on_charger == Some(false) && state.battery_percent.is_some_and(|b| b < LOW_PERCENT)
}

/// One ask and what its answer did to the copy.
async fn once(bridge: &Bridge, peer: &str, with_manifest: bool) -> Result<Outcome> {
    if spare_battery() {
        return Ok(Outcome::Held("low_battery".into()));
    }
    let guard = COPY.clone().lock_owned().await;
    let device = bridge.id().to_string();
    let hub = peer.to_string();
    let (mut standby, request, guard) = tokio::task::spawn_blocking(move || {
        // So a take-over never mistakes another hub's copy for this one's.
        mirror::copy_of(&HqConfig::standby_copy_dir(), &hub)?;
        let standby = Standby::open(&HqConfig::standby_copy_dir())?;
        let request = standby.request(&device, with_manifest);
        anyhow::Ok((standby, request, guard))
    })
    .await??;
    let reply = replica::ask(bridge, peer, &request).await?;
    tokio::task::spawn_blocking(move || {
        let outcome = standby.accept(&reply, now_ms());
        drop(guard);
        outcome.map_err(Into::into)
    })
    .await?
}

/// Keeps this machine's copy of `peer`'s vault current. Never returns; drop it to stop.
pub(crate) async fn keep(bridge: &Bridge, peer: String) {
    let mut with_manifest = false;
    let mut said = String::new();
    let mut at_once = 0;
    loop {
        let (pause, news) = match once(bridge, &peer, with_manifest).await {
            Ok(Outcome::More) => {
                with_manifest = false;
                at_once += 1;
                let pause = if at_once < MOST_AT_ONCE {
                    Duration::ZERO
                } else {
                    EVERY
                };
                (pause, None)
            }
            Ok(Outcome::NeedManifest) => {
                // A hub that asks twice running is not going to be satisfied at once.
                let pause = if with_manifest { EVERY } else { Duration::ZERO };
                with_manifest = true;
                (pause, None)
            }
            Ok(Outcome::Updated | Outcome::UpToDate) => {
                with_manifest = false;
                at_once = 0;
                (EVERY, Some("The standby copy is current.".to_string()))
            }
            Ok(Outcome::Held(why)) => {
                let why = match why.as_str() {
                    "mobile_data" => "the hub is on mobile data",
                    "low_battery" => "this device's battery is low",
                    "busy" => "the hub's files were changing as it read them",
                    other => other,
                };
                (EVERY, Some(format!("The standby copy waits: {why}.")))
            }
            Err(e) => {
                let text = format!("{e:#}");
                let pause = if text.contains("has not agreed") {
                    REFUSED_PAUSE
                } else {
                    EVERY
                };
                (
                    pause,
                    Some(format!("The standby copy was not updated: {text}")),
                )
            }
        };
        // Said when it changes, so an idle day is one line.
        if let Some(news) = news
            && news != said
        {
            eprintln!("{news}");
            said = news;
        }
        tokio::time::sleep(pause).await;
    }
}

fn age(at_ms: i64) -> String {
    let secs = (now_ms() - at_ms).max(0) / 1000;
    match secs {
        0..120 => format!("{secs} s"),
        120..7200 => format!("{} min", secs / 60),
        7200..172_800 => format!("{} h", secs / 3600),
        _ => format!("{} days", secs / 86_400),
    }
}

/// `hq bridge standby --export <folder>`: writes the copy out as a vault, for a take-over, and
/// says when it was current and whose it is.
pub(crate) fn export(into: &Path) -> Result<()> {
    let dir = HqConfig::standby_copy_dir();
    let as_of_ms = mirror::export(&dir, into)?;
    println!(
        "{}",
        serde_json::json!({ "as_of_ms": as_of_ms, "hub": mirror::hub_of(&dir) })
    );
    Ok(())
}

/// `hq bridge standby`: how old the copy kept here is, and whose copies this hub has seen current.
pub(crate) fn status(db: &Database) -> Result<()> {
    let dir = HqConfig::standby_copy_dir();
    let own = mirror::as_of_ms(&dir);
    if let Some(at) = own {
        println!(
            "This machine's copy of the hub ({}) was current {} ago.",
            dir.display(),
            age(at)
        );
    }
    let seen = read_seen(&beside_config(SEEN_FILE));
    let known = peers::list(db, true)?;
    for (id, at) in &seen {
        let name = known
            .iter()
            .find(|p| &p.id == id)
            .map_or(id.as_str(), |p| p.label.as_str());
        println!("{name}: its copy of this HQ was current {} ago.", age(*at));
    }
    if own.is_none() && seen.is_empty() {
        println!("No standby copy is kept here, and no device has kept one from here.");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_data_is_spent_only_as_often_as_the_owner_allows() {
        let start = Instant::now();
        let mut never = Mobile::default();
        assert!(!never.may_send(0, start));

        let mut gate = Mobile::default();
        assert!(gate.may_send(6, start));
        assert!(gate.may_send(6, start + MOBILE_WINDOW / 2), "one catch-up");
        assert!(!gate.may_send(6, start + MOBILE_WINDOW));
        assert!(!gate.may_send(6, start + Duration::from_secs(5 * 3600)));
        assert!(gate.may_send(6, start + Duration::from_secs(6 * 3600)));
    }

    #[test]
    fn nothing_is_offered_until_a_device_is_named() {
        let mut services = None;
        let config = HqConfig::default();
        assert!(offer(Some(&config), &mut services).unwrap().is_none());
        assert!(services.is_none());
    }

    #[test]
    fn who_was_current_is_remembered_by_device() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SEEN_FILE);
        note_seen(&path, "aa", 1);
        note_seen(&path, "bb", 2);
        note_seen(&path, "aa", 3);
        assert_eq!(
            read_seen(&path),
            BTreeMap::from([("aa".into(), 3), ("bb".into(), 2)])
        );
    }
}
