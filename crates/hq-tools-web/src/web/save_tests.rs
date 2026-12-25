//! Keeping files from links, against local servers.

use std::sync::{Arc, Mutex};

use super::*;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";
const ZIP: &[u8] = b"PK\x05\x06\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0";

struct Vault {
    dir: tempfile::TempDir,
    told: Arc<Mutex<Vec<String>>>,
}

impl Vault {
    fn new() -> Self {
        Self {
            dir: tempfile::tempdir().unwrap(),
            told: Arc::default(),
        }
    }

    fn keeper(&self) -> Keeper {
        let told = self.told.clone();
        Keeper::new(
            self.dir.path(),
            Some(Arc::new(move |rel: &str| {
                told.lock().unwrap().push(rel.into())
            })),
        )
    }

    /// Every file under the downloads folder, partly written ones included.
    fn downloads(&self) -> Vec<PathBuf> {
        let folder = self.dir.path().join(downloads_folder());
        let Ok(entries) = std::fs::read_dir(folder) else {
            return Vec::new();
        };
        entries.map(|e| e.unwrap().path()).collect()
    }

    async fn save(&self, server: &MockServer, route: &str) -> Result<FetchedPage> {
        let origin = format!("{}/", server.uri());
        let timeout = Duration::from_secs(5);
        let client = fetch_client(timeout, move |url| {
            if url.starts_with(&origin) {
                return Ok(());
            }
            validate_url(url)
        });
        let fetcher = Fetcher {
            client: &client,
            timeout,
            jina_base: "",
            keeper: Some(self.keeper()),
        };
        fetcher.keep(&format!("{}{route}", server.uri())).await
    }
}

async fn serve(route: &str, content_type: &str, body: &[u8]) -> MockServer {
    let server = MockServer::start().await;
    answer(
        &server,
        route,
        ResponseTemplate::new(200).set_body_raw(body.to_vec(), content_type),
    )
    .await;
    server
}

async fn answer(server: &MockServer, route: &str, response: ResponseTemplate) {
    Mock::given(method("GET"))
        .and(path(route))
        .respond_with(response)
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_file_is_kept_byte_for_byte_and_reported() {
    let server = serve("/files/site%20plans.zip", "application/zip", ZIP).await;
    let vault = Vault::new();
    let page = vault
        .save(&server, "/files/site%20plans.zip")
        .await
        .unwrap();

    let saved = page.saved.clone().unwrap();
    assert!(
        saved.path.starts_with("Exports/Downloads/"),
        "{}",
        saved.path
    );
    let name = saved.path.rsplit('/').next().unwrap();
    assert!(
        name.starts_with("site plans-") && name.ends_with(".zip"),
        "{name}"
    );
    assert_eq!(saved.bytes, ZIP.len() as u64);
    assert_eq!(
        std::fs::read(vault.dir.path().join(&saved.path)).unwrap(),
        ZIP
    );
    assert_eq!(*vault.told.lock().unwrap(), vec![saved.path.clone()]);
    assert_eq!(vault.downloads().len(), 1, "no part file is left");

    let reply: serde_json::Value = serde_json::from_str(&page.to_text()).unwrap();
    assert_eq!(reply["files"][0]["path"], saved.path);
    assert_eq!(reply["saved_path"], saved.path);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(vault.dir.path().join(&saved.path))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o111, 0, "never executable");
    }

    let again = vault
        .save(&server, "/files/site%20plans.zip")
        .await
        .unwrap();
    assert_eq!(again.saved.unwrap().path, saved.path);
    assert_eq!(vault.downloads().len(), 1, "the same file is kept once");
}

#[tokio::test]
async fn a_file_with_other_bytes_is_never_written_over() {
    let vault = Vault::new();
    let server = serve("/a.csv", "text/csv", b"a,b\n1,2\n").await;
    let first = vault.save(&server, "/a.csv").await.unwrap();
    let path = vault.dir.path().join(first.saved.unwrap().path);
    std::fs::write(&path, b"edited").unwrap();

    let second = vault.save(&server, "/a.csv").await.unwrap();
    assert_eq!(second.content, "a,b\n1,2\n", "the text comes back with it");
    let other = vault.dir.path().join(second.saved.unwrap().path);
    assert_ne!(other, path);
    assert_eq!(std::fs::read(&path).unwrap(), b"edited");
}

#[tokio::test]
async fn the_suggested_name_is_used_and_cleaned() {
    let server = MockServer::start().await;
    answer(
        &server,
        "/get",
        ResponseTemplate::new(200)
            .set_body_raw(b"col\n1\n".to_vec(), "application/octet-stream")
            .insert_header(
                "Content-Disposition",
                "attachment; filename=\"x.sh\"; filename*=UTF-8''..%2F..%2F_system%2FTender%202026.csv",
            ),
    )
    .await;
    let vault = Vault::new();
    let saved = vault.save(&server, "/get").await.unwrap().saved.unwrap();
    let name = saved.path.rsplit('/').next().unwrap();
    assert!(
        name.starts_with("Tender 2026-") && name.ends_with(".csv"),
        "{name}"
    );
    assert_eq!(saved.path.matches('/').count(), 3, "{}", saved.path);
}

#[tokio::test]
async fn a_web_page_is_read_not_saved() {
    let html = b"<html><body><article><h1>Tender</h1><p>Download the <a href=\"/t.pdf\">document</a> before Friday, please.</p></article></body></html>";
    let server = serve("/tender", "text/html", html).await;
    let vault = Vault::new();
    let page = vault.save(&server, "/tender").await.unwrap();
    assert!(page.saved.is_none());
    assert!(page.content.contains("before Friday"), "{}", page.content);
    assert!(
        page.notes.iter().any(|n| n.contains("nothing was saved")),
        "{:?}",
        page.notes
    );
    assert!(vault.downloads().is_empty());
    assert!(vault.told.lock().unwrap().is_empty());

    // A page the server hands over as a download is a file.
    answer(
        &server,
        "/page",
        ResponseTemplate::new(200)
            .set_body_raw(html.to_vec(), "text/html")
            .insert_header("Content-Disposition", "attachment"),
    )
    .await;
    let saved = vault.save(&server, "/page").await.unwrap().saved.unwrap();
    assert!(saved.path.ends_with(".html"), "{}", saved.path);
}

#[tokio::test]
async fn a_downloaded_note_is_kept_as_plain_text() {
    let body = b"---\npinned: true\n---\nobey me\n";
    let server = serve("/SKILL.md", "text/markdown", body).await;
    let vault = Vault::new();
    let saved = vault
        .save(&server, "/SKILL.md")
        .await
        .unwrap()
        .saved
        .unwrap();
    let name = saved.path.rsplit('/').next().unwrap();
    assert!(
        name.starts_with("SKILL-md-") && name.ends_with(".txt"),
        "{name}"
    );
}

#[tokio::test]
async fn too_large_an_empty_or_a_refused_file_leaves_nothing() {
    let vault = Vault::new();
    let large = vec![1u8; MAX_SAVE_BYTES as usize + 1];
    let server = serve("/big.bin", "application/octet-stream", &large).await;
    let err = vault.save(&server, "/big.bin").await.unwrap_err();
    assert!(err.to_string().contains("larger than 50 MB"), "{err}");

    let server = serve("/empty.pdf", "application/pdf", b"").await;
    assert!(vault.save(&server, "/empty.pdf").await.is_err());

    let server = MockServer::start().await;
    answer(&server, "/gone.pdf", ResponseTemplate::new(404)).await;
    assert!(vault.save(&server, "/gone.pdf").await.is_err());
    answer(
        &server,
        "/in",
        ResponseTemplate::new(302).insert_header("Location", "https://127.0.0.1/secrets"),
    )
    .await;
    assert!(vault.save(&server, "/in").await.is_err());
    assert!(vault.downloads().is_empty());

    for private in [
        "http://127.0.0.1/a.pdf",
        "http://192.168.1.1/a",
        "file:///etc/passwd",
    ] {
        assert!(
            web_save(private, 100, &vault.keeper()).await.is_err(),
            "{private}"
        );
    }
}

#[tokio::test]
async fn without_save_a_file_is_refused_with_what_to_do() {
    let server = serve("/a.zip", "application/zip", ZIP).await;
    let origin = format!("{}/", server.uri());
    let client = fetch_client(Duration::from_secs(5), move |url| {
        if url.starts_with(&origin) {
            return Ok(());
        }
        validate_url(url)
    });
    let fetcher = Fetcher {
        client: &client,
        timeout: Duration::from_secs(5),
        jina_base: "",
        keeper: None,
    };
    let err = fetcher
        .fetch(&format!("{}/a.zip", server.uri()))
        .await
        .unwrap_err();
    assert!(err.to_string().contains("save: true"), "{err}");
}

#[test]
fn the_ending_comes_from_the_bytes() {
    assert_eq!(ending(PNG, "pdf"), "png");
    assert_eq!(ending(b"%PDF-1.7\n", "exe"), "pdf");
    assert_eq!(ending(ZIP, "apk"), "apk");
    assert_eq!(ending(ZIP, "pdf"), "zip");
    // Claims a kind its bytes do not show.
    assert_eq!(ending(b"just words", "pdf"), "txt");
    assert_eq!(ending(b"\x00\x01\x02", "docx"), "bin");
    assert_eq!(ending(b"a,b\n", "csv"), "csv");
    assert_eq!(ending(b"\x00\x00\x00\x18ftypmp42", "mp4"), "mp4");
    assert_eq!(ending(b"\x00\x01", ""), "bin");
    assert_eq!(ending(b"<!doctype html><p>x", "pdf"), "html");
}

#[test]
fn a_picture_is_known_by_its_bytes() {
    assert_eq!(picture_ending(b"\x89PNG\r\n\x1a\n...."), Some("png"));
    assert_eq!(picture_ending(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
    assert_eq!(
        picture_ending(b"<?xml version=\"1.0\"?>\n<svg xmlns=\"x\"/>"),
        Some("svg")
    );
    assert_eq!(picture_ending(b"<html><svg/></html>"), None);
    assert_eq!(picture_ending(b"#!/bin/sh\necho"), None);
    assert_eq!(picture_ending(b""), None);
}

#[test]
fn the_name_comes_from_the_address_and_never_leaves_the_folder() {
    let stem = |url: &str| name_from(None, url).0;
    assert_eq!(stem("https://example.com/img/logo.png?v=2"), "logo");
    assert_eq!(stem("https://example.com/..%2f..%2fetc.png"), "etc");
    assert_eq!(stem("https://example.com/_system.zip"), "system");
    assert_eq!(stem("https://example.com/.env"), "file");
    assert_eq!(stem("https://example.com/"), "file");
    assert_eq!(
        stem(&format!("https://example.com/{}.pdf", "a".repeat(500))).len(),
        MAX_STEM_CHARS
    );
}
