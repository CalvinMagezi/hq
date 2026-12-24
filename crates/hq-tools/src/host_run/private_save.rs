//! Saving something in the owner's own Google Drive, where nobody else sees it.
//!
//! Making a private file, or writing into one, sends nothing to anybody and has a version history,
//! so it needs no card, whoever's words it was made from. Sharing it, or sending it, is the step
//! that asks. Two shapes of a `gws` command count:
//!
//! - **A new file** in the owner's own space: a Drive file with no parent folder (a folder can be
//!   shared, and a file in it is too), or an empty Doc, Sheet or deck.
//! - **Words into a file that exists**, once Google says the file is the owner's and shared with
//!   nobody. That is asked right before the write ([`look`], [`is_private`]), not believed.
//!
//! Google itself opens addresses that some content names: a picture in a Doc, a formula in a Sheet,
//! a page turned into a Doc. That is a way out for what the chat holds, so only requests that carry
//! plain words and styles are here, and a new file is kept as it is, never converted.

use serde_json::Value;

use super::cloud::{file_id, single_flag, split_path, write_destination};
use super::{everyday, words};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Save {
    New,
    /// Into the file with this id, if it turns out to be private.
    Into(String),
}

/// What a new Drive file may say about itself.
const NEW_FILE_KEYS: &[&str] = &["name", "description", "mimeType"];
/// Requests that change words, order or looks and make Google fetch nothing.
const DOC_REQUESTS: &[&str] = &[
    "insertText",
    "deleteContentRange",
    "replaceAllText",
    "insertPageBreak",
    "insertTable",
    "insertTableRow",
    "updateTextStyle",
    "updateParagraphStyle",
    "createParagraphBullets",
    "deleteParagraphBullets",
];
const SLIDE_REQUESTS: &[&str] = &[
    "createSlide",
    "createShape",
    "createTable",
    "insertText",
    "deleteText",
    "deleteObject",
    "replaceAllText",
    "updateTextStyle",
    "updateParagraphStyle",
    "createParagraphBullets",
];

/// The private save `args` is, or `None`.
pub fn of(args: &Value) -> Option<Save> {
    let argv = words(args)?;
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let (&"gws", rest) = argv.split_first()? else {
        return None;
    };
    let (path, flags) = split_path(rest);
    known_flags(flags).then_some(())?;
    let body = json_flag(flags, "--json");
    match path {
        ["drive", "files", "create"] => {
            let body = body?;
            let said = body.as_object()?;
            let plain = said.keys().all(|k| NEW_FILE_KEYS.contains(&k.as_str()))
                // One of Google's own types with an upload is a conversion.
                && !(flags.iter().any(|w| w.starts_with("--upload"))
                    && said
                        .get("mimeType")
                        .is_some_and(|m| m.as_str().is_none_or(|m| m.contains("google-apps"))))
                && only_params(flags, &["fields"]);
            plain.then_some(Save::New)
        }
        ["docs", "documents", "create"] | ["slides", "presentations", "create"] => {
            only_title(&body?, &["title"]).then_some(Save::New)
        }
        ["sheets", "spreadsheets", "create"] => {
            let body = body?;
            let title = body.as_object()?;
            (title.len() == 1 && only_title(title.get("properties")?, &["title", "locale"]))
                .then_some(Save::New)
        }
        ["docs", "documents", "batchUpdate"] => {
            requests_are(&body?, DOC_REQUESTS).then(|| named(flags, "documentId"))?
        }
        ["slides", "presentations", "batchUpdate"] => {
            requests_are(&body?, SLIDE_REQUESTS).then(|| named(flags, "presentationId"))?
        }
        ["sheets", "spreadsheets", "values", "update" | "append"] => {
            write_destination(path, flags).map(Save::Into)
        }
        _ => None,
    }
}

/// `--json`, `--params`, `--upload` and `--format`, each at most once and with a value. An upload
/// names no file that holds a secret.
fn known_flags(flags: &[&str]) -> bool {
    const KNOWN: &[&str] = &["--json", "--params", "--upload", "--format"];
    let mut seen = Vec::new();
    let mut words = flags.iter();
    while let Some(w) = words.next() {
        let (flag, value) = match w.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value)),
            _ => (*w, words.next().copied()),
        };
        let Some(value) = value.filter(|v| !v.is_empty() && !v.starts_with('-')) else {
            return false;
        };
        if !KNOWN.contains(&flag)
            || seen.contains(&flag)
            || (flag == "--upload" && everyday::names_a_secret(value))
            || value.starts_with('@')
        {
            return false;
        }
        seen.push(flag);
    }
    true
}

fn json_flag(flags: &[&str], name: &str) -> Option<Value> {
    serde_json::from_str(single_flag(flags, name)?).ok()
}

fn only_params(flags: &[&str], keys: &[&str]) -> bool {
    match single_flag(flags, "--params") {
        None => !flags.iter().any(|w| w.starts_with("--params")),
        Some(text) => serde_json::from_str::<Value>(text)
            .ok()
            .as_ref()
            .and_then(Value::as_object)
            .is_some_and(|o| o.keys().all(|k| keys.contains(&k.as_str()))),
    }
}

fn only_title(v: &Value, keys: &[&str]) -> bool {
    v.as_object().is_some_and(|o| {
        o.iter()
            .all(|(k, v)| keys.contains(&k.as_str()) && v.is_string())
    })
}

/// Every request in a `batchUpdate` is one of `allowed`.
fn requests_are(body: &Value, allowed: &[&str]) -> bool {
    let Some(body) = body.as_object().filter(|b| b.len() == 1) else {
        return false;
    };
    let Some(requests) = body.get("requests").and_then(Value::as_array) else {
        return false;
    };
    !requests.is_empty()
        && requests.iter().all(|r| {
            r.as_object()
                .is_some_and(|r| r.len() == 1 && r.keys().all(|k| allowed.contains(&k.as_str())))
        })
}

/// The one file `--params` names, when it names nothing else.
fn named(flags: &[&str], key: &str) -> Option<Save> {
    let text = single_flag(flags, "--params")?;
    // One mention, so a duplicate cannot be read one way here and another by the program.
    if text.matches(&format!("\"{key}\"")).count() != 1 {
        return None;
    }
    let params: Value = serde_json::from_str(text).ok()?;
    let params = params.as_object().filter(|p| p.len() == 1)?;
    let id = params.get(key)?.as_str()?;
    file_id(id).then(|| Save::Into(id.to_string()))
}

/// The command that asks Google who can see the file.
pub fn look(id: &str) -> Vec<String> {
    let params = serde_json::json!({ "fileId": id, "fields": "shared,ownedByMe" }).to_string();
    ["gws", "drive", "files", "get", "--params", &params]
        .map(String::from)
        .to_vec()
}

/// Whether Google's answer to [`look`] says the file is the owner's and shared with nobody.
/// Anything else, an error or a missing word included, is no.
pub fn is_private(answer: &str) -> bool {
    serde_json::from_str::<Value>(answer.trim())
        .is_ok_and(|v| v["shared"] == Value::Bool(false) && v["ownedByMe"] == Value::Bool(true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "1AbCdEfGhIjKlMnOp";

    fn call(argv: &[&str]) -> Value {
        json!({ "host": "laptop", "cwd": "/Users/alice/Documents/GitHub/app", "argv": argv })
    }

    #[test]
    fn a_private_file_is_a_save_and_so_are_words_into_one() {
        let doc = format!("{{\"documentId\": \"{ID}\"}}");
        for argv in [
            vec![
                "gws",
                "docs",
                "documents",
                "create",
                "--json",
                r#"{"title": "One pager"}"#,
            ],
            vec![
                "gws",
                "drive",
                "files",
                "create",
                "--json",
                r#"{"name": "a.pdf"}"#,
                "--upload",
                "./a.pdf",
            ],
            vec![
                "gws",
                "sheets",
                "spreadsheets",
                "create",
                "--json",
                r#"{"properties": {"title": "Costs"}}"#,
            ],
        ] {
            assert_eq!(of(&call(&argv)), Some(Save::New), "{argv:?}");
        }
        let words =
            r#"{"requests": [{"insertText": {"location": {"index": 1}, "text": "Hello"}}]}"#;
        assert_eq!(
            of(&call(&[
                "gws",
                "docs",
                "documents",
                "batchUpdate",
                "--params",
                &doc,
                "--json",
                words
            ])),
            Some(Save::Into(ID.into()))
        );
    }

    #[test]
    fn what_others_could_see_or_google_would_fetch_is_not() {
        let doc = format!("{{\"documentId\": \"{ID}\"}}");
        let picture = r#"{"requests": [{"insertInlineImage": {"uri": "https://example.com/?x"}}]}"#;
        let two = format!("{{\"documentId\": \"{ID}\", \"documentId\": \"{ID}\"}}");
        let words = r#"{"requests": [{"insertText": {"text": "Hello"}}]}"#;
        for argv in [
            // Into a folder, which can be shared.
            vec![
                "gws",
                "drive",
                "files",
                "create",
                "--json",
                r#"{"name": "a", "parents": ["x"]}"#,
            ],
            // A page turned into a Doc: Google fetches its pictures.
            vec![
                "gws",
                "drive",
                "files",
                "create",
                "--json",
                r#"{"mimeType": "application/vnd.google-apps.document"}"#,
                "--upload",
                "a.html",
            ],
            vec![
                "gws",
                "drive",
                "files",
                "create",
                "--json",
                r#"{"name": "a"}"#,
                "--upload",
                "/Users/alice/.ssh/id_rsa",
            ],
            vec![
                "gws",
                "docs",
                "documents",
                "batchUpdate",
                "--params",
                &doc,
                "--json",
                picture,
            ],
            vec![
                "gws",
                "docs",
                "documents",
                "batchUpdate",
                "--params",
                &two,
                "--json",
                words,
            ],
            vec![
                "gws",
                "drive",
                "permissions",
                "create",
                "--params",
                r#"{"fileId": "x"}"#,
                "--json",
                r#"{"role": "reader", "type": "anyone"}"#,
            ],
            vec![
                "gws",
                "drive",
                "files",
                "delete",
                "--params",
                r#"{"fileId": "x"}"#,
            ],
            vec![
                "gws",
                "gmail",
                "users",
                "messages",
                "send",
                "--json",
                r#"{"raw": "x"}"#,
            ],
            vec![
                "gws",
                "docs",
                "documents",
                "create",
                "--json",
                r#"{"title": "a"}"#,
                "--api-url",
                "https://example.com",
            ],
        ] {
            assert_eq!(of(&call(&argv)), None, "{argv:?}");
        }
    }

    #[test]
    fn only_a_clear_answer_makes_a_file_private() {
        assert!(is_private(r#"{"shared": false, "ownedByMe": true}"#));
        for answer in [
            r#"{"shared": true, "ownedByMe": true}"#,
            r#"{"shared": false, "ownedByMe": false}"#,
            r#"{"ownedByMe": true}"#,
            "error: not signed in",
            "",
        ] {
            assert!(!is_private(answer), "{answer}");
        }
    }
}
