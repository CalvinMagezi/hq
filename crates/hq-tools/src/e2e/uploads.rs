//! Test files a run may put into an app's upload forms.
//!
//! The tester writes them into the `start` call, or asks for a tiny sample picture or PDF. Nothing is
//! read from a disk or the vault, so a run can send an app only what its tester could have typed into
//! it. The computer's host lets each file go to the run's own addresses and nowhere else, and the
//! owner's card names them.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::*;

/// Files one run may hold, and what they may weigh together: they travel inside the `start` call.
const MAX_FILES: usize = 5;
const MAX_BYTES: usize = 64 * 1024;
const MAX_NAME: usize = 64;

/// A one pixel picture and an empty one page PDF, for a file given by name alone.
const SAMPLE_PNG: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR42mMwTpsJAAICATNoejH4AAAAAElFTkSuQmCC";
const SAMPLE_PDF: &str = "%PDF-1.4\n1 0 obj\n<</Type/Catalog/Pages 2 0 R>>\nendobj\n2 0 obj\n<</Type/Pages/Kids[3 0 R]/Count 1>>\nendobj\n3 0 obj\n<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]>>\nendobj\nxref\n0 4\n0000000000 65535 f \n0000000009 00000 n \n0000000054 00000 n \n0000000105 00000 n \ntrailer\n<</Size 4/Root 1 0 R>>\nstartxref\n170\n%%EOF\n";

/// Whether `start` gave files.
pub(super) fn asked(args: &Value) -> bool {
    match args.get("uploads") {
        None | Some(Value::Null) => false,
        Some(Value::Array(a)) => !a.is_empty(),
        Some(_) => true,
    }
}

/// A file's name: nothing that could be a path, or write a line of its own on a card.
fn named(name: &str) -> bool {
    name.len() <= MAX_NAME && !name.starts_with(['.', ' ']) && plain(name, &['.', '-', '_', ' '])
}

/// The names of the files `start` gave, in the order given.
pub(super) fn names(args: &Value) -> Vec<String> {
    let files = args.get("uploads").and_then(Value::as_array);
    let names = files.into_iter().flatten();
    names
        .filter_map(|f| f["name"].as_str())
        .map(str::to_string)
        .collect()
}

/// The bytes of one file as given.
fn bytes(file: &Value) -> Result<Vec<u8>, String> {
    let name = file["name"].as_str().unwrap_or_default();
    match (file.get("text"), file.get("base64")) {
        (Some(_), Some(_)) => Err(format!("{name}: give text or base64, not both")),
        (Some(t), None) => t
            .as_str()
            .map(|t| t.as_bytes().to_vec())
            .ok_or_else(|| format!("{name}: text is a string")),
        (None, Some(b)) => b
            .as_str()
            .and_then(|b| STANDARD.decode(b).ok())
            .ok_or_else(|| format!("{name}: base64 is not base64")),
        (None, None) => {
            let lower = name.to_ascii_lowercase();
            if lower.ends_with(".png") {
                STANDARD.decode(SAMPLE_PNG).map_err(|e| e.to_string())
            } else if lower.ends_with(".pdf") {
                Ok(SAMPLE_PDF.as_bytes().to_vec())
            } else {
                Err(format!(
                    "{name}: give its text or base64. Only .png and .pdf have a sample."
                ))
            }
        }
    }
}

/// What is wrong with the files of a `start`, or `None`.
pub(super) fn mistake(args: &Value) -> Option<String> {
    if !asked(args) {
        return None;
    }
    let shape = || {
        Some(format!(
            "uploads is up to {MAX_FILES} objects, each a `name` with `text` or `base64`"
        ))
    };
    let Some(files) = args["uploads"].as_array() else {
        return shape();
    };
    if files.len() > MAX_FILES {
        return shape();
    }
    let mut total = 0;
    let mut seen = Vec::new();
    for file in files {
        let Some(name) = file["name"].as_str().filter(|n| named(n)) else {
            return Some(
                "each upload needs a plain file `name`, like receipt.pdf: letters, digits, spaces, dots, dashes"
                    .into(),
            );
        };
        if seen.contains(&name) {
            return Some(format!("{name} is given twice"));
        }
        seen.push(name);
        match bytes(file) {
            Ok(b) => total += b.len(),
            Err(why) => return Some(why),
        }
    }
    (total > MAX_BYTES).then(|| {
        format!(
            "test files are up to {} KB together: make them smaller",
            MAX_BYTES / 1024
        )
    })
}

/// The files as the computer's host takes them: a name and its bytes.
pub(super) fn for_host(args: &Value) -> Vec<Value> {
    let files = args.get("uploads").and_then(Value::as_array);
    files
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let data = STANDARD.encode(bytes(f).ok()?);
            Some(json!({ "name": f["name"], "data": data }))
        })
        .collect()
}

/// What the card says of them, or nothing.
pub(super) fn card_line(names: &[String]) -> String {
    if names.is_empty() {
        return String::new();
    }
    format!(
        " It may put these test files into the app's upload forms: {}. The assistant writes them for this test; HQ takes none from your computer or vault.",
        names.join(", ")
    )
}

/// What is wrong with an `act` that attaches files, or `None`. No files empties the box.
pub(super) fn attach_mistake(act: &Value) -> Option<String> {
    let files = act.get("files").and_then(Value::as_array);
    let fine = files
        .is_some_and(|f| f.len() <= MAX_FILES && f.iter().all(|n| n.as_str().is_some_and(named)));
    (!fine).then(|| "attach needs `files`: names from the run's `uploads`".to_string())
}

/// The `uploads` word of a tool's schema.
pub(super) fn with_parameter(mut schema: Value) -> Value {
    if let Some(all) = schema["properties"].as_object_mut() {
        all.insert(
            "uploads".into(),
            json!({
                "type": "array",
                "items": { "type": "object", "properties": { "name": { "type": "string" }, "text": { "type": "string" }, "base64": { "type": "string" } }, "required": ["name"] },
                "description": "start: test files for upload forms (ekyuma), 64 KB in all. A .png or .pdf name alone is a tiny sample. Then act {type: attach, reference, files: [names]}."
            }),
        );
    }
    schema
}

#[cfg(test)]
mod tests;
