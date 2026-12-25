//! What each Google method takes and where it goes, read from Google's own published description of
//! its services (the discovery documents). HQ knows no list of methods by heart, so a method Google
//! adds works the day it appears. A description is public: fetching one needs no sign-in.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use reqwest::Method;
use serde_json::{Value, json};
use url::Url;

/// The services HQ speaks to: the first word of a method, and the version of its API.
pub const SERVICES: &[(&str, &str)] = &[
    ("drive", "v3"),
    ("gmail", "v1"),
    ("calendar", "v3"),
    ("docs", "v1"),
    ("sheets", "v4"),
    ("slides", "v1"),
    ("tasks", "v1"),
    ("people", "v1"),
];

const DISCOVERY: &str = "https://www.googleapis.com/discovery/v1/apis";
const KEEP: Duration = Duration::from_secs(30 * 24 * 60 * 60);
const TIMEOUT: Duration = Duration::from_secs(60);
const MAX_DOC: usize = 4 * 1024 * 1024;
const MAX_ABOUT: usize = 200;

#[derive(Debug, Clone)]
struct Param {
    in_path: bool,
    required: bool,
    about: String,
}

/// One method, as described.
#[derive(Debug, Clone)]
pub struct Described {
    pub verb: Method,
    /// `https://www.googleapis.com/drive/v3/files/{fileId}`
    address: String,
    upload_address: Option<String>,
    params: BTreeMap<String, Param>,
    about: String,
    has_body: bool,
}

/// One service's description.
#[derive(Debug)]
pub struct Service {
    methods: BTreeMap<String, Described>,
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn first_line(v: &Value) -> String {
    let all = text(v, "description").trim();
    let line = all.split(". ").next().unwrap_or(all);
    line.chars().take(MAX_ABOUT).collect()
}

fn params_of(v: &Value) -> impl Iterator<Item = (String, Param)> {
    v.get("parameters")
        .and_then(Value::as_object)
        .into_iter()
        .flatten()
        .map(|(name, p)| {
            let param = Param {
                in_path: text(p, "location") == "path",
                required: p.get("required").and_then(Value::as_bool).unwrap_or(false),
                about: first_line(p),
            };
            (name.clone(), param)
        })
}

impl Service {
    pub fn read(name: &str, doc: &Value) -> Result<Self> {
        let root = text(doc, "rootUrl");
        let base = format!("{root}{}", text(doc, "servicePath"));
        // `fields`, `alt` and the like belong to every method. The ones that carry a key do not
        // belong in anybody's request.
        let shared: BTreeMap<String, Param> = params_of(doc)
            .filter(|(n, _)| matches!(n.as_str(), "fields" | "alt" | "quotaUser"))
            .collect();
        let mut methods = BTreeMap::new();
        let mut waiting = vec![(name.to_string(), doc)];
        while let Some((path, node)) = waiting.pop() {
            for (n, m) in node
                .get("methods")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                let Ok(verb) = text(m, "httpMethod").parse::<Method>() else {
                    continue;
                };
                let upload = m
                    .pointer("/mediaUpload/protocols/simple/path")
                    .and_then(Value::as_str)
                    .map(|p| format!("{root}{}", p.trim_start_matches('/')));
                let mut params = shared.clone();
                params.extend(params_of(m));
                methods.insert(
                    format!("{path}.{n}"),
                    Described {
                        verb,
                        address: format!("{base}{}", text(m, "path")),
                        upload_address: upload,
                        params,
                        about: first_line(m),
                        has_body: m.get("request").is_some(),
                    },
                );
            }
            for (n, r) in node
                .get("resources")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                waiting.push((format!("{path}.{n}"), r));
            }
        }
        if methods.is_empty() {
            bail!("Google's description of {name} was not understood");
        }
        Ok(Self { methods })
    }

    pub fn method(&self, name: &str) -> Result<&Described> {
        self.methods.get(name).with_context(|| {
            let last = name.rsplit('.').next().unwrap_or(name);
            let near: Vec<&str> = self
                .methods
                .keys()
                .filter(|k| k.rsplit('.').next() == Some(last))
                .take(12)
                .map(String::as_str)
                .collect();
            format!(
                "Google has no method {name:?}. Near it: {}",
                near.join(", ")
            )
        })
    }

    pub fn names(&self) -> Vec<&str> {
        self.methods.keys().map(String::as_str).collect()
    }
}

/// Letters that stand for themselves in a path; `{+name}` keeps `/` too.
fn escape(value: &str, keep_slash: bool) -> String {
    let mut out = String::new();
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~@".contains(&b) || (keep_slash && b == b'/') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn plain(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

impl Described {
    pub fn takes_a_file(&self) -> bool {
        self.upload_address.is_some()
    }

    /// The whole address of a call with `given` in it.
    pub fn url(&self, given: &serde_json::Map<String, Value>, with_file: bool) -> Result<Url> {
        for (name, p) in &self.params {
            if p.required && !given.contains_key(name) {
                bail!("`params` lacks {name:?}: {}", p.about);
            }
        }
        let mut address = match (&self.upload_address, with_file) {
            (Some(u), true) => u.clone(),
            (None, true) => bail!("this method takes no file"),
            _ => self.address.clone(),
        };
        let mut query = Vec::new();
        for (name, value) in given {
            let Some(p) = self.params.get(name) else {
                let known: Vec<&str> = self.params.keys().map(String::as_str).collect();
                bail!(
                    "this method has no parameter {name:?}. It has: {}",
                    known.join(", ")
                );
            };
            if p.in_path {
                let value = plain(value).with_context(|| format!("{name:?} is one value"))?;
                if value.is_empty() || value.split('/').any(|s| s == "." || s == "..") {
                    bail!("{name:?} is not an id");
                }
                address = address
                    .replace(&format!("{{+{name}}}"), &escape(&value, true))
                    .replace(&format!("{{{name}}}"), &escape(&value, false));
                continue;
            }
            let many = value
                .as_array()
                .cloned()
                .unwrap_or_else(|| vec![value.clone()]);
            for one in many {
                let one = plain(&one).with_context(|| format!("{name:?} is text or a number"))?;
                query.push((name.clone(), one));
            }
        }
        let mut url = Url::parse(&address)?;
        if with_file {
            query.push(("uploadType".into(), "multipart".into()));
        }
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query);
        }
        Ok(url)
    }

    /// What the method takes, for a model that has not used it before.
    pub fn help(&self, name: &str) -> Value {
        let params: serde_json::Map<String, Value> = self
            .params
            .iter()
            .map(|(n, p)| {
                let must = if p.required { "Required. " } else { "" };
                (n.clone(), json!(format!("{must}{}", p.about)))
            })
            .collect();
        json!({
            "method": name,
            "about": self.about,
            "params": params,
            "takes_body": self.has_body,
            "takes_file": self.takes_a_file(),
        })
    }
}

static KNOWN: Mutex<Option<HashMap<&'static str, Arc<Service>>>> = Mutex::new(None);

fn cache_file(name: &str, version: &str) -> PathBuf {
    hq_core::config::HqConfig::hq_dir()
        .join("cache/google")
        .join(format!("{name}-{version}.json"))
}

fn fresh(path: &std::path::Path) -> bool {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().is_ok_and(|age| age < KEEP))
}

async fn fetch(name: &str, version: &str) -> Result<String> {
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(TIMEOUT)
        .build()?;
    let resp = http
        .get(format!("{DISCOVERY}/{name}/{version}/rest"))
        .send()
        .await?
        .error_for_status()?;
    let body = resp.text().await?;
    if body.len() > MAX_DOC {
        bail!("Google's description of {name} is too large");
    }
    Ok(body)
}

/// The service a method belongs to, from memory, from disk, or from Google once a month.
pub async fn service(method: &str) -> Result<Arc<Service>> {
    let first = method.split('.').next().unwrap_or_default();
    let Some((name, version)) = SERVICES.iter().find(|(n, _)| *n == first) else {
        let all: Vec<&str> = SERVICES.iter().map(|(n, _)| *n).collect();
        bail!("a method starts with one of: {}", all.join(", "));
    };
    if let Some(known) = KNOWN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .and_then(|k| k.get(name).cloned())
    {
        return Ok(known);
    }
    let path = cache_file(name, version);
    let on_disk = || std::fs::read_to_string(&path).ok();
    let body = match on_disk().filter(|_| fresh(&path)) {
        Some(kept) => kept,
        None => match fetch(name, version).await {
            Ok(new) => {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = std::fs::write(&path, &new);
                new
            }
            // An old description beats none: methods rarely change.
            Err(e) => on_disk().with_context(|| format!("Google could not be reached: {e}"))?,
        },
    };
    let read = serde_json::from_str::<Value>(&body)
        .map_err(anyhow::Error::from)
        .and_then(|doc| Service::read(name, &doc));
    if read.is_err() {
        let _ = std::fs::remove_file(&path);
    }
    let service = Arc::new(read?);
    KNOWN
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get_or_insert_default()
        .insert(name, service.clone());
    Ok(service)
}

#[cfg(test)]
#[path = "methods_tests.rs"]
mod tests;
#[cfg(test)]
pub(super) use tests::sample;
