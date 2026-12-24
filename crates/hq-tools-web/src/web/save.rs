//! Keeping what an address holds in the vault: a file `web_fetch` is asked to save, and a picture it
//! meets on the way.
//!
//! The address passed every check a page's does. HQ picks the folder and the name, the ending is read
//! from the bytes, nothing is unpacked, run or made executable, and nothing is overwritten. Each file
//! is reported to [`OnSaved`], which records that it came from outside: reading it later counts as
//! outside text.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use hq_convert::ingest::sniff::{By, Kind, sniff};
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;

use super::*;

/// The vault folder for pictures met while reading.
const PICTURES: &str = "Exports/Pictures";
/// The vault folder for files the model was asked to keep, by month.
const DOWNLOADS: &str = "Exports/Downloads";
/// The largest file kept: the same limit HQ has for handing a file to the owner.
pub(super) const MAX_SAVE_BYTES: u64 = 50 * 1024 * 1024;
const MAX_STEM_CHARS: usize = 60;
const MAX_EXTENSION_CHARS: usize = 8;

/// Told the vault-relative path of each file kept.
pub type OnSaved = Arc<dyn Fn(&str) + Send + Sync>;

/// The vault that saved files go into.
#[derive(Clone)]
pub struct Keeper {
    vault: PathBuf,
    on_saved: Option<OnSaved>,
}

/// A file kept because the caller asked for it.
#[derive(Debug, Clone, Serialize)]
pub struct SavedFile {
    /// Vault-relative.
    pub path: String,
    pub bytes: u64,
}

impl Keeper {
    pub fn new(vault: impl Into<PathBuf>, on_saved: Option<OnSaved>) -> Self {
        Self {
            vault: vault.into(),
            on_saved,
        }
    }

    /// Keeps a picture met while reading and says where. The same picture from the same address
    /// keeps one file.
    pub(super) async fn picture(&self, url: &str, bytes: &[u8]) -> Result<String> {
        let Some(ending) = picture_ending(bytes) else {
            bail!(
                "{url} says it is a picture, but its content is not one HQ knows (png, jpg, gif, webp, svg, ico)"
            );
        };
        let (stem, _) = name_from(None, url);
        let mut incoming = self.incoming(PICTURES).await?;
        incoming
            .write_all(bytes)
            .context("could not save the picture")?;
        self.place(incoming, PICTURES, &stem, &Sha256::digest(bytes), ending)
    }

    /// An empty file in `folder` to download into. It is removed unless [`Keeper::place`] keeps it.
    async fn incoming(&self, folder: &str) -> Result<NamedTempFile> {
        let folder = self.vault.join(folder);
        tokio::fs::create_dir_all(&folder)
            .await
            .context("could not make the folder for saved files")?;
        NamedTempFile::new_in(&folder).context("could not make a file to save into")
    }

    /// Gives a downloaded file its name. A file already there with the same bytes is reused, and one
    /// with other bytes is never written over.
    fn place(
        &self,
        incoming: NamedTempFile,
        folder: &str,
        stem: &str,
        digest: &[u8],
        ending: &str,
    ) -> Result<String> {
        let dir = self.vault.join(folder);
        let name = format!("{stem}-{}", hex::encode(&digest[..4]));
        let mut dest = dir.join(format!("{name}.{ending}"));
        let same = dest.exists()
            && std::fs::read(&dest).is_ok_and(|old| Sha256::digest(old).as_slice() == digest);
        if !same {
            if dest.exists() {
                dest = hq_tool_api::files::unique_path(&dir, &name, ending);
            }
            // Two calls for one address can run at once; the other's copy is then the file.
            if let Err(e) = incoming.persist_noclobber(&dest)
                && !std::fs::read(&dest).is_ok_and(|old| Sha256::digest(old).as_slice() == digest)
            {
                return Err(anyhow::Error::from(e.error).context("could not save the file"));
            }
        }
        let file = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let rel = format!("{folder}/{file}");
        if let Some(told) = &self.on_saved {
            told(&rel);
        }
        Ok(rel)
    }
}

/// `Exports/Downloads/<yyyy-mm>` for today.
fn downloads_folder() -> String {
    format!("{DOWNLOADS}/{}", chrono::Local::now().format("%Y-%m"))
}

/// Writes the body into `into` without holding it in memory, and returns its size and digest.
async fn download(
    mut response: reqwest::Response,
    into: &mut NamedTempFile,
) -> Result<(u64, Vec<u8>)> {
    let too_large = || {
        anyhow::anyhow!(
            "Not saved: the file is larger than {} MB, the most HQ keeps from a link.",
            MAX_SAVE_BYTES / (1024 * 1024)
        )
    };
    if response
        .content_length()
        .is_some_and(|n| n > MAX_SAVE_BYTES)
    {
        return Err(too_large());
    }
    let mut digest = Sha256::new();
    let mut size = 0u64;
    while let Some(chunk) = response
        .chunk()
        .await
        .context("the download stopped part way, so nothing was saved")?
    {
        size += chunk.len() as u64;
        if size > MAX_SAVE_BYTES {
            return Err(too_large());
        }
        digest.update(&chunk);
        into.write_all(&chunk).context("could not save the file")?;
    }
    if size == 0 {
        bail!("Not saved: the address sent an empty file.");
    }
    Ok((size, digest.finalize().to_vec()))
}

/// The ending for a picture, read from the bytes themselves; the server's word is not enough.
fn picture_ending(bytes: &[u8]) -> Option<&'static str> {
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

/// The ending for a saved file. What the bytes are wins over what the address or server claims.
fn ending(bytes: &[u8], claimed: &str) -> String {
    if let Some(picture) = picture_ending(bytes) {
        return picture.into();
    }
    // Kinds a file's own first bytes show.
    let signed = |kind: Kind| {
        matches!(
            kind,
            Kind::Pdf
                | Kind::Image
                | Kind::Zip
                | Kind::Docx
                | Kind::Xlsx
                | Kind::Pptx
                | Kind::Odt
                | Kind::Ods
                | Kind::Odp
                | Kind::Epub
                | Kind::Doc
                | Kind::Xls
                | Kind::Ppt
        )
    };
    let sniffed = sniff(bytes, claimed);
    let kind = sniffed.kind;
    let claimed_kind = Kind::from_extension(claimed);
    // Only the bytes count here: a kind taken from the name alone proves nothing.
    if signed(kind) && sniffed.by != By::Extension {
        let zip_family = ["apk", "aab", "jar", "kmz", "cbz", "whl"].contains(&claimed);
        return match kind {
            _ if claimed_kind == kind => claimed.into(),
            Kind::Zip if zip_family => claimed.into(),
            Kind::Image => "bin".into(),
            _ => kind.label().into(),
        };
    }
    let text = !bytes.iter().take(1024).any(|b| *b == 0);
    match claimed {
        _ if kind == Kind::Html => "html".into(),
        // Claims to be a PDF, a zip or a document, and its bytes say otherwise.
        _ if signed(claimed_kind) || claimed.is_empty() => if text { "txt" } else { "bin" }.into(),
        _ => claimed.into(),
    }
}

/// The name part and the claimed ending, from the server's suggested name or the address. Only
/// letters, digits, spaces and `-_()` survive, so a name can never leave its folder.
fn name_from(disposition: Option<&str>, url: &str) -> (String, String) {
    let from_url = || {
        let path = reqwest::Url::parse(url).ok()?.path().to_string();
        let last = path.rsplit('/').find(|p| !p.is_empty())?.to_string();
        Some(decoded(&last))
    };
    let raw = disposition
        .and_then(disposition_name)
        .or_else(from_url)
        .unwrap_or_default();
    let raw = raw
        .rsplit(['/', '\\'])
        .find(|p| !p.is_empty())
        .unwrap_or("");
    let (mut stem, mut claimed) = match raw.rsplit_once('.') {
        Some((stem, ext))
            if !ext.is_empty()
                && ext.len() <= MAX_EXTENSION_CHARS
                && ext.chars().all(|c| c.is_ascii_alphanumeric()) =>
        {
            (stem.to_string(), ext.to_ascii_lowercase())
        }
        _ => (raw.to_string(), String::new()),
    };
    // A downloaded `.md` would be read as a note of the owner's, so it is kept as plain text.
    if ["md", "markdown", "mdx"].contains(&claimed.as_str()) {
        stem = format!("{stem}-{claimed}");
        claimed = "txt".into();
    }
    let short: String = stem.chars().take(MAX_STEM_CHARS).collect();
    let clean = hq_tool_api::files::clean_stem(&short);
    // A leading `_` marks a folder or file HQ keeps to itself.
    let clean = clean.trim_matches(['_', '-', ' ']);
    let clean = if clean.is_empty() { "file" } else { clean };
    (clean.to_string(), claimed)
}

fn decoded(raw: &str) -> String {
    percent_encoding::percent_decode_str(raw)
        .decode_utf8_lossy()
        .into_owned()
}

/// The name in a `Content-Disposition` header, the encoded form first.
fn disposition_name(header: &str) -> Option<String> {
    let mut plain = None;
    for part in header.split(';') {
        let Some((key, value)) = part.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches('"');
        match key.trim().to_ascii_lowercase().as_str() {
            "filename*" => {
                if let Some(encoded) = value.splitn(3, '\'').nth(2) {
                    return Some(decoded(encoded));
                }
            }
            "filename" => plain = Some(value.to_string()),
            _ => {}
        }
    }
    plain
}

/// The ending a media type implies, for an address that names none.
fn ending_of_type(content_type: &str) -> &'static str {
    match content_type.split(';').next().unwrap_or_default().trim() {
        "text/csv" => "csv",
        "application/json" => "json",
        "text/plain" => "txt",
        "text/calendar" => "ics",
        "text/vcard" => "vcf",
        "video/mp4" => "mp4",
        "audio/mpeg" => "mp3",
        "audio/mp4" => "m4a",
        "audio/ogg" => "ogg",
        "application/gzip" => "gz",
        "application/vnd.android.package-archive" => "apk",
        _ => "",
    }
}

impl Fetcher<'_> {
    /// Keeps the file at `url` in the vault. An ordinary web page is not a file: its text comes back
    /// instead, so the model can find the file's own link in it.
    pub(super) async fn keep(&self, url: &str) -> Result<FetchedPage> {
        let Some(keeper) = &self.keeper else {
            bail!("Files cannot be saved from here.");
        };
        let answer = self.get(url).await?;
        let disposition = answer
            .response
            .headers()
            .get("content-disposition")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let Answer {
            response,
            final_url,
            content_type,
        } = answer;
        let folder = downloads_folder();
        let mut incoming = keeper.incoming(&folder).await?;
        let (size, digest) = download(response, &mut incoming).await?;
        let bytes = tokio::fs::read(incoming.path())
            .await
            .context("could not read the file back")?;

        let attachment = disposition.as_deref().is_some_and(|d| {
            d.trim_start()
                .to_ascii_lowercase()
                .starts_with("attachment")
        });
        let (stem, mut claimed) = name_from(disposition.as_deref(), &final_url);
        if claimed.is_empty() {
            claimed = ending_of_type(&content_type).into();
        }
        let ending = ending(&bytes, &claimed);
        // A page can start like an SVG (a comment, then inline art), so that alone is not a file.
        let signed_file = picture_ending(&bytes).is_some_and(|e| e != "svg")
            || bytes.starts_with(b"%PDF-")
            || bytes.starts_with(b"PK\x03\x04");
        if !attachment && !signed_file && (ending == "html" || content_type.contains("text/html")) {
            let mut page = self.page(url, final_url, content_type, &bytes).await?;
            page.notes.push("this address is a web page, not a file, so nothing was saved; if the file is linked from the page, fetch that link with save: true".into());
            return Ok(page);
        }
        let path = keeper.place(incoming, &folder, &stem, &digest, &ending)?;

        let mut notes = Vec::new();
        let kind = classify_body(&content_type, &bytes);
        let readable =
            ending == "pdf" || (kind != BodyKind::Binary && bytes.len() <= MAX_BODY_BYTES);
        let text = if readable {
            match self
                .extract(url, &final_url, &content_type, &bytes, &mut notes)
                .await
            {
                Ok((text, _)) => strip_invisible(&text),
                Err(e) => {
                    notes.push(format!("saved, but its text could not be read: {e}"));
                    String::new()
                }
            }
        } else {
            String::new()
        };
        match ending.as_str() {
            "docx" | "xlsx" | "pptx" => {
                notes.push("to read it, call office_open with the saved path".into())
            }
            "zip" => notes.push("saved as it is; HQ does not unpack it".into()),
            _ => {}
        }
        Ok(FetchedPage {
            url: url.to_string(),
            final_url,
            content_type,
            method: METHOD_SAVED,
            total_chars: text.len(),
            content: text,
            truncated: false,
            notes,
            saved: Some(SavedFile { path, bytes: size }),
        })
    }
}

#[cfg(test)]
#[path = "save_tests.rs"]
mod tests;
