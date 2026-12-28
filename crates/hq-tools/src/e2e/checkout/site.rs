//! The files of a checkout as the answers of a sealed lane: one recording line per address, the way
//! the engine writes its own. No server, no port and no name lookup is involved.

use super::ORIGIN;
use anyhow::{Context, Result, bail};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use url::Url;

/// The most one file may be. A larger one is left out and named in the reply.
const MAX_FILE: u64 = 2 * 1024 * 1024;
/// The most all of them may be. The engine holds them in memory on a phone.
const MAX_TOTAL: u64 = 8 * 1024 * 1024;
const MAX_FILES: usize = 1_000;
/// Folder entries looked at before giving up on a root that is not a site.
const MAX_ENTRIES: usize = 20_000;

/// The files under one folder of a checkout, by the address a page asks for them at.
pub(super) struct Site {
    files: BTreeMap<String, File>,
    /// `/folder` to `/folder/`, as a server would.
    folders: Vec<(String, String)>,
    /// Other addresses that answer with a file: one with a query, say.
    aliases: BTreeMap<String, String>,
    /// Files too large to take.
    pub(super) left_out: Vec<String>,
}

struct File {
    kind: &'static str,
    bytes: Vec<u8>,
}

fn kind(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" | "mjs" | "cjs" => "text/javascript; charset=utf-8",
        "json" | "map" => "application/json",
        "webmanifest" => "application/manifest+json",
        "txt" | "md" => "text/plain; charset=utf-8",
        "csv" => "text/csv; charset=utf-8",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "avif" => "image/avif",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        _ => return None,
    })
}

/// A path inside `checkout` named relative to it, with no way out: `..`, an absolute path and a
/// link that leads elsewhere are refused.
pub(super) fn folder(checkout: &Path, name: &str) -> Result<PathBuf> {
    let name = name.trim().trim_matches('/');
    let relative = Path::new(name);
    if relative
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        bail!("root is a folder inside your checkout, with no `..`");
    }
    let base = checkout
        .canonicalize()
        .context("the checkout is not there")?;
    let found = base
        .join(relative)
        .canonicalize()
        .with_context(|| format!("there is no folder {name} in the checkout"))?;
    if !found.starts_with(&base) || !found.is_dir() {
        bail!("root is a folder inside your checkout");
    }
    Ok(found)
}

/// The address of `path` under the site's root, encoded as a browser would ask for it.
fn address(path: &str) -> Option<String> {
    let mut url = Url::parse(ORIGIN).ok()?;
    url.path_segments_mut()
        .ok()?
        .clear()
        .extend(path.split('/'));
    Some(url.to_string())
}

impl Site {
    /// Reads the site under `root`. Hidden files, `node_modules`, build output and links are never
    /// taken.
    pub(super) fn read(root: &Path) -> Result<Self> {
        let mut site = Site {
            files: BTreeMap::new(),
            folders: Vec::new(),
            aliases: BTreeMap::new(),
            left_out: Vec::new(),
        };
        let (mut seen, mut total) = (0usize, 0u64);
        let mut queue = vec![(root.to_path_buf(), String::new())];
        while let Some((dir, under)) = queue.pop() {
            let entries = std::fs::read_dir(&dir)
                .with_context(|| format!("could not list {}", under.as_str()))?;
            for entry in entries.flatten() {
                seen += 1;
                if seen > MAX_ENTRIES {
                    bail!(
                        "that folder is too big to be a site: pass `root`, the site's own folder"
                    );
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || matches!(name.as_str(), "node_modules" | "target") {
                    continue;
                }
                let path = format!("{under}{name}");
                // `file_type` does not follow a link, so a link is neither and is skipped.
                let Ok(found) = entry.file_type() else {
                    continue;
                };
                if found.is_dir() {
                    queue.push((entry.path(), format!("{path}/")));
                    continue;
                }
                let (true, Some(kind)) = (found.is_file(), kind(&entry.path())) else {
                    continue;
                };
                let size = entry.metadata().map_or(u64::MAX, |m| m.len());
                if size > MAX_FILE {
                    site.left_out.push(path);
                    continue;
                }
                total += size;
                if total > MAX_TOTAL || site.files.len() >= MAX_FILES {
                    bail!(
                        "that folder holds more than a page check can take ({} MB or {MAX_FILES} files): pass `root`, the site's own folder",
                        MAX_TOTAL / 1024 / 1024
                    );
                }
                let bytes = std::fs::read(entry.path())
                    .with_context(|| format!("could not read {path}"))?;
                let Some(at) = address(&path) else {
                    continue;
                };
                if name == "index.html" {
                    let dir = under.trim_end_matches('/');
                    if let Some(slash) = address(&under) {
                        site.aliases.insert(slash.clone(), at.clone());
                        if !dir.is_empty()
                            && let Some(bare) = address(dir)
                        {
                            site.folders.push((bare, slash));
                        }
                    }
                }
                site.files.insert(at, File { kind, bytes });
            }
        }
        if site.files.is_empty() {
            bail!("there is no page or script in that folder");
        }
        Ok(site)
    }

    pub(super) fn count(&self) -> usize {
        self.files.len()
    }

    /// The file an address asks for, whatever its query.
    fn file_for(&self, url: &str) -> Option<&String> {
        let plain = url.split(['?', '#']).next()?;
        self.files
            .get_key_value(plain)
            .map(|(k, _)| k)
            .or_else(|| self.aliases.get(plain))
    }

    /// Lets `url` answer as the file it asks for, when there is one.
    pub(super) fn alias(&mut self, url: &str) {
        let asked = url.split('#').next().unwrap_or(url);
        if !self.files.contains_key(asked)
            && !self.aliases.contains_key(asked)
            && let Some(file) = self.file_for(asked).cloned()
        {
            self.aliases.insert(asked.to_string(), file);
        }
    }

    /// Lets every address with a query that the site's own files write out answer as its file:
    /// `app.js?v=3` is `app.js`. A query made up while the page runs cannot be known, and the
    /// engine reports addresses without theirs, so such a request stays unanswered.
    pub(super) fn alias_written_queries(&mut self, page: &str) {
        let mut found = Vec::new();
        for (at, file) in &self.files {
            let Ok(text) = std::str::from_utf8(&file.bytes) else {
                continue;
            };
            let bases = [Url::parse(at), Url::parse(page)];
            let words = text.split(['"', '\'', '`', '(', ')', '<', '>']);
            for word in words
                .filter(|w| w.contains('?') && w.len() <= 300 && !w.contains(char::is_whitespace))
            {
                let word = word.replace("&amp;", "&");
                found.extend(
                    bases
                        .iter()
                        .flatten()
                        .filter_map(|base| base.join(&word).ok())
                        .map(String::from),
                );
                if found.len() > MAX_FILES {
                    break;
                }
            }
        }
        for url in found {
            self.alias(&url);
        }
    }

    /// The recording the sealed lane plays.
    pub(super) fn tape(&self) -> String {
        let mut out = String::new();
        let mut line = |url: &str, status: u16, header: (&str, &str), body: &[u8]| {
            let mut entry = json!({
                "method": "GET",
                "url": url,
                "status": status,
                "headers": [[header.0, header.1]],
                "wire": body.len(),
                "unpacked": body.len(),
            });
            match std::str::from_utf8(body) {
                Ok(text) => entry["text"] = json!(text),
                Err(_) => entry["bytes"] = json!(body),
            }
            out.push_str(&entry.to_string());
            out.push('\n');
        };
        for (url, file) in &self.files {
            line(url, 200, ("content-type", file.kind), &file.bytes);
        }
        for (url, target) in &self.aliases {
            if let Some(file) = self.files.get(target) {
                line(url, 200, ("content-type", file.kind), &file.bytes);
            }
        }
        for (from, to) in &self.folders {
            line(from, 301, ("location", to), b"");
        }
        out
    }
}
