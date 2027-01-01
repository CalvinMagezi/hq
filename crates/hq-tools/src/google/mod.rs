//! `google`: HQ itself reads and saves in the owner's Google account, on any machine, phone included.
//!
//! One tool for every service, spelled as Google spells its methods (`drive.files.list`). The model
//! writes the call; the pass comes from the Lockbox (`sign_in`), goes on here and never into a reply.
//!
//! What asks the owner (`care`): looking never does, and nor does saving that stays theirs, such as
//! a file HQ makes in their own Drive, a draft, a task, an event with no guests. Everything else
//! does: sending, sharing, inviting, deleting, changing a file others can open. Before an unasked
//! save HQ looks whether the file or folder is shared, and stops if it is.

pub mod alive;
mod care;
pub mod lend;
mod methods;
mod reply;
pub mod save;
pub mod sign_in;

use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use async_trait::async_trait;
use hq_core::types::ValidationResult;
use hq_lockbox::{Access, Lockbox};
use reqwest::{Method, StatusCode};
use serde_json::{Map, Value, json};
use url::Url;

use crate::lockbox::door::levels::Theirs;
use crate::lockbox::door::{self, Door};
use crate::owner_attestation;
use care::Care;
use hq_tool_api::connected;
use hq_tool_api::registry::HqTool;
use hq_tool_api::util::arg_str;
use sign_in::Signed;

pub const TOOL: &str = "google";

const TIMEOUT: Duration = Duration::from_secs(120);
const MAX_REPLY_BYTES: usize = 50 * 1024 * 1024;
const MAX_REPLY_CHARS: usize = 100_000;
const MAX_BODY_BYTES: usize = 1024 * 1024;
const MAX_FILE_BYTES: u64 = 25 * 1024 * 1024;
/// Where a saved file goes when only its name is given.
const SAVE_FOLDER: &str = "Files";
const CARD_CHARS: usize = 3_000;
const NOT_SIGNED_IN: &str = "Nobody is signed in to Google here. The owner does it once in \
    Settings, Lockbox, \"Connect Google\".";

/// One call, checked.
pub(crate) struct Call {
    method: String,
    params: Map<String, Value>,
    body: Option<Value>,
    account: String,
    file: String,
    save_as: String,
    shared_place: bool,
}

fn method_name(name: &str) -> bool {
    (2..=6).contains(&name.split('.').count())
        && name
            .split('.')
            .all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric()))
}

impl Call {
    fn parse(args: &Value) -> Result<Self> {
        let method = arg_str(args, "method");
        if !method_name(&method) {
            bail!("`method` is a Google method such as drive.files.list");
        }
        let params = match args.get("params") {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(m)) => m.clone(),
            Some(_) => bail!("`params` is an object"),
        };
        let body = args.get("body").filter(|b| !b.is_null()).cloned();
        if body.as_ref().is_some_and(|b| !b.is_object()) {
            bail!("`body` is an object");
        }
        if body
            .as_ref()
            .is_some_and(|b| b.to_string().len() > MAX_BODY_BYTES)
        {
            bail!("the body is larger than {MAX_BODY_BYTES} bytes");
        }
        if method == "gmail.users.drafts.send"
            && body
                .as_ref()
                .is_none_or(|b| b.pointer("/message/raw").is_none())
        {
            bail!(
                "send with gmail.users.messages.send and the whole message, so the owner reads on \
                 the card what goes out"
            );
        }
        Ok(Self {
            method,
            params,
            body,
            account: arg_str(args, "account"),
            file: arg_str(args, "file"),
            save_as: arg_str(args, "save_as"),
            shared_place: args
                .get("shared_place")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }

    fn param(&self, name: &str) -> &str {
        self.params
            .get(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
    }

    fn care(&self) -> Care {
        care::of(self)
    }

    fn needs(&self) -> Access {
        match self.care() {
            Care::Look => Access::Read,
            Care::Private => Access::Change,
            Care::Ask => Access::Act,
        }
    }

    /// The line of the Lockbox's record: the method and, when it reaches somebody, who. No content.
    fn in_record(&self) -> String {
        let mut line = self.method.clone();
        if care::reaches_people(self)
            && let Some(body) = &self.body
        {
            let to = match reply::addressed(body) {
                Some((lines, _)) => json!({ "to": lines }),
                None => body.clone(),
            };
            line.push_str(&connected::to_whom(&to));
        }
        line
    }
}

/// [`Call::in_record`] for a call that was refused before it ran.
pub fn record_words(args: &Value) -> Option<String> {
    Some(Call::parse(args).ok()?.in_record())
}

fn wants_help(args: &Value) -> bool {
    args.get("help").and_then(Value::as_bool).unwrap_or(false)
}

/// Whether the owner is asked first. A call that cannot be read counts as one to ask about.
pub fn needs_owner(args: &Value) -> bool {
    !wants_help(args) && Call::parse(args).map_or(true, |c| c.care() == Care::Ask)
}

/// Whether a call changes nothing, at Google or in the vault.
pub fn only_looks(args: &Value) -> bool {
    wants_help(args)
        || Call::parse(args)
            .is_ok_and(|c| c.care() == Care::Look && c.file.is_empty() && c.save_as.is_empty())
}

/// The sign-in a call uses and how far it goes with it. `None` when it uses none, or cannot run.
pub(crate) fn wants(lockbox: &Lockbox, args: &Value) -> Option<(hq_lockbox::Meta, Access)> {
    let call = Call::parse(args).ok().filter(|_| !wants_help(args))?;
    Some((pick(lockbox, &call.account).ok()?, call.needs()))
}

/// Whether a call reaches somebody else, and whether it deletes for good: what `skip_permissions`
/// still holds. A call that does not parse never runs.
pub fn reaches_people(args: &Value) -> bool {
    Call::parse(args).is_ok_and(|c| care::reaches_people(&c))
}

pub fn deletes_for_good(args: &Value) -> bool {
    Call::parse(args).is_ok_and(|c| care::deletes_for_good(&c))
}

/// Whether a call deletes from a calendar, which waits even with Skip permissions on.
pub fn deletes_from_calendar(args: &Value) -> bool {
    Call::parse(args).is_ok_and(|c| care::deletes_from_calendar(&c))
}

/// The headline of that card.
pub fn title(args: &Value) -> &'static str {
    care::in_words(&arg_str(args, "method"))
}

/// A Gmail call that writes a message: whose account, the message as text, and every other thing
/// the call says. `None` for any other call.
pub struct Outgoing {
    pub account: String,
    pub draft: bool,
    pub message: String,
    pub other: Vec<(String, String)>,
}

pub fn outgoing(args: &Value) -> Option<Outgoing> {
    let call = Call::parse(args).ok()?;
    let draft = match call.method.as_str() {
        "gmail.users.messages.send" | "gmail.users.drafts.send" => false,
        "gmail.users.drafts.create" | "gmail.users.drafts.update" => true,
        _ => return None,
    };
    let body = call.body.as_ref()?;
    let message = reply::outgoing_message(body)?;
    let shown = |v: &Value| v.as_str().map_or_else(|| v.to_string(), str::to_string);
    let mut other: Vec<(String, String)> = call
        .params
        .iter()
        .filter(|(k, v)| !(k.as_str() == "userId" && v.as_str() == Some("me")))
        .map(|(k, v)| (k.clone(), shown(v)))
        .collect();
    let inner = body.get("message").and_then(Value::as_object);
    for (k, v) in body
        .as_object()
        .into_iter()
        .flatten()
        .chain(inner.into_iter().flatten())
    {
        if k != "raw" && k != "message" {
            other.push((k.clone(), shown(v)));
        }
    }
    if !call.file.is_empty() {
        other.push(("file".into(), call.file.clone()));
    }
    let account = hq_lockbox::installed()
        .ok()
        .and_then(|b| pick(&b, &call.account).ok())
        .map_or_else(|| "Google".to_string(), |m| m.label);
    Some(Outgoing {
        account,
        draft,
        message,
        other,
    })
}

/// What a call would do, for the approval card: the account, the method and everything it sends. A
/// mail message is shown as text, not as the letters and digits it travels in.
pub fn describe(args: &Value) -> Option<String> {
    let call = Call::parse(args).ok()?;
    let account = hq_lockbox::installed()
        .ok()
        .and_then(|b| pick(&b, &call.account).ok())
        .map_or_else(|| "Google".to_string(), |m| m.label);
    let mut out = format!(
        "{account}: {}\n{}",
        care::in_words(&call.method),
        call.method
    );
    for (key, value) in &call.params {
        out.push_str(&format!(
            "\n{key}: {}",
            value.as_str().map_or(value.to_string(), str::to_string)
        ));
        if let Some(name) = value.as_str().and_then(reply::name_of) {
            out.push_str(&format!(" ({name})"));
        }
    }
    if !call.file.is_empty() {
        out.push_str(&format!("\nFile: {}", call.file));
    }
    if let Some(body) = &call.body {
        let shown = match reply::outgoing_mail(body) {
            Some(mail) => mail,
            None => serde_json::to_string_pretty(body).unwrap_or_default(),
        };
        let total = shown.chars().count();
        out.push_str("\n\n");
        out.extend(shown.chars().take(CARD_CHARS));
        if total > CARD_CHARS {
            let rest = total - CARD_CHARS;
            out.push_str(&format!("\n[{rest} more characters are not shown here]"));
        }
    }
    Some(out)
}

/// The sign-in a call uses: the one named, or the only one there is.
fn pick(lockbox: &Lockbox, account: &str) -> Result<hq_lockbox::Meta> {
    pick_of(lockbox, account, &Theirs::All)
}

/// [`pick`] for a caller that may not hear of every sign-in. With several there, one has to be named even
/// when the caller knows of one only, so that the owner's card says whose account it is.
fn pick_of(lockbox: &Lockbox, account: &str, theirs: &Theirs) -> Result<hq_lockbox::Meta> {
    let mut all: Vec<_> = lockbox
        .list()
        .into_iter()
        .filter(sign_in::is_google)
        .collect();
    let told = |m: &hq_lockbox::Meta| theirs.may(&m.name).is_some();
    if !account.is_empty() {
        return all
            .into_iter()
            .find(|m| m.name == account && told(m))
            .with_context(|| format!("there is no Google sign-in called {account:?}"));
    }
    match all.len() {
        0 => bail!(NOT_SIGNED_IN),
        1 => Ok(all.remove(0)),
        _ => {
            let names: Vec<String> = all
                .iter()
                .filter(|m| told(m))
                .map(|m| format!("{} ({})", m.name, m.label))
                .collect();
            bail!("say which `account`: {}", names.join(", "))
        }
    }
}

/// A vault file to send, read whole.
struct Upload {
    name: String,
    kind: String,
    bytes: Vec<u8>,
}

fn read_upload(vault: &Path, rel: &str) -> Result<Upload> {
    let rel = crate::deliver::checked_vault_file(vault, rel)?;
    let abs = vault.join(&rel);
    if std::fs::metadata(&abs)?.len() > MAX_FILE_BYTES {
        bail!("the file is larger than 25 MB");
    }
    let name = abs
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(Upload {
        kind: care::mime_of(&name)
            .unwrap_or("application/octet-stream")
            .to_string(),
        bytes: std::fs::read(&abs)?,
        name,
    })
}

/// Where a download is kept: a plain vault path of a file type HQ hands over, never a note, and
/// never on top of a file that is there.
fn save_place(vault: &Path, wanted: &str) -> Result<String> {
    let wanted = wanted.trim().trim_start_matches("./");
    let path = Path::new(wanted);
    let plain = path.components().all(|c| match c {
        Component::Normal(n) => !n.to_string_lossy().starts_with(['.', '_']),
        _ => false,
    });
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !plain || care::mime_of(wanted).is_none() || ext == "md" {
        bail!("`save_as` is a file name such as report.pdf, or a vault path to one");
    }
    let rel = if path.components().count() == 1 {
        Path::new(SAVE_FOLDER).join(path)
    } else {
        path.to_path_buf()
    };
    let stem = rel
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    for n in 1..1000 {
        let tried = match n {
            1 => rel.clone(),
            _ => rel.with_file_name(format!("{stem} {n}.{ext}")),
        };
        if !vault.join(&tried).exists() {
            let tried = tried.to_string_lossy().into_owned();
            hq_tool_api::util::assert_within_vault(vault, &tried)?;
            return Ok(tried);
        }
    }
    bail!("there are already many files called that")
}

/// The body of an upload: what the file is, then the file.
fn two_parts(about: &Value, file: &Upload) -> (String, Vec<u8>) {
    let boundary = format!("hq{:032x}", rand::random::<u128>());
    let mut out = format!(
        "--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{about}\r\n\
         --{boundary}\r\nContent-Type: {}\r\n\r\n",
        file.kind
    )
    .into_bytes();
    out.extend_from_slice(&file.bytes);
    out.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    (format!("multipart/related; boundary={boundary}"), out)
}

struct Answer {
    status: StatusCode,
    kind: String,
    bytes: Vec<u8>,
}

async fn read_bytes(mut resp: reqwest::Response) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if out.len() + chunk.len() > MAX_REPLY_BYTES {
            bail!("the answer is larger than 50 MB; ask for less");
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Sends one request with the pass on it, only to a place the sign-in is for.
async fn send(
    signed: &Signed,
    verb: &Method,
    url: &Url,
    body: Option<(String, Vec<u8>)>,
) -> Result<Answer> {
    signed.meta.require(url)?;
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TIMEOUT)
        .user_agent("hq")
        .build()?;
    let mut req = http
        .request(verb.clone(), url.clone())
        .bearer_auth(signed.token.as_str());
    req = match body {
        Some((kind, bytes)) => req.header(reqwest::header::CONTENT_TYPE, kind).body(bytes),
        // Google answers 411 to a change with no length.
        None if *verb != Method::GET => req.header(reqwest::header::CONTENT_LENGTH, 0),
        None => req,
    };
    let resp = req
        .send()
        .await
        .map_err(|e| anyhow::anyhow!("Google could not be reached: {}", e.without_url()))?;
    let status = resp.status();
    let kind = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    Ok(Answer {
        status,
        kind,
        bytes: read_bytes(resp).await?,
    })
}

/// Google's own words for a refusal, and what the owner can do about the common one.
fn refusal(answer: &Answer) -> anyhow::Error {
    let said: Value = serde_json::from_slice(&answer.bytes).unwrap_or_default();
    let message = said
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or("no reason given");
    let said_scope = message.contains("insufficient authentication scopes");
    let hint = if answer.status == StatusCode::FORBIDDEN && said_scope {
        " The owner allowed less than this needs: they can sign in again in Settings, Lockbox, and \
          choose \"Read and save\"."
    } else {
        ""
    };
    anyhow::anyhow!(
        "Google refused ({}): {message}{hint}",
        answer.status.as_u16()
    )
}

/// Whether Google answered that a file is not there (any more), or not for this sign-in.
fn says_gone(e: &anyhow::Error) -> bool {
    e.to_string().starts_with("Google refused (404)")
}

const SHARED: &str = "others can open it, so the owner is asked first: call again with \
    `shared_place: true`";

/// Stops an unasked save that would show up for somebody else. It asks Google about each file and
/// folder the call names; what Google does not say counts as shared.
async fn stays_private(call: &Call, signed: &Signed, drive: &str) -> Result<()> {
    let places = care::places(call);
    let edits = care::edits_a_file(call);
    if edits && !signed.edits_only_its_own_files() {
        bail!(
            "this sign-in can change every file of the owner's, so changing one waits for them: \
             call again with `shared_place: true`"
        );
    }
    for id in places {
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        {
            bail!("{id:?} is not a Google file id");
        }
        let url = Url::parse(&format!(
            "{drive}/drive/v3/files/{id}?fields=name,shared,driveId&supportsAllDrives=true"
        ))?;
        let answer = send(signed, &Method::GET, &url, None).await?;
        if !answer.status.is_success() {
            return Err(refusal(&answer));
        }
        let file: Value = serde_json::from_slice(&answer.bytes)?;
        let private = file.get("shared") == Some(&json!(false)) && file.get("driveId").is_none();
        if !private {
            let name = file.get("name").and_then(Value::as_str).unwrap_or("it");
            bail!("{name:?}: {SHARED}");
        }
    }
    Ok(())
}

const DRIVE: &str = "https://www.googleapis.com";

/// HQ in the owner's Google account.
pub struct GoogleTool {
    vault: PathBuf,
    door: Door,
}

impl GoogleTool {
    pub fn new(vault: impl Into<PathBuf>, door: Door) -> Self {
        Self {
            vault: vault.into(),
            door,
        }
    }

    async fn run_with(
        &self,
        lockbox: &Lockbox,
        call: &Call,
        args: &Value,
        asked: bool,
        service: &methods::Service,
        drive: &str,
    ) -> Result<Value> {
        let described = service.method(&call.method)?;
        let looks = call.care() == Care::Look;
        if looks && described.verb != Method::GET && !care::LOOKS_WITH_POST.contains(&&*call.method)
        {
            bail!("{} changes something", call.method);
        }
        let upload = match call.file.as_str() {
            "" => None,
            rel => Some(read_upload(&self.vault, rel)?),
        };
        let save_as = match call.save_as.as_str() {
            "" => None,
            wanted => Some(save_place(&self.vault, wanted)?),
        };
        let url = described.url(&call.params, upload.is_some())?;
        let body = match (&upload, &call.body) {
            (Some(file), about) => {
                let mut about = about.clone().unwrap_or_else(|| json!({}));
                if call.method == "drive.files.create" && about.get("name").is_none() {
                    about["name"] = json!(file.name);
                }
                Some(two_parts(&about, file))
            }
            (None, Some(b)) if call.method.starts_with("gmail.") => {
                let mut b = b.clone();
                reply::seal_mail(&mut b);
                Some(("application/json".to_string(), b.to_string().into_bytes()))
            }
            (None, Some(b)) => Some(("application/json".to_string(), b.to_string().into_bytes())),
            (None, None) => None,
        };

        let theirs = Theirs::of(&self.door, lockbox, args)?;
        let item = pick_of(lockbox, &call.account, &theirs)?;
        let access = call.needs();
        let what = call.in_record();
        let open = || self.door.open(lockbox, args, &item, access, &what, asked);
        let mut opened = open().await?;
        let mut signed = sign_in::pass(&opened).await?;
        if !looks && !asked {
            stays_private(call, &signed, drive).await?;
        }
        let mut answer = send(&signed, &described.verb, &url, body.clone()).await?;
        if answer.status == StatusCode::UNAUTHORIZED {
            // Google ended the pass early. Nothing was done, so once more with a new one.
            sign_in::forget_pass(&item.name);
            opened = open().await?;
            signed = sign_in::pass(&opened).await?;
            answer = send(&signed, &described.verb, &url, body).await?;
        }
        if !answer.status.is_success() {
            lockbox.failed(&opened, &what)?;
            return Err(refusal(&answer));
        }
        if let Some(rel) = save_as {
            let abs = self.vault.join(&rel);
            if let Some(dir) = abs.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let bytes = match call.method.ends_with(".attachments.get") {
                true => reply::attachment(&answer.bytes).context("Gmail sent no attachment")?,
                false => answer.bytes,
            };
            std::fs::write(&abs, &bytes)?;
            return Ok(json!({"saved": rel, "bytes": bytes.len()}));
        }
        Ok(shown(&call.method, &answer, &signed.token))
    }
}

/// What the model reads of an answer.
fn shown(method: &str, answer: &Answer, token: &str) -> Value {
    if answer.bytes.is_empty() {
        return json!({"done": true});
    }
    let Ok(text) = std::str::from_utf8(&answer.bytes) else {
        return json!({
            "content_type": answer.kind,
            "note": format!(
                "{} bytes that are not text. Call again with `save_as` to keep it as a file.",
                answer.bytes.len()
            ),
        });
    };
    let text = text.replace(token, "[REDACTED]");
    let text = match serde_json::from_str::<Value>(&text) {
        Ok(mut v) => {
            reply::remember_names(&v);
            if method.starts_with("gmail.") {
                reply::open_mail(&mut v);
            }
            if v.to_string().chars().count() <= MAX_REPLY_CHARS {
                return v;
            }
            v.to_string()
        }
        Err(_) => text,
    };
    let total = text.chars().count();
    if total <= MAX_REPLY_CHARS {
        return json!({"text": text});
    }
    let cut: String = text.chars().take(MAX_REPLY_CHARS).collect();
    json!({
        "text": cut,
        "note": format!(
            "cut at {MAX_REPLY_CHARS} of {total} characters; ask for fewer results or name `fields`"
        ),
    })
}

/// What a method takes, or the methods of a service. Needs no sign-in.
async fn help(name: &str, door: &Door, args: &Value) -> Result<Value> {
    if name.is_empty() {
        let all: Vec<&str> = methods::SERVICES.iter().map(|(n, _)| *n).collect();
        let mut accounts = Vec::new();
        if let Ok(b) = hq_lockbox::installed() {
            let theirs = Theirs::of(door, &b, args)?;
            accounts = sign_in::accounts(&b, |name| theirs.may(name).is_some());
        }
        return Ok(json!({"services": all, "accounts": accounts}));
    }
    let service = methods::service(name).await?;
    if name.contains('.') {
        return Ok(service.method(name)?.help(name));
    }
    Ok(json!({"methods": service.names()}))
}

#[async_trait]
impl HqTool for GoogleTool {
    fn name(&self) -> &str {
        TOOL
    }
    fn description(&self) -> &str {
        "The owner's Google account: Drive, Gmail, Calendar, Docs, Sheets, Slides, Tasks, Contacts. \
         `method` as Google names it, with `params` and `body`: drive.files.list {\"q\": \"name \
         contains 'budget'\"}, drive.files.export {\"fileId\": id, \"mimeType\": \"text/markdown\"}. \
         `help: true` says what a method takes, or lists a service's methods. Looking runs at once, \
         and so does saving that stays the owner's: a new file, a draft, a task, an event with no \
         guests, sheet values with valueInputOption RAW. Mail `raw` is the message as plain text, \
         headers first. Sending, sharing, inviting and deleting wait for the owner."
    }
    fn search_hint(&self) -> Option<&str> {
        // Not "sheet": a sheet the owner asks for is one HQ makes itself, with the office tools.
        Some("Google Drive, Gmail mail, Google Calendar events, contacts")
    }
    fn category(&self) -> &str {
        "workspace"
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "method": {"type": "string", "description": "service.resource.method"},
                "params": {"type": "object", "description": "Path and query parameters"},
                "body": {"type": "object"},
                "account": {"type": "string", "description": "Only when there are several sign-ins"},
                "file": {"type": "string", "description": "Vault file to upload"},
                "save_as": {"type": "string", "description": "Keep the answer as this vault file; with params.alt = media for a Drive file"},
                "shared_place": {"type": "boolean", "description": "The file or folder is shared with others: the owner is asked"},
                "help": {"type": "boolean"}
            },
            "required": ["method"]
        })
    }

    async fn validate(&self, args: &Value) -> ValidationResult {
        if wants_help(args) {
            return ValidationResult::of(Ok(()));
        }
        ValidationResult::of(self.check(args).await)
    }

    async fn cannot_run_now(&self, args: &Value) -> Option<String> {
        if wants_help(args) {
            return None;
        }
        match hq_lockbox::installed() {
            Ok(b) if b.trouble().is_none() => Theirs::of(&self.door, &b, args)
                .and_then(|theirs| pick_of(&b, &arg_str(args, "account"), &theirs))
                .err()
                .map(|e| e.to_string()),
            Ok(b) => b.trouble(),
            Err(e) => Some(e.to_string()),
        }
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        if wants_help(&args) {
            return help(&arg_str(&args, "method"), &self.door, &args).await;
        }
        let call = Call::parse(&args)?;
        let ask = call.care() == Care::Ask;
        self.outside_limits(&call, &args)?;
        owner_attestation::require_when(ask, &args)?;
        let service = methods::service(&call.method).await?;
        self.run_with(
            &*hq_lockbox::installed()?,
            &call,
            &args,
            ask,
            &service,
            DRIVE,
        )
        .await
    }
}

impl GoogleTool {
    /// What a caller from outside HQ's own chat may not do. Told from the call alone, so a refusal
    /// never waits for Google.
    fn outside_limits(&self, call: &Call, args: &Value) -> Result<()> {
        if !self.door.is_outside() {
            return Ok(());
        }
        if call.care() == Care::Ask && !owner_attestation::granted(args) {
            bail!(door::NOT_FROM_HERE);
        }
        // The vault has rules of its own about who reads and writes there.
        if !call.file.is_empty() || !call.save_as.is_empty() {
            bail!("`file` and `save_as` work in HQ's own chat only");
        }
        Ok(())
    }

    /// A mistake in a call, said before anybody is asked.
    async fn check(&self, args: &Value) -> Result<()> {
        let call = Call::parse(args)?;
        self.outside_limits(&call, args)?;
        let lockbox = hq_lockbox::installed()?;
        let theirs = Theirs::of(&self.door, &lockbox, args)?;
        let meta = pick_of(&lockbox, &call.account, &theirs)?;
        if !meta.on {
            return Err(hq_lockbox::LockboxError::Off(meta.name).into());
        }
        if !call.file.is_empty() {
            crate::deliver::checked_vault_file(&self.vault, &call.file)?;
        }
        if !call.save_as.is_empty() {
            save_place(&self.vault, &call.save_as)?;
        }
        let service = methods::service(&call.method).await?;
        service
            .method(&call.method)?
            .url(&call.params, !call.file.is_empty())?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "tool_tests.rs"]
mod tests;
