//! A picture `web_fetch` meets: saved in the vault, so a public logo or photo needs no `curl`.
//!
//! The address passed every check a page's does. The file is named by HQ from its address and its
//! bytes, never by the server, and only a file that really starts as a picture is kept.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

/// The vault folder saved pictures land in.
const FOLDER: &str = "Exports/Pictures";
const MAX_NAME_CHARS: usize = 60;

/// Where this HQ keeps saved pictures, or `None` when its settings cannot be read.
pub(super) fn folder() -> Option<PathBuf> {
    let config = hq_core::config::HqConfig::load_cached().ok()?;
    Some(config.vault_path.join(FOLDER))
}

/// The ending for `bytes`, read from the bytes themselves; the server's word is not enough.
fn ending(bytes: &[u8]) -> Option<&'static str> {
    let starts = |magic: &[u8]| bytes.starts_with(magic);
    if starts(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if starts(b"\xff\xd8\xff") {
        Some("jpg")
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        Some("gif")
    } else if starts(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("webp")
    } else if starts(b"\0\0\x01\0") {
        Some("ico")
    } else {
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_lowercase();
        let head = head.trim_start_matches('\u{feff}').trim_start();
        ((head.starts_with("<svg") || head.starts_with("<?xml") || head.starts_with("<!--"))
            && head.contains("<svg"))
        .then_some("svg")
    }
}

/// The last part of the address's path without its ending, in letters, digits and dashes.
fn stem(url: &str) -> String {
    let path = reqwest::Url::parse(url)
        .ok()
        .map(|u| u.path().to_string())
        .unwrap_or_default();
    let last = path.rsplit('/').find(|p| !p.is_empty()).unwrap_or("");
    let last = last.rsplit_once('.').map_or(last, |(name, _)| name);
    let clean: String = last
        .chars()
        .take(MAX_NAME_CHARS)
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let clean = clean.trim_matches('-');
    if clean.is_empty() { "picture" } else { clean }.to_string()
}

/// Saves the picture and says where. The same picture from the same address keeps one file.
pub(super) async fn save(folder: &Path, url: &str, bytes: &[u8]) -> Result<String> {
    let Some(ending) = ending(bytes) else {
        bail!(
            "{url} says it is a picture, but its content is not one HQ knows (png, jpg, gif, webp, svg, ico)"
        );
    };
    let hash = hex::encode(&Sha256::digest(bytes)[..4]);
    let name = format!("{}-{hash}.{ending}", stem(url));
    tokio::fs::create_dir_all(folder)
        .await
        .context("could not make the folder for pictures")?;
    tokio::fs::write(folder.join(&name), bytes)
        .await
        .context("could not save the picture")?;
    Ok(format!("{FOLDER}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_is_known_by_its_bytes() {
        assert_eq!(ending(b"\x89PNG\r\n\x1a\n...."), Some("png"));
        assert_eq!(ending(b"RIFF\0\0\0\0WEBPVP8 "), Some("webp"));
        assert_eq!(
            ending(b"<?xml version=\"1.0\"?>\n<svg xmlns=\"x\"/>"),
            Some("svg")
        );
        assert_eq!(ending(b"<html><svg/></html>"), None);
        assert_eq!(ending(b"#!/bin/sh\necho"), None);
        assert_eq!(ending(b""), None);
    }

    #[test]
    fn the_name_comes_from_the_address_and_never_leaves_the_folder() {
        assert_eq!(stem("https://example.com/img/logo.png?v=2"), "logo");
        assert_eq!(stem("https://example.com/..%2f..%2fetc.png"), "2f---2fetc");
        assert_eq!(stem("https://example.com/"), "picture");
    }
}
