//! `GET /backup/latest` and `GET /backup/file/{name}`: the newest encrypted backup in
//! `backup.dir`, for a machine that keeps the copies (`hq backup pull`, `docs/BACKUP.md`).
//!
//! The file is already sealed with the backup key, which this route never touches. It still holds
//! the whole vault, so it is owner-only: the web token, or the own key of a paired computer with
//! full access (or one named to stand by), and only on a request that came through the
//! paired-devices door. The routes sit outside `/api/` because the
//! web sign-in middleware knows no device key; each handler checks the caller itself, and a caller
//! with neither gets a bare 401. A name is matched against the files `hq_backup::list` finds, so a
//! client never chooses a path.

use axum::Json;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;
use tower_http::services::ServeFile;

use crate::WsState;

pub(crate) const LATEST_PATH: &str = "/backup/latest";
pub(crate) const FILE_PATH: &str = "/backup/file/{name}";

/// Whether the caller may take a backup: the web token, or a paired device through the door.
pub(crate) async fn allowed(state: &Arc<WsState>, headers: &HeaderMap, through_door: bool) -> bool {
    let bearer = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_string);
    let secret = crate::auth::presented_secret(headers).to_string();
    let state = state.clone();
    tokio::task::spawn_blocking(move || {
        bearer.is_some_and(|t| state.web_credential(&t).is_some())
            || (through_door && device_may_copy(&state, &secret))
    })
    .await
    .unwrap_or(false)
}

/// A paired computer takes backups when the owner gave it full access, or named it to stand by
/// (`bridge.standbys`), which already hands it a live copy.
fn device_may_copy(state: &WsState, secret: &str) -> bool {
    let Some(peer) = crate::mcp_http::device_peer_for_secret(state, secret) else {
        return false;
    };
    hq_db::bridge_setup::full_access(&state.db, &peer).unwrap_or(false)
        || state
            .hq_config
            .as_deref()
            .and_then(|c| c.bridge.standbys().ok())
            .is_some_and(|standbys| standbys.contains(&peer))
}

fn backup_dir(state: &WsState) -> Option<PathBuf> {
    state.hq_config.as_deref()?.backup.dir.clone()
}

/// The newest backup file (scheduled, or made for a standby), its size and when it was written
/// (seconds since 1970), if there is one.
fn newest(dir: &std::path::Path) -> Option<(PathBuf, u64, u64)> {
    let (path, written) = crate::backup_fresh::newest_in(dir)?;
    let size = std::fs::metadata(&path).ok()?.len();
    let modified = written
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    Some((path, size, modified))
}

fn unauthorized() -> Response {
    StatusCode::UNAUTHORIZED.into_response()
}

pub(crate) async fn latest_handler(State(state): State<Arc<WsState>>, req: Request) -> Response {
    let through_door = req
        .extensions()
        .get::<crate::devices_door::ThroughPairedDoor>()
        .is_some();
    if !allowed(&state, req.headers(), through_door).await {
        return unauthorized();
    }
    let Some(dir) = backup_dir(&state) else {
        return (StatusCode::NOT_FOUND, "no backup folder is set").into_response();
    };
    // A computer asking for the newest backup is a pull, even when it finds nothing new to copy;
    // the weekly check reads this to notice a pull that stopped.
    let _ = hq_backup::health::note_pull(&dir);
    match newest(&dir) {
        Some((path, size, modified)) => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Json(json!({ "name": name, "size": size, "modified": modified })).into_response()
        }
        None => (StatusCode::NOT_FOUND, "no backup yet").into_response(),
    }
}

pub(crate) async fn file_handler(
    State(state): State<Arc<WsState>>,
    Path(name): Path<String>,
    req: Request,
) -> Response {
    let through_door = req
        .extensions()
        .get::<crate::devices_door::ThroughPairedDoor>()
        .is_some();
    if !allowed(&state, req.headers(), through_door).await {
        return unauthorized();
    }
    let Some(dir) = backup_dir(&state) else {
        return (StatusCode::NOT_FOUND, "no backup folder is set").into_response();
    };
    // Only a name `list` itself found: nothing the client typed becomes a path.
    let found = [dir.clone(), dir.join(crate::backup_fresh::FRESH_DIR)]
        .iter()
        .filter_map(|d| hq_backup::list(d).ok())
        .flatten()
        .find(|p| p.file_name().is_some_and(|n| n.to_string_lossy() == name));
    let Some(path) = found else {
        return (StatusCode::NOT_FOUND, "no such backup").into_response();
    };
    // `ServeFile` answers Range requests, so a cut transfer resumes where it stopped.
    match ServeFile::new(path).oneshot(req).await {
        Ok(response) => response.into_response(),
        Err(never) => match never {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tls::tests::support::WEB_TOKEN;
    use axum::body::Body;
    use axum::http::Request as HttpRequest;

    const OLD: &str = "hq-backup-20261201T100000Z.hqbak";
    const NEW: &str = "hq-backup-20261202T100000Z.hqbak";

    struct Rig {
        _vault: tempfile::TempDir,
        _dir: tempfile::TempDir,
        state: Arc<WsState>,
        router: axum::Router,
    }

    fn rig(with_backups: bool) -> Rig {
        rig_with_standbys(with_backups, &[])
    }

    fn rig_with_standbys(with_backups: bool, standbys: &[&str]) -> Rig {
        let vault = tempfile::TempDir::new().unwrap();
        let dir = tempfile::TempDir::new().unwrap();
        if with_backups {
            std::fs::write(dir.path().join(OLD), b"old backup").unwrap();
            std::fs::write(dir.path().join(NEW), b"0123456789abcdef").unwrap();
            std::fs::write(dir.path().join("notes.txt"), b"not a backup").unwrap();
        }
        let mut state = WsState::new(vault.path().to_path_buf(), None);
        state.web_auth_token = Some(WEB_TOKEN.into());
        let mut cfg = hq_core::config::HqConfig::default();
        cfg.backup.dir = Some(dir.path().to_path_buf());
        cfg.bridge.standbys = standbys.iter().map(|s| s.to_string()).collect();
        state.hq_config = Some(Arc::new(cfg));
        let state = Arc::new(state);
        let router = crate::create_router(state.clone());
        Rig {
            _vault: vault,
            _dir: dir,
            state,
            router,
        }
    }

    async fn get(
        router: &axum::Router,
        path: &str,
        headers: &[(&str, String)],
        door: bool,
    ) -> (StatusCode, Vec<u8>) {
        let mut req = HttpRequest::builder().uri(path);
        for (k, v) in headers {
            req = req.header(*k, v);
        }
        let mut req = req.body(Body::empty()).unwrap();
        if door {
            req.extensions_mut()
                .insert(crate::devices_door::ThroughPairedDoor);
        }
        let res = router.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let body = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, body.to_vec())
    }

    fn token() -> Vec<(&'static str, String)> {
        vec![("authorization", format!("Bearer {WEB_TOKEN}"))]
    }

    #[tokio::test]
    async fn asking_for_the_newest_backup_leaves_the_pull_marker_and_a_refusal_does_not() {
        let r = rig(true);
        let marker = r._dir.path().join(hq_backup::health::PULL_MARKER);
        let (status, _) = get(&r.router, LATEST_PATH, &[], false).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(!marker.exists());
        let (status, _) = get(&r.router, LATEST_PATH, &token(), false).await;
        assert_eq!(status, StatusCode::OK);
        assert!(marker.exists());
    }

    #[tokio::test]
    async fn the_owner_gets_the_newest_backup_by_name_and_a_part_of_it_by_range() {
        let r = rig(true);
        let (status, body) = get(&r.router, LATEST_PATH, &token(), false).await;
        assert_eq!(status, StatusCode::OK);
        let info: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(info["name"], NEW);
        assert_eq!(info["size"], 16);
        assert!(info["modified"].as_u64().unwrap() > 1_700_000_000);

        let (status, body) = get(&r.router, &format!("/backup/file/{NEW}"), &token(), false).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, b"0123456789abcdef");

        let mut ranged = token();
        ranged.push(("range", "bytes=10-".into()));
        let (status, body) = get(&r.router, &format!("/backup/file/{NEW}"), &ranged, false).await;
        assert_eq!(status, StatusCode::PARTIAL_CONTENT);
        assert_eq!(body, b"abcdef");
    }

    #[tokio::test]
    async fn only_a_listed_backup_name_is_served() {
        let r = rig(true);
        for name in ["notes.txt", "..%2F..%2Fetc%2Fpasswd", "hq-backup-1.hqbak"] {
            let (status, _) =
                get(&r.router, &format!("/backup/file/{name}"), &token(), false).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "{name}");
        }
    }

    #[tokio::test]
    async fn a_caller_with_no_credential_a_wrong_one_or_a_device_key_off_the_door_gets_401() {
        let r = rig(true);
        for headers in [
            vec![],
            vec![("authorization", "Bearer wrong".to_string())],
            vec![("x-api-key", "hqd_not-a-key".to_string())],
        ] {
            for door in [false, true] {
                let (status, body) = get(&r.router, LATEST_PATH, &headers, door).await;
                assert_eq!(status, StatusCode::UNAUTHORIZED);
                assert!(body.is_empty());
                let (status, _) =
                    get(&r.router, &format!("/backup/file/{NEW}"), &headers, door).await;
                assert_eq!(status, StatusCode::UNAUTHORIZED);
            }
        }
    }

    /// Naming a phone to stand by already hands it a live copy, so it needs no full access to
    /// take the sealed one.
    #[tokio::test]
    async fn a_named_standby_takes_backups_with_a_limited_key() {
        let standby = "cd".repeat(32);
        let r = rig_with_standbys(true, &[&standby]);
        let key = crate::mcp_http::paired_device_key(&r.state.db, &standby);
        let (status, _) = get(&r.router, LATEST_PATH, &[("x-api-key", key)], true).await;
        assert_eq!(status, StatusCode::OK);
    }

    #[tokio::test]
    async fn a_paired_devices_own_key_works_through_the_door_only() {
        let r = rig(true);
        let key = crate::mcp_http::paired_device_key(&r.state.db, "peer-1");
        let headers = vec![("x-api-key", key)];
        // A computer the owner has not given full access takes no copy.
        let (status, body) = get(&r.router, LATEST_PATH, &headers, true).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(body.is_empty());
        hq_db::bridge_setup::set_full_access(&r.state.db, "peer-1", true).unwrap();
        let (status, _) = get(&r.router, LATEST_PATH, &headers, true).await;
        assert_eq!(status, StatusCode::OK);
        let (status, _) = get(&r.router, LATEST_PATH, &headers, false).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn no_backup_folder_or_no_backup_yet_is_a_404_for_the_owner() {
        let r = rig(false);
        let (status, _) = get(&r.router, LATEST_PATH, &token(), false).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}
