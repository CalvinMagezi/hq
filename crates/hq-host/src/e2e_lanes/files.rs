//! What a lane of our own engine can do besides reading and pressing: keep a file the app hands it,
//! or a PDF of its page, and copy itself into branches.
//!
//! A file crosses to HQ in pieces, because HQ reads each reply of this host as one line. The worker's
//! reply is held here, in memory, until HQ has read it or asks for the next one, and HQ is the one
//! that writes it down. Nothing is written on this computer.

use serde_json::{Map, Value, json};

use super::plain;

/// One piece of a held file, in base64 characters. A reply line may be 1 MiB.
const PIECE: usize = 600 * 1024;
/// The largest file or PDF held, in base64 characters: about 12 MiB of file.
const MAX_HELD: usize = 16 * 1024 * 1024;
/// What the engine may keep of a run's downloads, all together, and how many files.
const MAX_DOWNLOAD_BYTES: u64 = 5 * 1024 * 1024;
const MAX_DOWNLOADS: u64 = 10;

/// Test files a run may put into upload forms, and how much base64 they may be together (64 KiB).
const MAX_UPLOADS: usize = 5;
const MAX_UPLOAD_CHARS: usize = 87_400;

/// The files `e2e.open` gave, each a name and its bytes in base64.
pub(super) fn uploads(p: &Value) -> Result<Vec<(String, String)>, &'static str> {
    const BAD: &str = "uploads is up to 5 files, each a plain name and base64 data, 64 KB in all";
    let Some(given) = p.get("uploads").filter(|v| !v.is_null()) else {
        return Ok(Vec::new());
    };
    let files = given
        .as_array()
        .filter(|f| f.len() <= MAX_UPLOADS)
        .ok_or(BAD)?;
    let mut total = 0;
    let mut out: Vec<(String, String)> = Vec::new();
    for file in files {
        let name = file["name"]
            .as_str()
            .filter(|n| !n.starts_with(['.', ' ']) && plain(n, &['.', '-', '_', ' ']));
        let (Some(name), Some(data)) = (name, file["data"].as_str()) else {
            return Err(BAD);
        };
        total += data.len();
        if total > MAX_UPLOAD_CHARS || out.iter().any(|(n, _)| n == name) {
            return Err(BAD);
        }
        out.push((name.to_string(), data.to_string()));
    }
    Ok(out)
}

/// What the engine is given at init: each file may go to the run's own addresses and nowhere else.
pub(super) fn upload_specs(uploads: &[(String, String)], origins: &[String]) -> Value {
    uploads
        .iter()
        .map(|(name, data)| json!({ "name": name, "data": data, "origins": origins }))
        .collect()
}

/// The engine's download limits for a run that keeps files.
pub(super) fn download_policy() -> Value {
    json!({ "max_bytes": MAX_DOWNLOAD_BYTES, "max_files": MAX_DOWNLOADS })
}

/// The branch a request is for. `Err`: it names one badly.
pub(super) fn branch_of(request: &Value) -> Result<Option<&str>, ()> {
    match request.get("branch") {
        None => Ok(None),
        Some(b) => b.as_str().filter(|b| plain(b, &['-'])).map(Some).ok_or(()),
    }
}

/// Why this lane cannot be asked for `op`, or `None`.
pub(super) fn cannot(op: &str, branched: bool, meta: &Map<String, Value>) -> Option<&'static str> {
    let needs_ours = branched || matches!(op, "fork" | "pdf" | "download");
    if !needs_ours {
        return None;
    }
    if meta.get("engine") != Some(&json!("ekyuma")) {
        return Some("only an ekyuma run can be branched, or keep downloads and PDFs");
    }
    if matches!(op, "pdf" | "download") && meta.get("keep_files") != Some(&json!(true)) {
        return Some("this run keeps no files: start one with keep_files");
    }
    if op == "fork" && meta.get("data_limit_kb").is_some_and(|l| !l.is_null()) {
        return Some("a data limit cannot be kept across branches: start a run without one");
    }
    None
}

/// Takes a file's bytes out of the worker's reply and holds them, leaving their size in characters.
pub(super) fn hold(file: &mut Option<String>, op: &str, mut reply: Value) -> Value {
    let key = match op {
        "pdf" => "pdf",
        "download" => "data",
        _ => return reply,
    };
    let Some(data) = reply["result"]
        .as_object_mut()
        .and_then(|r| r.remove(key))
        .and_then(|d| match d {
            Value::String(s) => Some(s),
            _ => None,
        })
    else {
        return reply;
    };
    if data.len() > MAX_HELD {
        *file = None;
        return json!({ "id": reply["id"], "ok": false, "error": { "code": "too_large", "message": "this file is too large to send to HQ" } });
    }
    reply["result"]["held"] = json!(data.len());
    *file = Some(data);
    reply
}

/// The piece of the held file that starts at character `at`.
pub(super) fn piece(held: Option<&str>, at: u64) -> Value {
    let at = usize::try_from(at).unwrap_or(usize::MAX);
    match held.and_then(|h| h.get(at..h.len().min(at.saturating_add(PIECE)))) {
        Some(data) if !data.is_empty() => json!({ "ok": true, "result": { "data": data } }),
        _ => {
            json!({ "ok": false, "error": { "code": "no_piece", "message": "no file is held there: ask for it again" } })
        }
    }
}
