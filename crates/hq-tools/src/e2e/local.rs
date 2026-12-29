//! `page`: HQ tries a page that is a file on the machine it runs on, one it has just written say,
//! with no server or address. The owner approves each test on a card.
//!
//! It is the coder's sealed check (`checkout/`) pointed at one file: the page and the files it
//! names are handed to the engine as the answers to its requests, so there is no network and no
//! saved login, and nothing is changed. A yes is for one test and is not remembered. It reads what
//! `read_file` could: the chat's gate judges `path` as it judges that tool's (the owner's folders, secrets, outside text), and each further
//! file is held to the secret list here. So only HQ's own chat has it: a caller with no chat gate
//! in front of it is refused.

use super::checkout::{self, LaneCalls};
use super::word;
use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

use crate::provenance::NATIVE_SESSION_ARG;

pub(super) const ACTION: &str = "page";

/// `schema` with what `page` takes.
pub(super) fn with_parameters(mut schema: Value) -> Value {
    if let Some(all) = schema["properties"].as_object_mut() {
        all.insert(
            "path".into(),
            json!({ "type": "string", "description": "page: the .html file on this machine, or its folder, in full." }),
        );
        all.insert(
            "steps".into(),
            json!({ "type": "array", "items": { "type": "object" }, "description": "page: done in order, e.g. {\"fill\": {\"name\": \"Eggs\"}, \"text\": \"2\"}, {\"click\": {\"name\": \"Add\"}}, {\"expect_text\": \"800\"}, {\"expect_no_problems\": true}." }),
        );
    }
    schema
}

/// What is wrong with a `page` call, or `None`. `owner`: it comes through HQ's own `e2e`.
pub(super) fn mistake(args: &Value, owner: bool) -> Option<String> {
    if !owner || args.get(NATIVE_SESSION_ARG).is_none() {
        return Some("Only HQ's own chat can try a page file this way.".into());
    }
    if !word(args, "host").is_empty() {
        return Some(
            "leave `host` out: `page` reads a file on the machine HQ runs on. For a page on another computer, give a helper there the work.".into(),
        );
    }
    let path = asked(args);
    if path.trim().is_empty() {
        return Some(
            "page needs `path`: the .html file, or the folder that holds its index.html".into(),
        );
    }
    // The gate judges the path as written, so nothing here may read it as another.
    if path != path.trim() || path.starts_with('~') || path.starts_with("file:") {
        return Some(
            "`path` is a plain file path written in full: no `~`, `file:` or spaces around it"
                .into(),
        );
    }
    checkout::steps_mistake(args)
}

/// What the owner reads on the card for one test, built from the arguments.
pub(super) fn describe(args: &Value) -> String {
    let steps = args
        .get("steps")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let does = match steps {
        0 => "open it".to_string(),
        1 => "open it and do 1 step".to_string(),
        n => format!("open it and do {n} steps"),
    };
    format!(
        "This tries a page file in HQ's test browser, on the computer HQ runs on: {}\n\nHQ will {does}. The browser reads that file and the files it names. It has no network and no saved logins, and it changes nothing. This yes is for this one test.",
        asked(args)
    )
}

/// Why this test could not run, found before the owner is asked: no card for one that would fail.
pub(super) fn cannot_run(args: &Value) -> Option<String> {
    if checkout::in_this_program().is_none() {
        return Some("this computer cannot run the test browser".into());
    }
    found(asked(args)).err().map(|e| e.to_string())
}

/// `path` exactly as sent: the gate judged these characters, not a tidied copy.
fn asked(args: &Value) -> &str {
    args.get("path").and_then(Value::as_str).unwrap_or("")
}

/// Opens the file at `path` in a sealed lane, does `steps` and says what was on the page.
pub fn try_page(args: &Value, lanes: &LaneCalls) -> Result<Value> {
    let (root, page) = found(asked(args))?;
    let may = |file: &Path| crate::secret_paths::classify_path(file).is_none();
    checkout::page_file(&root, &page, args, lanes, &may)
}

/// The folder and page that `asked` names.
fn found(asked: &str) -> Result<(PathBuf, String)> {
    let found = PathBuf::from(asked)
        .canonicalize()
        .with_context(|| format!("there is no file at {asked}"))?;
    if found.is_dir() {
        Ok((found, "index.html".to_string()))
    } else {
        let html = found
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
        let (true, Some(root), Some(name)) = (html, found.parent(), found.file_name()) else {
            bail!("`path` is a page: an .html file, or the folder that holds its index.html");
        };
        Ok((root.to_path_buf(), name.to_string_lossy().into_owned()))
    }
}
