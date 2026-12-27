//! The files a call to a connected tool carries: named vault files, bytes typed into the call,
//! and handles to files uploaded earlier.

use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use hq_db::connected_sends::Upload;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use super::files;

const NAME_KEYS: &[&str] = &["attachmentname", "filename", "name"];
const BYTES_KEYS: &[&str] = &["content", "data"];
/// Keys whose value points at a file the service holds.
const HANDLE_KEYS: &[&str] = &["path", "fileid", "storename", "attachmentid", "uploadid"];
/// A shorter value is not taken to identify a file.
const MIN_HANDLE_CHARS: usize = 8;
const MAX_SHOWN_CHARS: usize = 200;
const MAX_LISTED: usize = 20;

/// One file a call carries.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Listed {
    pub name: String,
    pub path: Option<String>,
    pub bytes: Option<u64>,
    /// Set when this call carries the bytes themselves.
    pub sha256: Option<String>,
    /// The path as the call spells it, for a named vault file.
    pub asked: Option<String>,
}

impl Listed {
    /// `Attachment: <name> | <vault path> | <bytes>`, `-` where HQ does not know.
    pub fn line(&self) -> String {
        format!(
            "Attachment: {} | {} | {}",
            shown(&self.name),
            self.path.as_deref().map_or("-".into(), shown),
            self.bytes.map_or("-".into(), |b| b.to_string())
        )
    }
}

/// One line of a stranger's or an agent's words, safe to stand on a card.
fn shown(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() || c == '|' { ' ' } else { c })
        .take(MAX_SHOWN_CHARS)
        .collect();
    let flat = hq_core::text::show_hidden(flat.trim());
    if flat.is_empty() { "-".into() } else { flat }
}

fn squeezed(key: &str) -> String {
    key.chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

fn field<'a>(map: &'a Map<String, Value>, wanted: &[&str]) -> Option<&'a str> {
    wanted.iter().find_map(|w| {
        map.iter()
            .find(|(k, _)| squeezed(k) == *w)
            .and_then(|(_, v)| v.as_str())
    })
}

fn has_ref(v: &Value) -> bool {
    match v {
        Value::Object(map) => map.contains_key(files::REF) || map.values().any(has_ref),
        Value::Array(all) => all.iter().any(has_ref),
        _ => false,
    }
}

struct Walk<'a> {
    vault: Option<&'a Path>,
    known: &'a [Upload],
    out: Vec<Listed>,
}

impl Walk<'_> {
    fn named(&mut self, map: &Map<String, Value>, name: Option<&str>) {
        let Some(asked) = map.get(files::REF).and_then(Value::as_str) else {
            return;
        };
        let asked = asked.trim();
        let opened = self.vault.and_then(|v| files::open(v, asked).ok());
        let file_name = asked.rsplit('/').next().unwrap_or(asked);
        self.out.push(Listed {
            name: name.unwrap_or(file_name).to_string(),
            path: Some(
                opened
                    .as_ref()
                    .map_or_else(|| asked.to_string(), |o| o.path.clone()),
            ),
            bytes: opened.as_ref().map(|o| o.bytes.len() as u64),
            sha256: opened.map(|o| o.sha256),
            asked: Some(asked.to_string()),
        });
    }

    /// One entry of a list of attachments that names no vault file.
    fn attachment(&mut self, element: &Value) {
        let map = element.as_object();
        let name = map.and_then(|m| field(m, NAME_KEYS));
        let typed = map.and_then(|m| field(m, BYTES_KEYS)).and_then(|text| {
            let packed: String = text.chars().filter(|c| !c.is_ascii_whitespace()).collect();
            (!packed.is_empty()).then(|| STANDARD.decode(packed).ok())?
        });
        if let Some(bytes) = typed {
            self.out.push(Listed {
                name: name.unwrap_or("-").to_string(),
                bytes: Some(bytes.len() as u64),
                sha256: Some(hex::encode(Sha256::digest(&bytes))),
                ..Listed::default()
            });
            return;
        }
        let upload = self.known.iter().find(|u| points_at(element, &u.handle));
        let id = map
            .and_then(|m| field(m, HANDLE_KEYS))
            .or_else(|| element.as_str());
        self.out.push(Listed {
            name: name
                .or_else(|| upload.map(|u| u.name.as_str()))
                .or(id)
                .unwrap_or("-")
                .to_string(),
            path: upload.and_then(|u| u.path.clone()),
            bytes: upload.map(|u| u.bytes),
            ..Listed::default()
        });
    }

    fn walk(&mut self, v: &Value, name: Option<&str>) {
        if self.out.len() >= MAX_LISTED {
            return;
        }
        match v {
            Value::Object(map) if map.contains_key(files::REF) => self.named(map, name),
            Value::Object(map) => {
                let name = field(map, NAME_KEYS);
                for (key, v) in map {
                    let list = squeezed(key).contains("attach");
                    match v {
                        Value::Array(all) if list => {
                            for element in all.iter().take(MAX_LISTED) {
                                if has_ref(element) {
                                    self.walk(element, name);
                                } else if element.is_object() || element.is_string() {
                                    self.attachment(element);
                                }
                            }
                        }
                        Value::Object(one) if list && field(one, NAME_KEYS).is_some() => {
                            if has_ref(v) {
                                self.walk(v, name);
                            } else {
                                self.attachment(v);
                            }
                        }
                        _ => self.walk(v, name),
                    }
                }
            }
            Value::Array(all) => all.iter().for_each(|v| self.walk(v, name)),
            _ => {}
        }
    }
}

/// Every file `args` carries. Without a `vault` a named file is listed with no size.
pub fn of(vault: Option<&Path>, known: &[Upload], args: &Value) -> Vec<Listed> {
    let mut walk = Walk {
        vault,
        known,
        out: Vec::new(),
    };
    walk.walk(args, None);
    walk.out
}

/// Whether an entry of an attachment list is the file behind `handle`: a handle field it shares
/// holds the same value, and none it shares holds another.
fn points_at(element: &Value, handle: &Value) -> bool {
    let Some(handle) = handle.as_object() else {
        return false;
    };
    let is_value = |v: &str| v.len() >= MIN_HANDLE_CHARS;
    match element {
        Value::String(s) => is_value(s) && handle.values().any(|v| v.as_str() == Some(s)),
        Value::Object(map) => {
            let mut same = false;
            for (key, value) in map {
                let key = squeezed(key);
                if !HANDLE_KEYS.iter().any(|h| key.contains(h)) {
                    continue;
                }
                let held = handle.iter().find(|(k, _)| squeezed(k) == key);
                if let Some((_, held)) = held {
                    if held != value {
                        return false;
                    }
                    same |= value.as_str().is_some_and(is_value);
                }
            }
            same
        }
        _ => false,
    }
}

/// One thing in an upload's answer that points at a file.
pub struct Handle {
    pub name: Option<String>,
    pub fields: Value,
}

pub fn handles(answer: &Value) -> Vec<Handle> {
    fn walk(v: &Value, out: &mut Vec<Handle>) {
        match v {
            Value::Object(map) => {
                let points = map.iter().any(|(k, v)| {
                    let k = squeezed(k);
                    v.is_string() && (k == "id" || HANDLE_KEYS.iter().any(|h| k.contains(h)))
                });
                if points {
                    let fields = map
                        .iter()
                        .filter(|(_, v)| v.is_string() || v.is_number())
                        .map(|(k, v)| (k.clone(), v.clone()))
                        .collect();
                    out.push(Handle {
                        name: field(map, NAME_KEYS).map(str::to_string),
                        fields: Value::Object(fields),
                    });
                } else {
                    map.values().for_each(|v| walk(v, out));
                }
            }
            Value::Array(all) => all.iter().for_each(|v| walk(v, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    walk(answer, &mut out);
    out
}
