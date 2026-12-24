//! The files in the vault folder that are HQ's own state, not notes: the database, keys and
//! sign-ins under `_data/`, and the hidden files beside the notes. No notes route opens, lists,
//! exports or changes them, for any edition and any sign-in. The owner's own records that live
//! under `_data/` (the money ledger, the books, imported sheets) stay readable.

use std::path::{Component, Path};

/// The folders under `_data/` that hold notes a person opens. Everything else there is state.
const NOTES_IN_DATA: &[&str] = &["finance", "books", "imports"];

/// Whether `rel`, a vault-relative path as a client wrote it, names HQ's own state.
/// Judged on path components and without regard to case, so `./_data/x` and `_Data/x` are the
/// same place, and trimmed, because the note resolvers trim the path they are given.
pub(crate) fn is_kept(rel: &str) -> bool {
    let parts: Vec<String> = Path::new(rel.trim())
        .components()
        .filter_map(|c| match c {
            Component::Normal(p) => Some(p.to_string_lossy().trim().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    let Some(first) = parts.first() else {
        return false;
    };
    let hidden = |p: &String| p.starts_with('.');
    if hidden(first) || parts.iter().any(|p| p == ".git") {
        return true;
    }
    if !hq_vault::rel_path::PRIVATE_FOLDERS.contains(&first.as_str()) {
        return false;
    }
    if parts.iter().any(hidden) {
        return true;
    }
    if first != "_data" {
        return false;
    }
    let readable = parts
        .get(1)
        .is_some_and(|folder| NOTES_IN_DATA.contains(&folder.as_str()));
    // A path with no extension is a folder, or a note written the way a link writes it.
    let a_note = parts
        .last()
        .is_some_and(|name| Path::new(name).extension().is_none_or(|e| e == "md"));
    !(readable && a_note)
}

/// [`is_kept`] for where `rel` really leads, so a link in a normal folder opens nothing more.
/// A path that does not exist, or that leaves the vault, is for the resolvers to refuse.
pub(crate) fn leads_to_kept(vault: &Path, rel: &str) -> bool {
    let (Ok(root), Ok(real)) = (
        std::fs::canonicalize(vault),
        std::fs::canonicalize(vault.join(rel.trim())),
    ) else {
        return false;
    };
    real.strip_prefix(&root)
        .is_ok_and(|inside| is_kept(&inside.to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::WsState;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tower::ServiceExt;

    #[test]
    fn state_is_told_from_notes_however_the_path_is_spelled() {
        for kept in [
            "_data",
            "_data/vault.db",
            "_data/secret.md",
            "_Data/vault.db",
            " ./_data//vault.db ",
            "_data/finance/.ledger.md.tmp",
            "_data/finance/sheet.db",
            "_data/connector_tls/key.pem",
            "_system/.auth-chat",
            "_threads/.x/a.md",
            ".git/config",
            ".env",
            "Projects/site/.git/config",
        ] {
            assert!(is_kept(kept), "{kept}");
        }
        for note in [
            "",
            "Notebooks/Inbox/Plan.md",
            "Notebooks/.pictures/a.png",
            "_system/SOUL.md",
            "_logs/2026-01-01.md",
            "_media/web/a.png",
            "_data/finance/ledger.md",
            "_data/finance/ledger",
            "_data/books/customers.md",
            "_data/imports",
            "Notebooks/_data/x.md",
        ] {
            assert!(!is_kept(note), "{note}");
        }
    }

    const PLANTED: &str = "canary-kept-by-hq";
    const KEPT: &[&str] = &[
        "_data/secret.md",
        "_data/vault-copy.db",
        "_system/.auth-chat",
        "_system/.pairing.json",
        "Notebooks/linked/secret.md",
    ];

    fn app() -> (axum::Router, tempfile::TempDir) {
        let vault = tempfile::tempdir().unwrap();
        for dir in ["_data/finance", "_system", "Notebooks"] {
            std::fs::create_dir_all(vault.path().join(dir)).unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink("../_data", vault.path().join("Notebooks/linked")).unwrap();
        for rel in &KEPT[..4] {
            std::fs::write(vault.path().join(rel), PLANTED).unwrap();
        }
        std::fs::write(vault.path().join("_data/finance/ledger.md"), "# Ledger\n").unwrap();
        std::fs::write(vault.path().join("_system/SOUL.md"), "# Soul\n").unwrap();
        let state = WsState::new(vault.path().to_path_buf(), None);
        (crate::create_router(Arc::new(state)), vault)
    }

    async fn call(app: &axum::Router, method: &str, uri: &str, body: &str) -> (StatusCode, String) {
        let req = Request::builder()
            .method(method)
            .uri(uri)
            .header("host", "127.0.0.1:5678")
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let res = app.clone().oneshot(req).await.unwrap();
        let status = res.status();
        let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8_lossy(&bytes).into_owned())
    }

    #[tokio::test]
    async fn no_notes_route_reads_or_changes_hqs_own_state() {
        let (app, vault) = app();
        let reads = [
            "/api/note?path=",
            "/api/vault-asset?path=",
            "/api/note/export?format=md&path=",
            "/api/note/pdf?path=",
            "/api/note/versions?path=",
            "/api/tree?path=",
            #[cfg(feature = "suite")]
            "/api/suite/preview?path=",
            #[cfg(feature = "suite")]
            "/api/suite/blocks?path=",
            #[cfg(feature = "suite")]
            "/api/suite/file?path=",
        ];
        for path in KEPT.iter().filter(|p| cfg!(unix) || !p.contains("linked")) {
            for route in reads {
                let (status, body) = call(&app, "GET", &format!("{route}{path}"), "").await;
                assert_eq!(status, StatusCode::NOT_FOUND, "{route}{path}: {body}");
                assert!(!body.contains(PLANTED), "{route}{path}");
            }
            let put = format!(r#"{{"path":"{path}","content":"mine now"}}"#);
            let (status, _) = call(&app, "PUT", "/api/note", &put).await;
            assert_eq!(status, StatusCode::NOT_FOUND, "PUT {path}");
            #[cfg(feature = "suite")]
            for route in ["/api/suite/shrink", "/api/suite/blocks/insert"] {
                let body = format!(r#"{{"path":"{path}","markdown":"mine now"}}"#);
                let (status, _) = call(&app, "POST", route, &body).await;
                assert_eq!(status, StatusCode::NOT_FOUND, "POST {route} {path}");
            }
            assert_eq!(
                std::fs::read_to_string(vault.path().join(path)).unwrap(),
                PLANTED
            );
        }
        // What a person does open there still answers.
        for path in ["_data/finance/ledger.md", "_system/SOUL.md"] {
            for route in ["/api/note?path=", "/api/vault-asset?path="] {
                let (status, body) = call(&app, "GET", &format!("{route}{path}"), "").await;
                assert_eq!(status, StatusCode::OK, "{route}{path}: {body}");
            }
        }
    }
}
