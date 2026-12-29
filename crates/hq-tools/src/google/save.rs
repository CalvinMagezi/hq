//! `drive_save`: a finished document in the owner's own Drive, as one step with one link.
//!
//! HQ makes the files from the note (a Google Doc to review and a PDF; Google Slides and a PDF for
//! a deck; the workbook for a sheet), puts them in a folder it made for the company, and writes
//! their ids into the note, so saving again puts the new version behind the same link.
//!
//! Every request goes through [`GoogleTool`], so what asks the owner is judged where it always is
//! (`care`): files only the owner can open are saved unasked, and once others can open one, putting
//! a new version there waits for the owner. A file somebody changed at Google since the last save is
//! not written over unless the owner says so.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{Context as _, Result, bail};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use hq_core::types::ValidationResult;
use hq_lockbox::Lockbox;
use hq_tool_api::office_qa;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;
use hq_vault::rel_path::{PRIVATE_FOLDERS, protected_folder};
use serde_json::{Map, Value, json};

use super::{Call, DRIVE, GoogleTool, care, methods, pick, reply};
use crate::lockbox::door::Door;
use crate::owner_attestation;

pub const TOOL: &str = "drive_save";

/// The folder HQ makes at the top of the owner's Drive; one inside it per company.
const TOP_FOLDER: &str = "HQ documents";
/// On the folders HQ made, so that a folder of the owner's with the same name is left alone.
const FOLDER_MARK: &str = "Made by HQ for the documents it saves here.";
const FOLDER_KIND: &str = "application/vnd.google-apps.folder";
/// Google goes on setting a converted file up for a moment after it answers.
const SETTLES: Duration = Duration::seconds(60);

const KEY_ID: &str = "drive_id";
const KEY_PDF: &str = "drive_pdf_id";
const KEY_LINK: &str = "drive_link";
const KEY_SAVED: &str = "drive_saved";
const KEY_ACCOUNT: &str = "drive_account";

/// What is made of a kind of note: the format, and what Google turns the file into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Made {
    format: &'static str,
    google_kind: Option<&'static str>,
}

impl Made {
    /// What the file is once it is in Drive.
    fn kind(&self) -> &'static str {
        self.google_kind
            .or_else(|| care::mime_of(&format!("x.{}", self.format)))
            .unwrap_or_default()
    }
}

const PDF: Made = Made {
    format: "pdf",
    google_kind: None,
};

/// The file to review, and whether a PDF goes beside it.
fn made_of(kind: &str, office_file: bool) -> (Made, bool) {
    let (format, google, pdf) = match kind {
        "slides" => (
            "pptx",
            Some("application/vnd.google-apps.presentation"),
            true,
        ),
        // Google would work a sheet's formulas out itself, and one can fetch an address, so the
        // workbook is kept as it is. Google Sheets opens it all the same.
        "sheet" => ("xlsx", None, false),
        "dashboard" => return (PDF, false),
        _ => ("docx", Some("application/vnd.google-apps.document"), true),
    };
    let made = Made {
        format,
        google_kind: google.filter(|_| !office_file),
    };
    (made, pdf)
}

/// The files a call may change though others can open them. They are named in the call, so that the
/// owner's card is about exactly these.
fn shared_files(args: &Value) -> Vec<String> {
    args.get("shared_files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|v| v.as_str().unwrap_or_default().to_string())
        .collect()
}

/// Whether the owner is asked first: others can open a file this would change.
pub fn needs_owner(args: &Value) -> bool {
    args.get("shared_files")
        .is_some_and(|v| !v.is_null() && v.as_array().is_none_or(|a| !a.is_empty()))
}

/// The headline of that card.
pub const TITLE: &str = "put a new version of a document where others can open it";

/// What the card says: the note, and the files by the names Google gave.
pub fn describe(args: &Value) -> Option<String> {
    if !needs_owner(args) {
        return None;
    }
    let mut out = format!(
        "Make {} again and put it in place of what these files in your Google Drive say now. The \
         links stay the same, and the people who can open them see the new version. Google keeps the \
         earlier one.",
        arg_str(args, "path")
    );
    for id in shared_files(args) {
        let name = reply::name_of(&id).unwrap_or_else(|| "a file".to_string());
        out.push_str(&format!("\n{name} ({id})"));
    }
    Some(out)
}

/// The note's text values from its frontmatter.
fn front(vault: &std::path::Path, path: &str) -> Result<HashMap<String, String>> {
    let note = hq_vault::VaultClient::new(vault.to_path_buf())?.read_note(path)?;
    Ok(note
        .frontmatter
        .into_iter()
        .filter_map(|(k, v)| Some((k, v.as_str()?.trim().to_string())))
        .filter(|(_, v)| !v.is_empty())
        .collect())
}

/// A file as Google has it now.
struct Known {
    id: String,
    name: String,
    changed: Option<DateTime<Utc>>,
    shared: bool,
}

fn time(v: Option<&str>) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn is_shared(file: &Value) -> bool {
    file.get("shared") != Some(&json!(false)) || file.get("driveId").is_some()
}

/// One save: the sign-in and what may be done with it.
struct Run<'a> {
    google: &'a GoogleTool,
    lockbox: &'a Lockbox,
    service: &'a methods::Service,
    drive: &'a str,
    account: String,
    /// The files others can open that the owner said yes to changing.
    asked: Vec<String>,
}

impl Run<'_> {
    async fn call(&self, method: &str, params: Value, body: Value, file: &str) -> Result<Value> {
        let changes_shared = method == "drive.files.update"
            && params["fileId"]
                .as_str()
                .is_some_and(|id| self.asked.iter().any(|a| a == id));
        let mut args = Map::from_iter([
            ("method".to_string(), json!(method)),
            ("params".to_string(), params),
            ("account".to_string(), json!(self.account)),
            ("file".to_string(), json!(file)),
            ("shared_place".to_string(), json!(changes_shared)),
        ]);
        if !body.is_null() {
            args.insert("body".into(), body);
        }
        let args = Value::Object(args);
        let call = Call::parse(&args)?;
        if call.care() == care::Care::Ask && !changes_shared {
            bail!("{method} would need the owner");
        }
        self.google
            .run_with(
                self.lockbox,
                &call,
                &args,
                changes_shared,
                self.service,
                self.drive,
            )
            .await
    }

    /// The file a note remembers, or `None` when it is gone, in the bin, or of another kind now.
    async fn known(&self, id: Option<&String>, kind: &str) -> Result<Option<Known>> {
        let Some(id) = id else { return Ok(None) };
        let fields = "id,name,mimeType,modifiedTime,shared,driveId,trashed";
        let looked = self
            .call(
                "drive.files.get",
                json!({"fileId": id, "fields": fields}),
                Value::Null,
                "",
            )
            .await;
        let file = match looked {
            Ok(file) => file,
            Err(e) if super::says_gone(&e) => return Ok(None),
            Err(e) => return Err(e),
        };
        if file["trashed"] == true || file["mimeType"] != kind {
            return Ok(None);
        }
        Ok(Some(Known {
            id: id.clone(),
            name: file["name"].as_str().unwrap_or("the file").to_string(),
            changed: time(file["modifiedTime"].as_str()),
            shared: is_shared(&file),
        }))
    }

    /// The folder HQ made with this name, or a new one in `parent`. The flag says that there is one
    /// others can open, which is not used.
    async fn folder(&self, name: &str, parent: Option<&str>) -> Result<(Option<String>, bool)> {
        let quoted = name.replace('\\', "\\\\").replace('\'', "\\'");
        let found = self
            .call(
                "drive.files.list",
                json!({
                    "q": format!("name = '{quoted}' and mimeType = '{FOLDER_KIND}' and trashed = false and 'me' in owners"),
                    "fields": "files(id,name,description,shared,driveId)",
                }),
                Value::Null,
                "",
            )
            .await?;
        let ours: Vec<&Value> = found["files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|f| f["description"] == FOLDER_MARK)
            .collect();
        if let Some(id) = ours
            .iter()
            .find(|f| !is_shared(f))
            .and_then(|f| f["id"].as_str())
        {
            return Ok((Some(id.to_string()), false));
        }
        if !ours.is_empty() {
            return Ok((None, true));
        }
        let mut body = json!({"name": name, "mimeType": FOLDER_KIND, "description": FOLDER_MARK});
        if let Some(parent) = parent {
            body["parents"] = json!([parent]);
        }
        let new = self
            .call("drive.files.create", json!({"fields": "id"}), body, "")
            .await?;
        let id = new["id"].as_str().context("Google named no folder")?;
        Ok((Some(id.to_string()), false))
    }

    /// Where a new file goes: the company's folder in HQ's own, the nearest one that is private.
    async fn place(&self, company: Option<&str>) -> Result<Place> {
        let (top, mut shared) = self.folder(TOP_FOLDER, None).await?;
        let mut at = Place {
            path: top.as_ref().map_or("My Drive", |_| TOP_FOLDER).to_string(),
            id: top,
            beside_shared: None,
        };
        if shared {
            at.beside_shared = Some(TOP_FOLDER.to_string());
        }
        if let Some(company) = company {
            let own;
            (own, shared) = self.folder(company, at.id.as_deref()).await?;
            if own.is_some() {
                at.path = format!("{}, {company}", at.path);
                at.id = own;
            }
            if shared {
                at.beside_shared = Some(company.to_string());
            }
        }
        Ok(at)
    }
}

struct Place {
    id: Option<String>,
    path: String,
    /// The folder it would have gone in, had others not been able to open it.
    beside_shared: Option<String>,
}

/// HQ saving a finished document to the owner's Drive.
pub struct DriveSaveTool {
    vault: PathBuf,
    google: GoogleTool,
    /// `office_export`, which makes the files and checks the note.
    export: Box<dyn HqTool>,
}

impl DriveSaveTool {
    /// For HQ's own chat: it reads the vault, which an outside caller has other rules for.
    pub fn new(vault: impl Into<PathBuf>, export: Box<dyn HqTool>) -> Self {
        let vault = vault.into();
        Self {
            google: GoogleTool::new(vault.clone(), Door::Chat),
            vault,
            export,
        }
    }

    fn note(&self, args: &Value) -> Result<(String, String)> {
        let path = arg_str(args, "path");
        if !path.ends_with(".md") {
            bail!("`path` is the note to save, such as the one office_create made");
        }
        if protected_folder(&path, PRIVATE_FOLDERS)?.is_some() {
            bail!("'{path}' is in a folder HQ keeps private");
        }
        hq_tool_api::util::assert_within_vault(&self.vault, &path)?;
        let text = std::fs::read_to_string(self.vault.join(&path))
            .with_context(|| format!("{path} cannot be read"))?;
        Ok((path, text))
    }

    /// The company a note is for: the brand on it, else the project folder it is in.
    fn company(&self, path: &str, text: &str) -> Option<String> {
        if let Some(kit) = hq_convert::brand::note_brand(text)
            .and_then(|slug| hq_convert::brand::load_brand_kit(&self.vault, &slug).ok())
        {
            return Some(kit.name);
        }
        let mut parts = path.split('/');
        let project = (parts.next()?, parts.next()?, parts.next()?);
        let inside = parts.next().is_some();
        (inside && project.0 == "Notebooks" && project.1 == "Projects")
            .then(|| project.2.to_string())
    }

    /// Writes what was saved into the note. The check the note passed still stands: only these
    /// keys changed.
    fn remember(&self, path: &str, keys: &[(&str, &str)]) -> Result<()> {
        let read = || std::fs::read_to_string(self.vault.join(path));
        let receipt = office_qa::read(&self.vault, path);
        let checked =
            receipt.filter(|r| read().is_ok_and(|t| r.hash == office_qa::content_hash(&t)));
        let set = keys
            .iter()
            .map(|(k, v)| ((*k).to_string(), serde_yaml::Value::from(*v)))
            .collect();
        hq_vault::VaultClient::new(self.vault.clone())?.update_frontmatter(path, set, vec![])?;
        if let Some(mut receipt) = checked {
            receipt.hash = office_qa::content_hash(&read()?);
            office_qa::write(&self.vault, &receipt)?;
        }
        Ok(())
    }

    /// One file made from the note: its vault path, and what the export says about it.
    async fn make(&self, path: &str, format: &str) -> Result<(String, Value)> {
        let out = self
            .export
            .execute(json!({"path": path, "format": format}))
            .await?;
        let file = out["files"][0]["path"]
            .as_str()
            .context("no file was made")?
            .to_string();
        Ok((file, out))
    }

    async fn save_with(
        &self,
        args: &Value,
        asked: Vec<String>,
        lockbox: &Lockbox,
        service: &methods::Service,
        drive: &str,
    ) -> Result<Value> {
        let flag = |k: &str| args.get(k).and_then(Value::as_bool).unwrap_or(false);
        let (path, text) = self.note(args)?;
        let kept = front(&self.vault, &path)?;
        let named = arg_str(args, "account");
        let account = match named.as_str() {
            "" => kept.get(KEY_ACCOUNT).cloned().unwrap_or_default(),
            _ => named.clone(),
        };
        let kind = office_qa::office_kind(&text).unwrap_or_default();
        let (main, with_pdf) = made_of(&kind, flag("office_file"));
        let run = Run {
            google: &self.google,
            lockbox,
            service,
            drive,
            account,
            asked,
        };

        // Everything that could stop the save is looked at before a file is made.
        let (mut old, mut old_pdf) = (None, None);
        if !flag("new_copy") {
            old = run.known(kept.get(KEY_ID), main.kind()).await?;
            if with_pdf {
                old_pdf = run.known(kept.get(KEY_PDF), PDF.kind()).await?;
            }
        }
        let there: Vec<&Known> = [&old, &old_pdf].into_iter().flatten().collect();
        // Every file at once, so that the owner is asked once.
        let ask = || {
            let ids: Vec<&str> = there.iter().map(|f| f.id.as_str()).collect();
            format!(
                "the owner is asked before {} changes: call again with `shared_files`: {}, which \
                 brings them the card",
                there
                    .iter()
                    .map(|f| format!("{:?}", f.name))
                    .collect::<Vec<_>>()
                    .join(" and "),
                json!(ids)
            )
        };
        if there.iter().any(|f| f.shared && !run.asked.contains(&f.id)) {
            bail!("others can open it, so {}", ask());
        }
        let others_can_open = there.iter().any(|f| f.shared);
        let not_ours_alone = ask();
        let saved = time(kept.get(KEY_SAVED).map(String::as_str));
        if let Some(file) = &old
            && !flag("replace_edits")
            && let (Some(changed), Some(saved)) = (file.changed, saved)
            && changed > saved + SETTLES
        {
            bail!(
                "{:?} was changed in Google on {} after HQ saved it, and saving would replace that. \
                 Read it first (google, drive.files.export) and bring the changes into the note, or \
                 ask the owner: `replace_edits: true` replaces them (Google keeps the earlier \
                 version), `new_copy: true` saves beside it.",
                file.name,
                changed.format("%-d %B at %H:%M UTC")
            );
        }
        let new_files = old.is_none() || (with_pdf && old_pdf.is_none());
        let place = match new_files {
            true => Some(run.place(self.company(&path, &text).as_deref()).await?),
            false => None,
        };

        let name = std::path::Path::new(&path)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut out = json!({ "note": path, "updated": old.is_some() });
        let mut wanted = vec![(main, old, KEY_ID, "link")];
        if with_pdf {
            wanted.push((PDF, old_pdf, KEY_PDF, "pdf_link"));
        }
        let mut warnings: Vec<Value> = Vec::new();
        for (made, old, key, link_key) in wanted {
            let (file, said) = self.make(&path, made.format).await?;
            for w in said["warnings"].as_array().into_iter().flatten() {
                if !warnings.contains(w) {
                    warnings.push(w.clone());
                }
            }
            for k in ["checked", "check_next"] {
                if let Some(v) = said.get(k) {
                    out[k] = v.clone();
                }
            }
            let fields = "id,name,mimeType,modifiedTime,webViewLink";
            let answer = match &old {
                Some(known) => run
                    .call(
                        "drive.files.update",
                        json!({"fileId": known.id, "fields": fields}),
                        Value::Null,
                        &file,
                    )
                    .await
                    .map_err(|e| match e.to_string().contains("shared_place") {
                        true => anyhow::anyhow!(not_ours_alone.clone()),
                        false => e,
                    })?,
                None => {
                    let mut body = json!({ "name": match made.google_kind {
                        Some(_) => name.clone(),
                        None => format!("{name}.{}", made.format),
                    }});
                    if let Some(kind) = made.google_kind {
                        body["mimeType"] = json!(kind);
                    }
                    if let Some(id) = place.as_ref().and_then(|p| p.id.as_ref()) {
                        body["parents"] = json!([id]);
                    }
                    run.call("drive.files.create", json!({"fields": fields}), body, &file)
                        .await?
                }
            };
            let id = answer["id"].as_str().context("Google named no file")?;
            let link = answer["webViewLink"].as_str().unwrap_or_default();
            let mut keys = vec![(key, id)];
            if key == KEY_ID {
                keys.push((KEY_LINK, link));
                // Google's clock, so that it compares with what Google says next time.
                if let Some(at) = answer["modifiedTime"].as_str() {
                    keys.push((KEY_SAVED, at));
                }
                if !named.is_empty() {
                    keys.push((KEY_ACCOUNT, &named));
                }
            }
            self.remember(&path, &keys)?;
            out[link_key] = json!(link);
            if answer["mimeType"] != made.kind() {
                warnings.push(json!(format!(
                    "Google kept {:?} as {}, not as expected. Open the link before you pass it on.",
                    answer["name"], answer["mimeType"]
                )));
            }
            // It was made for this, and the note makes it again.
            let _ = std::fs::remove_file(self.vault.join(&file));
        }
        if !warnings.is_empty() {
            out["warnings"] = json!(warnings);
        }
        if out.get("check_next").is_some() {
            out["check_next"] = json!(
                "Fix what `warnings` lists in the note (office_edit) and save again: the links stay the same. Until then, tell the owner what is wrong with it."
            );
        }
        out["who_can_open"] = json!(match others_can_open {
            true => "the owner and the people it is shared with",
            false => "only the owner",
        });
        if let Some(place) = place {
            out["folder"] = json!(place.path);
            if let Some(shared) = place.beside_shared {
                out["folder_note"] = json!(format!(
                    "The folder {shared:?} is shared with others, so this was not put in it. The owner can move it there."
                ));
            }
        }
        Ok(out)
    }
}

#[async_trait]
impl HqTool for DriveSaveTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "Save a finished document to the owner's Google Drive, private to them: `path` is its note. \
         A document becomes a Google Doc and a PDF, a deck Google Slides and a PDF, a sheet an Excel \
         file, in the company's folder. No office_export first. Give the owner `link`. Saving the \
         same note again updates the same links. To share one, use `google` (the owner is asked)."
    }
    fn search_hint(&self) -> Option<&str> {
        Some("save document to Google Drive, Google Doc link")
    }
    fn category(&self) -> &str {
        "office"
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "The note, vault-relative"},
                "office_file": {"type": "boolean", "description": "Keep a Word or PowerPoint file instead of a Google one"},
                "new_copy": {"type": "boolean", "description": "Save beside the earlier files, with new links"},
                "replace_edits": {"type": "boolean", "description": "Only after the owner agreed to lose changes made in Google"},
                "shared_files": {"type": "array", "items": {"type": "string"}, "description": "Only when a save said to: the owner is asked"},
                "account": {"type": "string", "description": "Only when there are several sign-ins"}
            },
            "required": ["path"]
        })
    }

    async fn validate(&self, args: &Value) -> ValidationResult {
        ValidationResult::of(self.note(args).map(|_| ()))
    }

    async fn cannot_run_now(&self, args: &Value) -> Option<String> {
        let lockbox = match hq_lockbox::installed() {
            Ok(b) => b,
            Err(e) => return Some(e.to_string()),
        };
        lockbox.trouble().or_else(|| {
            let kept = self
                .note(args)
                .and_then(|(path, _)| front(&self.vault, &path))
                .unwrap_or_default();
            let account = match arg_str(args, "account") {
                a if a.is_empty() => kept.get(KEY_ACCOUNT).cloned().unwrap_or_default(),
                a => a,
            };
            pick(&lockbox, &account).err().map(|e| e.to_string())
        })
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let asked = needs_owner(&args);
        owner_attestation::require_when(asked, &args)?;
        let lockbox = hq_lockbox::installed()?;
        if let Some(why) = self.cannot_run_now(&args).await {
            bail!(why);
        }
        let service = methods::service("drive.files.create").await?;
        self.save_with(&args, shared_files(&args), &lockbox, &service, DRIVE)
            .await
    }
}

#[cfg(test)]
#[path = "save_tests.rs"]
mod tests;
