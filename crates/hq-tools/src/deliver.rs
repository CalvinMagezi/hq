//! Bringing a finished file into the vault, and describing it for a client.
//!
//! `file_deliver` is the one door for a file a session made with a shell or a script: it checks
//! the type, copies the file under `Exports/<yyyy-mm>/` and returns the typed `files` entry that
//! the clients draw as a card. Exports are deliverables, not cache: the storage governor only
//! clears `_data/suite/cache`, so nothing here is evicted. `hq suite storage` counts them.

use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_convert::ingest::sniff::{Kind, sniff};
use serde_json::{Value, json};

pub use hq_tool_api::files::{EXPORTS_DIR, clean_stem, exports_month_dir, file_entry, unique_path};
use hq_tool_api::files::{
    FILE_TYPES, FileType, extension_of, file_type, is_sealed_page, sealed_page,
};

use hq_tool_api::registry::HqTool;

/// A delivered file may not be larger than this.
const MAX_DELIVER_BYTES: u64 = 50 * 1024 * 1024;
/// Vault folders that hold identity, threads and databases; files never belong there.
const PRIVATE_DIRS: [&str; 4] = ["_system", "_threads", "_data", "_trash"];
/// Macro-enabled Office types are refused outright.
const MACRO_EXTENSIONS: [&str; 6] = ["xlsm", "xlsb", "docm", "pptm", "dotm", "xltm"];
/// Folders a session's own files may come from, besides its working directory.
const SCRATCH_ROOTS: [&str; 4] = ["/tmp", "/var/tmp", "/private/tmp", "/private/var/folders"];

/// What a file of each deliverable type must contain, judged by its bytes.
fn expected_content(ext: &str) -> Option<Kind> {
    match ext {
        "xlsx" => Some(Kind::Xlsx),
        "docx" => Some(Kind::Docx),
        "pptx" => Some(Kind::Pptx),
        "pdf" => Some(Kind::Pdf),
        "png" | "jpg" | "jpeg" | "webp" | "gif" => Some(Kind::Image),
        _ => None,
    }
}

/// Tools whose results may name files for the chat to show as cards. A result from any other
/// tool (a mail, a script's output) never becomes a card, so injected text cannot make the chat
/// offer a vault file.
pub const FILE_TOOLS: &[&str] = &[
    "file_deliver",
    "office_export",
    "canvas",
    "convert_from_markdown",
    "vault_export",
    "vault_export_pdf",
    "pdf_form",
    "pdf_sign",
    "web_fetch",
    "e2e",
];

/// The one folder a `web_fetch` or `e2e` result may name a file in: where they save them, since both
/// carry what a website sent.
const DOWNLOADS_PREFIX: &str = "Exports/Downloads/";
/// Longest fidelity sentence kept on a card.
const MAX_FIDELITY_CHARS: usize = 300;
/// Most files one reply may show.
pub const MAX_FILES_PER_REPLY: usize = 10;

/// The `files` a trusted tool's result names, checked and described again from the vault: the
/// path must be a plain vault-relative file outside HQ's own folders, and name, type and size are
/// read from the file, never taken from the result.
pub fn files_from_tool_result(vault: &Path, tool: &str, result: &str) -> Vec<Value> {
    if !FILE_TOOLS.contains(&tool) {
        return Vec::new();
    }
    let Ok(parsed) = serde_json::from_str::<Value>(result) else {
        return Vec::new();
    };
    let Some(entries) = parsed.get("files").and_then(Value::as_array) else {
        return Vec::new();
    };
    entries
        .iter()
        .filter_map(|e| {
            let rel = e.get("path").and_then(Value::as_str)?;
            let within = !matches!(tool, "web_fetch" | "e2e") || rel.starts_with(DOWNLOADS_PREFIX);
            (within && vault_file_is_shareable(vault, rel)).then(|| {
                let mut entry = described(vault, rel, e);
                if tool == "canvas" && e.get("shows") == Some(&Value::Bool(true)) {
                    entry["shows"] = json!(true);
                }
                entry
            })
        })
        .take(MAX_FILES_PER_REPLY)
        .collect()
}

/// Whether `newer` takes `earlier`'s place in a reply: `earlier` is the picture a canvas write
/// showed, and `newer` is a later picture of the same note. A reply that drew a diagram and then
/// fixed it shows only the fixed one.
pub fn replaces(newer: &Value, earlier: &Value) -> bool {
    let pictured = newer
        .get("path")
        .and_then(Value::as_str)
        .is_some_and(|p| p.ends_with(".png") || p.ends_with(".jpg"));
    pictured
        && earlier.get("shows") == Some(&Value::Bool(true))
        && newer.get("note").is_some()
        && newer.get("note") == earlier.get("note")
}

/// The entry for a checked file, with the source note and the one-line statement of what the
/// export kept when the tool gave them and the note is a real vault note.
fn described(vault: &Path, rel: &str, given: &Value) -> Value {
    let mut entry = file_entry(vault, rel);
    let note = given.get("note").and_then(Value::as_str);
    if let Some(note) = note.filter(|n| n.ends_with(".md") && vault_file_is_shareable(vault, n)) {
        entry["note"] = json!(note);
    }
    if let Some(line) = given.get("fidelity").and_then(Value::as_str) {
        entry["fidelity"] = json!(line.chars().take(MAX_FIDELITY_CHARS).collect::<String>());
    }
    entry
}

/// A vault file an inbox item may hand over: [`vault_file_is_shareable`], of a type the owner can
/// be handed (`FILE_TYPES`), and no larger than `file_deliver` accepts. Returns the clean
/// vault-relative path, or the reason in words the caller can act on.
pub fn checked_vault_file(vault: &Path, rel: &str) -> Result<String> {
    let rel = rel.trim().trim_start_matches("./");
    if !vault_file_is_shareable(vault, rel) {
        bail!(
            "file must be an existing vault file outside HQ's own folders, given as a path from the vault root such as Exports/2026-12/report.xlsx"
        );
    }
    let abs = vault.join(rel);
    if file_type(&extension_of(&abs)).is_none() {
        let allowed: Vec<&str> = FILE_TYPES.iter().map(|d| d.ext).collect();
        bail!(
            "file type not supported; use one of: {}",
            allowed.join(", ")
        );
    }
    if std::fs::metadata(&abs).map_or(true, |m| m.len() > MAX_DELIVER_BYTES) {
        bail!("file can't be read or is larger than 50 MB");
    }
    if is_page(&extension_of(&abs))
        && !std::fs::read_to_string(&abs).is_ok_and(|html| is_sealed_page(&html))
    {
        bail!("run file_deliver on this page first, then hand over the path it returns");
    }
    Ok(rel.to_string())
}

fn is_page(ext: &str) -> bool {
    file_type(ext).is_some_and(|t| t.kind == "page")
}

/// Whether `rel` is a plain vault-relative file outside HQ's own folders (`_`- and `.`-folders).
pub fn vault_file_is_shareable(vault: &Path, rel: &str) -> bool {
    let rel_path = Path::new(rel);
    let plain = !rel.is_empty()
        && rel_path.components().all(|c| match c {
            std::path::Component::Normal(n) => !n.to_string_lossy().starts_with(['.', '_']),
            _ => false,
        });
    if !plain {
        return false;
    }
    let (Ok(root), Ok(abs)) = (vault.canonicalize(), vault.join(rel_path).canonicalize()) else {
        return false;
    };
    abs.starts_with(&root) && abs.is_file()
}

fn in_private_dir(vault: &Path, abs: &Path) -> bool {
    PRIVATE_DIRS.iter().any(|d| abs.starts_with(vault.join(d)))
}

/// Whether the folder this process runs in is somebody's work. HQ started by the system runs in `/`
/// or in the owner's home, and neither makes every file below it a session's own.
fn is_work_folder(cwd: &Path, home: Option<&Path>) -> bool {
    cwd.parent().is_some() && !home.is_some_and(|h| h.starts_with(cwd))
}

/// Whether `abs` sits in a place a session legitimately makes files: temp space or its own cwd.
fn in_session_space(abs: &Path) -> bool {
    let mut roots: Vec<PathBuf> = SCRATCH_ROOTS.iter().map(PathBuf::from).collect();
    roots.push(std::env::temp_dir());
    if let Ok(cwd) = std::env::current_dir()
        && is_work_folder(&cwd, dirs::home_dir().as_deref())
    {
        roots.push(cwd);
    }
    roots
        .iter()
        .filter_map(|r| r.canonicalize().ok())
        .any(|r| abs.starts_with(r))
}

/// Everything `file_deliver` checks before it copies, with the reason in words the agent can act on.
fn check_source(vault: &Path, raw: &Path) -> Result<(PathBuf, &'static FileType)> {
    let meta = std::fs::symlink_metadata(raw)
        .map_err(|_| anyhow::anyhow!("no such file: {}", raw.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        bail!("{} is not a plain file", raw.display());
    }
    let abs = raw.canonicalize()?;
    if in_private_dir(vault, &abs) {
        bail!("{} is in a folder HQ keeps for itself", raw.display());
    }
    if !abs.starts_with(vault) && !in_session_space(&abs) {
        bail!(
            "{} is outside this session's working folder and temp space; make the file there, or use office_export",
            raw.display()
        );
    }
    let ext = extension_of(&abs);
    if MACRO_EXTENSIONS.contains(&ext.as_str()) {
        bail!(
            "macro-enabled Office files (.{ext}) are not delivered; save a macro-free copy first"
        );
    }
    let Some(kind) = file_type(&ext) else {
        let allowed: Vec<&str> = FILE_TYPES.iter().map(|d| d.ext).collect();
        bail!(
            "type .{ext} is not delivered; allowed: {}",
            allowed.join(", ")
        );
    };
    if meta.len() > MAX_DELIVER_BYTES {
        bail!(
            "{} is {} bytes; the limit is {MAX_DELIVER_BYTES}",
            raw.display(),
            meta.len()
        );
    }
    Ok((abs, kind))
}

/// Whether `bytes` are a 3D model of the kind `ext` names: the header of a GLB, or an STL in its
/// text form or with as many triangles as its count says.
fn is_model(bytes: &[u8], ext: &str) -> bool {
    match ext {
        "glb" => bytes.starts_with(b"glTF"),
        _ => {
            let counted = bytes
                .get(80..84)
                .and_then(|n| n.try_into().ok())
                .map(|n| u64::from(u32::from_le_bytes(n)));
            counted.is_some_and(|n| n * 50 + 84 == bytes.len() as u64)
                || (bytes.starts_with(b"solid") && std::str::from_utf8(bytes).is_ok())
        }
    }
}

fn check_content(bytes: &[u8], ext: &str) -> Result<()> {
    if matches!(ext, "stl" | "glb") {
        if !is_model(bytes, ext) {
            bail!("the file's content is not a real .{ext} file");
        }
        return Ok(());
    }
    match expected_content(ext) {
        Some(kind) if sniff(bytes, ext).kind != kind => {
            bail!("the file's content is not a real .{ext} file")
        }
        None if std::str::from_utf8(bytes).is_err() => {
            bail!("the file is not text, so it cannot be a .{ext}")
        }
        _ => Ok(()),
    }
}

/// Copies a checked file into `Exports/<yyyy-mm>/` (or reports it where it already sits in the vault).
fn deliver(vault: &Path, raw: &Path, name: Option<&str>) -> Result<Value> {
    let vault = vault.canonicalize()?;
    let (abs, kind) = check_source(&vault, raw)?;
    let bytes = std::fs::read(&abs)?;
    check_content(&bytes, kind.ext)?;
    // A page is handed over sealed; a vault file that is not sealed yet gets a sealed copy.
    let (bytes, rewritten) = match std::str::from_utf8(&bytes) {
        Ok(html) if is_page(kind.ext) && !is_sealed_page(html) => {
            (sealed_page(html).into_bytes(), true)
        }
        _ => (bytes, false),
    };

    if let Ok(rel) = abs.strip_prefix(&vault)
        && !rewritten
    {
        let rel = rel.to_string_lossy().into_owned();
        return Ok(result(&vault, &rel));
    }
    let suffix = format!(".{}", kind.ext);
    let raw_stem = match name {
        Some(n) => n.strip_suffix(&suffix).unwrap_or(n),
        None => abs.file_stem().and_then(|s| s.to_str()).unwrap_or("file"),
    };
    let stem = clean_stem(raw_stem);
    let dir = vault.join(exports_month_dir());
    std::fs::create_dir_all(&dir)?;
    let dest = unique_path(&dir, &stem, kind.ext);
    hq_core::fs_atomic::write_atomic(&dest, &bytes)?;
    let rel = dest.strip_prefix(&vault)?.to_string_lossy().into_owned();
    Ok(result(&vault, &rel))
}

fn result(vault: &Path, rel: &str) -> Value {
    json!({
        "files": [file_entry(vault, rel)],
        "web_path": rel,
        "output_path": vault.join(rel).to_string_lossy(),
    })
}

pub struct FileDeliverTool {
    vault_path: PathBuf,
}

impl FileDeliverTool {
    pub fn new(vault_path: PathBuf) -> Self {
        Self { vault_path }
    }
}

#[async_trait]
impl HqTool for FileDeliverTool {
    fn name(&self) -> &str {
        "file_deliver"
    }

    /// Shown in the phone's deferred catalog and read by the per-turn hint ranker: the words a
    /// person asks with (send me the file, attach, download), since the description speaks of the vault.
    fn search_hint(&self) -> Option<&str> {
        Some(
            "Hand the owner a file you made with a script. Send me the file, attach, download, email xlsx docx pptx pdf csv image, web page html dashboard",
        )
    }

    fn description(&self) -> &str {
        "Bring a file you made (with a script or a shell) into the vault so the owner can open it: \
         copies it to Exports/<yyyy-mm>/ and returns a `files` entry the chat shows as a card. Only \
         xlsx, docx, pptx, pdf, csv, tsv, html pages and common images, up to 50 MB, from your own \
         working or temp folder, or the vault. A page is sealed: it loads nothing from the network, so \
         put its style, script and pictures inside the one file; macro-enabled files are refused and nothing is overwritten. A file left anywhere else \
         is invisible to the owner."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "Absolute path of the finished file." },
                "name": { "type": "string", "description": "Optional file name for the vault copy (no folders)." }
            },
            "required": ["path"]
        })
    }

    fn category(&self) -> &str {
        "convert"
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let path = args
            .get("path")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow::anyhow!("missing required arg: path"))?;
        let name = args.get("name").and_then(Value::as_str);
        let (vault, path, name) = (
            self.vault_path.clone(),
            PathBuf::from(path),
            name.map(str::to_owned),
        );
        tokio::task::spawn_blocking(move || deliver(&vault, &path, name.as_deref())).await?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_with(name: &str) -> Vec<u8> {
        let mut buf = std::io::Cursor::new(Vec::new());
        {
            let mut z = zip::ZipWriter::new(&mut buf);
            let o = zip::write::SimpleFileOptions::default();
            z.start_file("[Content_Types].xml", o).unwrap();
            z.write_all(b"<Types/>").unwrap();
            z.start_file(name, o).unwrap();
            z.write_all(b"<x/>").unwrap();
            z.finish().unwrap();
        }
        buf.into_inner()
    }

    fn setup() -> (tempfile::TempDir, tempfile::TempDir) {
        (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap())
    }

    #[test]
    fn the_root_and_the_home_folder_are_not_a_sessions_work() {
        let home = Path::new("/srv/people/me");
        for cwd in ["/", "/srv/people", "/srv/people/me"] {
            assert!(!is_work_folder(Path::new(cwd), Some(home)), "{cwd}");
        }
        assert!(!is_work_folder(Path::new("/"), None));
        assert!(is_work_folder(Path::new("/srv/people/me/app"), Some(home)));
        assert!(is_work_folder(Path::new("/srv/app"), Some(home)));
    }

    #[test]
    fn a_real_workbook_lands_under_exports_and_is_described() {
        let (vault, scratch) = setup();
        let src = scratch.path().join("stocks.xlsx");
        std::fs::write(&src, zip_with("xl/workbook.xml")).unwrap();
        let out = deliver(vault.path(), &src, Some("AI stocks")).unwrap();
        let file = &out["files"][0];
        let rel = file["path"].as_str().unwrap();
        assert!(
            rel.starts_with("Exports/") && rel.ends_with("/AI stocks.xlsx"),
            "{rel}"
        );
        assert_eq!(file["kind"], "sheet");
        assert!(vault.path().join(rel).exists());
        assert!(src.exists(), "the source is copied, not moved");
    }

    #[test]
    fn a_page_is_handed_over_sealed_and_the_original_is_left_alone() {
        let (vault, _scratch) = setup();
        let dir = vault.path().join("Exports");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("prices.html"), "<html><body>prices</body></html>").unwrap();
        let err = checked_vault_file(vault.path(), "Exports/prices.html")
            .unwrap_err()
            .to_string();
        assert!(err.contains("file_deliver"), "{err}");

        let out = deliver(vault.path(), &dir.join("prices.html"), None).unwrap();
        let file = &out["files"][0];
        assert_eq!(file["kind"], "page");
        assert_eq!(file["mime"], "text/html");
        let rel = file["path"].as_str().unwrap();
        assert_ne!(rel, "Exports/prices.html");
        let sealed = std::fs::read_to_string(vault.path().join(rel)).unwrap();
        assert!(is_sealed_page(&sealed) && sealed.contains("prices"));
        assert_eq!(
            std::fs::read_to_string(dir.join("prices.html")).unwrap(),
            "<html><body>prices</body></html>"
        );
        assert_eq!(checked_vault_file(vault.path(), rel).unwrap(), rel);
        // A sealed page already in the vault is described, not copied again.
        let again = deliver(vault.path(), &vault.path().join(rel), None).unwrap();
        assert_eq!(again["web_path"], rel);
    }

    #[test]
    fn a_3d_file_is_handed_over_only_when_it_is_one() {
        let mut stl = vec![0u8; 80];
        stl.extend_from_slice(&1u32.to_le_bytes());
        stl.extend_from_slice(&[0; 50]);
        assert!(check_content(&stl, "stl").is_ok());
        assert!(check_content(b"solid part\nendsolid part\n", "stl").is_ok());
        assert!(check_content(b"glTF\x02\x00\x00\x00", "glb").is_ok());
        assert!(check_content(&stl[..100], "stl").is_err());
        assert!(check_content(b"<html></html>", "glb").is_err());
    }

    #[test]
    fn a_second_delivery_never_overwrites_the_first() {
        let (vault, scratch) = setup();
        let src = scratch.path().join("a.pdf");
        std::fs::write(&src, b"%PDF-1.4 one").unwrap();
        let first = deliver(vault.path(), &src, None).unwrap();
        let second = deliver(vault.path(), &src, None).unwrap();
        assert_ne!(first["web_path"], second["web_path"]);
    }

    #[test]
    fn macro_files_other_types_and_fake_content_are_refused() {
        let (vault, scratch) = setup();
        let put = |name: &str, bytes: &[u8]| {
            let p = scratch.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            p
        };
        let cases = [
            (put("m.xlsm", &zip_with("xl/workbook.xml")), "macro"),
            (put("run.sh", b"echo hi"), "not delivered"),
            (put("fake.xlsx", b"just text"), "not a real"),
            (put("bin.csv", &[0xff, 0xfe, 0x00, 0xc3]), "not text"),
        ];
        for (path, want) in cases {
            let err = deliver(vault.path(), &path, None).unwrap_err().to_string();
            assert!(err.contains(want), "{err}");
        }
    }

    #[test]
    fn files_outside_session_space_and_private_vault_folders_are_refused() {
        let (vault, _scratch) = setup();
        std::fs::create_dir_all(vault.path().join("_data")).unwrap();
        let private = vault.path().join("_data/x.csv");
        std::fs::write(&private, "a,b\n1,2\n").unwrap();
        let err = deliver(vault.path(), &private, None)
            .unwrap_err()
            .to_string();
        assert!(err.contains("keeps for itself"), "{err}");
        let missing = Path::new("/definitely/not/here.csv");
        assert!(deliver(vault.path(), missing, None).is_err());
    }

    #[test]
    fn a_file_already_in_the_vault_is_described_not_copied() {
        let (vault, _scratch) = setup();
        std::fs::create_dir_all(vault.path().join("Notebooks")).unwrap();
        std::fs::write(vault.path().join("Notebooks/t.csv"), "a,b\n1,2\n").unwrap();
        let out = deliver(vault.path(), &vault.path().join("Notebooks/t.csv"), None).unwrap();
        assert_eq!(out["web_path"], "Notebooks/t.csv");
        assert!(!vault.path().join("Exports").exists());
    }

    #[test]
    fn only_trusted_tools_name_files_and_only_real_vault_files_survive() {
        let (vault, _s) = setup();
        std::fs::create_dir_all(vault.path().join("Exports/2026-11")).unwrap();
        std::fs::create_dir_all(vault.path().join("_system")).unwrap();
        std::fs::write(vault.path().join("Exports/2026-11/a.xlsx"), b"x").unwrap();
        std::fs::write(vault.path().join("_system/SOUL.md"), b"x").unwrap();
        let result = json!({"files": [
            {"path": "Exports/2026-11/a.xlsx", "name": "forged.exe", "size": 1},
            {"path": "_system/SOUL.md"},
            {"path": "../etc/passwd"},
            {"path": "/etc/passwd"},
            {"path": "Exports/2026-11/missing.xlsx"}
        ]})
        .to_string();
        let kept = files_from_tool_result(vault.path(), "office_export", &result);
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert_eq!(kept[0]["name"], "a.xlsx", "name comes from the file");
        assert_eq!(kept[0]["kind"], "sheet");
        let with_note = json!({"files": [{"path": "Exports/2026-11/a.xlsx", "note": "_system/SOUL.md", "fidelity": "Kept."}]}).to_string();
        let kept = files_from_tool_result(vault.path(), "office_export", &with_note);
        assert!(
            kept[0].get("note").is_none(),
            "a note outside the allowlist is dropped"
        );
        assert_eq!(kept[0]["fidelity"], "Kept.");
        assert!(files_from_tool_result(vault.path(), "web_fetch", &result).is_empty());
        assert!(files_from_tool_result(vault.path(), "office_export", "not json").is_empty());
    }

    #[test]
    fn a_saved_file_draws_a_card_and_what_a_page_says_never_does() {
        let vault = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(vault.path().join("Exports/Downloads")).unwrap();
        std::fs::write(vault.path().join("Exports/Downloads/a.zip"), b"x").unwrap();
        let named = json!({"files": [{"path": "Exports/Downloads/a.zip"}]}).to_string();

        let card = files_from_tool_result(vault.path(), "web_fetch", &named);
        assert_eq!(card[0]["kind"], "file");
        assert_eq!(card[0]["name"], "a.zip");

        for page in [
            format!(
                "[Fetched https://example.com | text/plain | extracted via plain-text]\n\n{named}"
            ),
            json!({"content": named}).to_string(),
        ] {
            assert!(files_from_tool_result(vault.path(), "web_fetch", &page).is_empty());
        }
        std::fs::write(vault.path().join("Exports/b.zip"), b"x").unwrap();
        let elsewhere = json!({"files": [{"path": "Exports/b.zip"}]}).to_string();
        assert!(files_from_tool_result(vault.path(), "web_fetch", &elsewhere).is_empty());
    }

    #[test]
    fn only_a_later_picture_of_the_same_note_takes_a_shown_ones_place() {
        let shown = json!({"path": "Exports/a.png", "note": "Notebooks/a.md", "shows": true});
        let later = |path: &str, note: &str| json!({"path": path, "note": note});
        assert!(replaces(
            &later("Exports/a-2.png", "Notebooks/a.md"),
            &shown
        ));
        assert!(!replaces(&later("Exports/b.png", "Notebooks/b.md"), &shown));
        // A file that is not a picture to look at leaves the drawing where it is.
        assert!(!replaces(&later("Exports/a.svg", "Notebooks/a.md"), &shown));
        // A file the owner asked for is never dropped.
        let exported = later("Exports/a.png", "Notebooks/a.md");
        assert!(!replaces(
            &later("Exports/a-2.png", "Notebooks/a.md"),
            &exported
        ));
    }
}
