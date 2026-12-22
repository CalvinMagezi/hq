//! `POST /backup/fresh`: a newer copy for the phone that stands by to take over
//! (`docs/plans/hub-follow-and-failover.md`, "Warm copy").
//!
//! The scheduled backup runs once a day, so a standby that only pulled that would lose up to a day
//! of notes and chat when the hub died. The standby asks here first. HQ makes a copy only when the
//! newest one is old enough for what this device can spare: half an hour on a charger or nearly
//! flat, two hours on battery, and on mobile data only if `backup.warm_mobile_hours` says so.
//!
//! The copy goes in `<backup.dir>/fresh/`, and only one is kept there, so copies made for a
//! standby never push a scheduled backup out of `backup.keep`. It is sealed with the same key as
//! the scheduled one. The same flag as the scheduled job keeps two from running at once.

use axum::Json;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use hq_backup::{Argon2Cost, BackupOptions, Secret};
use hq_core::config::HqConfig;
use hq_core::machine_facts::{MachineFacts, Network, Power};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime};

use crate::WsState;

pub(crate) const FRESH_PATH: &str = "/backup/fresh";
/// The folder under `backup.dir` that holds the copy made for a standby.
pub(crate) const FRESH_DIR: &str = "fresh";

const PLUGGED_AGE: Duration = Duration::from_secs(30 * 60);
const BATTERY_AGE: Duration = Duration::from_secs(2 * 60 * 60);
/// At or below this, the next copy may be the last one this phone makes.
const NEARLY_FLAT_PERCENT: u8 = 20;
/// Room left free after the copy, as for a scheduled backup.
const FREE_MARGIN: u64 = 200 * 1024 * 1024;

/// What to do with an ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The newest copy is recent enough.
    Current,
    Make,
    /// Nothing is made, and why, as a short word the standby's app turns into a sentence.
    Held(&'static str),
}

/// The one answer for these readings. A phone that cannot say what network it is on is treated as
/// on mobile data, since a wrong guess the other way spends the owner's money.
pub(crate) fn judge(
    newest_age: Option<Duration>,
    phone: bool,
    power: Option<&Power>,
    network: Option<&Network>,
    mobile_hours: u64,
) -> Verdict {
    let metered = network.and_then(|n| n.metered);
    let need = if metered == Some(true) || (phone && metered.is_none()) {
        if mobile_hours == 0 {
            return Verdict::Held("mobile_data");
        }
        Duration::from_secs(mobile_hours.saturating_mul(60 * 60))
    } else {
        let nearly_flat = power
            .and_then(|p| p.battery_percent)
            .is_some_and(|b| b <= NEARLY_FLAT_PERCENT);
        match power.and_then(|p| p.on_charger) {
            Some(false) if !nearly_flat => BATTERY_AGE,
            _ => PLUGGED_AGE,
        }
    };
    match newest_age {
        Some(age) if age < need => Verdict::Current,
        _ => Verdict::Make,
    }
}

/// The newest backup among the scheduled ones and the standby's copy.
pub(crate) fn newest_in(dir: &Path) -> Option<(PathBuf, SystemTime)> {
    [dir.to_path_buf(), dir.join(FRESH_DIR)]
        .iter()
        .filter_map(|d| hq_backup::newest(d).ok().flatten())
        .max_by_key(|(_, written)| *written)
}

/// This phone's battery and network from the report its app writes, only the parts that are fresh.
fn phone_facts() -> MachineFacts {
    use hq_tools::machines::own_device;
    own_device::ask_app_now();
    let app = std::fs::read(own_device::report_path())
        .ok()
        .and_then(|body| own_device::parse(&body));
    own_device::merge(
        MachineFacts::default(),
        app.as_ref(),
        chrono::Utc::now().timestamp(),
    )
}

/// Clears the shared "a backup is running" flag however the job ends.
struct Running;

impl Drop for Running {
    fn drop(&mut self) {
        hq_backup::status::RUNNING.store(false, Ordering::SeqCst);
    }
}

fn make(config: &HqConfig, dir: &Path, key_file: &Path) -> anyhow::Result<()> {
    let out = dir.join(FRESH_DIR);
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&out)?;
    hq_backup::sweep_partials(&out);
    let secret = Secret::key_file(key_file)?;
    let db = config.db_path();
    let config_file = config
        .backup
        .include_config
        .then(HqConfig::config_read_path);
    let report = hq_backup::create(&BackupOptions {
        vault: &config.vault_path,
        db: &db,
        config_file: config_file.as_deref(),
        out: &out,
        secret: &secret,
        hq_version: env!("CARGO_PKG_VERSION"),
        cost: Argon2Cost::default(),
        verify: true,
    })?;
    if report.unreadable > 0 {
        // An incomplete copy must not stand in for a whole one.
        std::fs::remove_file(&report.path)?;
        anyhow::bail!("{} file(s) could not be read", report.unreadable);
    }
    hq_backup::prune(&out, 1, Some(&report.path))?;
    Ok(())
}

/// Decides, and starts the copy when one is due. Blocks on the app and the disk, not on the copy.
fn answer(config: Arc<HqConfig>) -> Verdict {
    let cfg = &config.backup;
    let (true, Some(dir), Some(key_file)) = (cfg.enabled, cfg.dir.clone(), cfg.key_file.clone())
    else {
        return Verdict::Held("backups_off");
    };
    let newest = newest_in(&dir);
    let age = newest.as_ref().map(|(_, written)| {
        SystemTime::now()
            .duration_since(*written)
            .unwrap_or(Duration::ZERO)
    });
    let phone = hq_tools::machines::on_phone_hub();
    let facts = if phone {
        phone_facts()
    } else {
        MachineFacts::default()
    };
    let verdict = judge(
        age,
        phone,
        facts.power.as_ref(),
        facts.network.as_ref(),
        cfg.warm_mobile_hours,
    );
    if verdict != Verdict::Make {
        return verdict;
    }
    // The last copy is the best guess at the size of the next one.
    let last_size = newest
        .and_then(|(path, _)| std::fs::metadata(path).ok())
        .map_or(0, |m| m.len());
    let need = last_size.saturating_mul(2).saturating_add(FREE_MARGIN);
    if hq_backup::free_bytes(&dir).is_some_and(|free| free < need) {
        return Verdict::Held("disk_full");
    }
    if hq_backup::status::RUNNING.swap(true, Ordering::SeqCst) {
        return Verdict::Make;
    }
    let running = Running;
    // Detached: a big vault takes longer than a request should wait. The asker comes back.
    drop(tokio::task::spawn_blocking(move || {
        let _running = running;
        if let Err(e) = make(&config, &dir, &key_file) {
            tracing::warn!("could not make a copy for the standby: {e:#}");
        }
    }));
    Verdict::Make
}

pub(crate) async fn fresh_handler(State(state): State<Arc<WsState>>, req: Request) -> Response {
    let through_door = req
        .extensions()
        .get::<crate::devices_door::ThroughPairedDoor>()
        .is_some();
    if !crate::backup_download::allowed(&state, req.headers(), through_door).await {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let Some(config) = state.hq_config.clone() else {
        return Json(json!({ "state": "held", "why": "backups_off" })).into_response();
    };
    let verdict = tokio::task::spawn_blocking(move || answer(config)).await;
    let body = match verdict {
        Ok(Verdict::Current) => json!({ "state": "current" }),
        Ok(Verdict::Make) => json!({ "state": "making" }),
        Ok(Verdict::Held(why)) => json!({ "state": "held", "why": why }),
        Err(_) => return StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    };
    Json(body).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::machine_facts::NetworkKind;

    const MIN: u64 = 60;

    fn age(minutes: u64) -> Option<Duration> {
        Some(Duration::from_secs(minutes * MIN))
    }

    fn power(percent: u8, charging: bool) -> Power {
        Power {
            battery_percent: Some(percent),
            on_charger: Some(charging),
            charge_type: None,
            health: None,
            saver: None,
        }
    }

    fn network(metered: bool) -> Network {
        Network {
            kind: if metered {
                NetworkKind::Cellular
            } else {
                NetworkKind::Wifi
            },
            metered: Some(metered),
        }
    }

    #[test]
    fn a_plugged_phone_on_wifi_copies_every_half_hour_and_a_battery_one_every_two() {
        let wifi = network(false);
        let (plugged, on_battery) = (power(60, true), power(60, false));
        let at = |a, p: &Power| judge(age(a), true, Some(p), Some(&wifi), 0);
        assert_eq!(at(29, &plugged), Verdict::Current);
        assert_eq!(at(31, &plugged), Verdict::Make);
        assert_eq!(at(31, &on_battery), Verdict::Current);
        assert_eq!(at(121, &on_battery), Verdict::Make);
        assert_eq!(at(31, &power(18, false)), Verdict::Make);
        assert_eq!(
            judge(None, true, Some(&on_battery), Some(&wifi), 0),
            Verdict::Make
        );
    }

    #[test]
    fn mobile_data_is_spent_only_when_the_owner_said_so() {
        let cell = network(true);
        let p = power(90, true);
        assert_eq!(
            judge(age(600), true, Some(&p), Some(&cell), 0),
            Verdict::Held("mobile_data")
        );
        assert_eq!(
            judge(age(60), true, Some(&p), Some(&cell), 6),
            Verdict::Current
        );
        assert_eq!(
            judge(age(361), true, Some(&p), Some(&cell), 6),
            Verdict::Make
        );
        // A phone that cannot say is treated as on mobile data; a computer is not.
        assert_eq!(
            judge(age(600), true, Some(&p), None, 0),
            Verdict::Held("mobile_data")
        );
        assert_eq!(judge(age(600), false, None, None, 0), Verdict::Make);
    }

    #[test]
    fn the_newest_copy_is_found_in_either_folder() {
        let dir = tempfile::tempdir().unwrap();
        let fresh = dir.path().join(FRESH_DIR);
        std::fs::create_dir_all(&fresh).unwrap();
        let stamp = |p: &Path, secs: u64| {
            std::fs::write(p, b"x").unwrap();
            std::fs::OpenOptions::new()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(secs))
                .unwrap();
        };
        let daily = dir.path().join("hq-backup-20261201T100000Z.hqbak");
        let warm = fresh.join("hq-backup-20261201T110000Z.hqbak");
        stamp(&daily, 100);
        stamp(&warm, 200);
        assert_eq!(newest_in(dir.path()).unwrap().0, warm);
        stamp(&daily, 300);
        assert_eq!(newest_in(dir.path()).unwrap().0, daily);
    }

    #[tokio::test]
    async fn asking_makes_a_copy_apart_from_the_scheduled_ones_and_then_says_it_is_current() {
        use crate::tls::tests::support::WEB_TOKEN;
        use axum::body::Body;
        use axum::http::Request as HttpRequest;
        use tower::ServiceExt;

        let root = tempfile::tempdir().unwrap();
        let vault = root.path().join("vault");
        std::fs::create_dir_all(vault.join("Notebooks")).unwrap();
        std::fs::write(vault.join("Notebooks/a.md"), "# A\n").unwrap();
        let key = root.path().join("k.key");
        Secret::generate_key_file(&key).unwrap();
        let backups = root.path().join("backups");
        std::fs::create_dir_all(&backups).unwrap();
        let mut cfg = HqConfig {
            vault_path: vault.clone(),
            ..HqConfig::default()
        };
        drop(hq_db::Database::open(&cfg.db_path()).unwrap());
        cfg.backup.enabled = true;
        cfg.backup.dir = Some(backups.clone());
        cfg.backup.key_file = Some(key);
        let mut state = WsState::new(vault, None);
        state.web_auth_token = Some(WEB_TOKEN.into());
        state.hq_config = Some(Arc::new(cfg));
        let router = crate::create_router(Arc::new(state));
        let ask = |token: bool| {
            let router = router.clone();
            async move {
                let mut req = HttpRequest::builder().method("POST").uri(FRESH_PATH);
                if token {
                    req = req.header("authorization", format!("Bearer {WEB_TOKEN}"));
                }
                let res = router
                    .oneshot(req.body(Body::empty()).unwrap())
                    .await
                    .unwrap();
                let status = res.status();
                let body = axum::body::to_bytes(res.into_body(), usize::MAX)
                    .await
                    .unwrap();
                (status, String::from_utf8_lossy(&body).into_owned())
            }
        };

        assert_eq!(ask(false).await.0, StatusCode::UNAUTHORIZED);
        let (status, body) = ask(true).await;
        assert_eq!(status, StatusCode::OK);
        assert!(body.contains("making"), "{body}");
        for _ in 0..200 {
            if newest_in(&backups).is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let (path, _) = newest_in(&backups).expect("a copy was made");
        assert_eq!(path.parent().unwrap(), backups.join(FRESH_DIR));
        // Nothing lands among the scheduled ones, so their retention is untouched.
        assert!(hq_backup::newest(&backups).unwrap().is_none());
        let (_, body) = ask(true).await;
        assert!(body.contains("current"), "{body}");
    }
}
