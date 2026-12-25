//! What is in the Lockbox: the readable part of an item ([`Meta`]) and its values ([`Secret`]).

use std::collections::BTreeMap;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

use crate::error::{LockboxError, Result};
use crate::origin::{origin_of, parse_origin};

const MAX_NAME: usize = 48;
const MAX_LOGIN_NAME: usize = 32;
const MAX_LABEL: usize = 80;
const MAX_ORIGINS: usize = 16;
const MAX_FIELDS: usize = 16;
/// A private key or a long token fits; a whole file does not.
const MAX_VALUE: usize = 16 * 1024;
/// Shorter values are not searched for in text: they would match ordinary words.
const MIN_SCRUBBED: usize = 6;
const REMOVED: &str = "[REDACTED]";

/// Names of the values an item holds.
pub mod field {
    pub const KEY: &str = "key";
    pub const USERNAME: &str = "username";
    pub const PASSWORD: &str = "password";
    pub const TOTP: &str = "totp";
    pub const CLIENT_ID: &str = "client_id";
    pub const CLIENT_SECRET: &str = "client_secret";
    pub const REFRESH_TOKEN: &str = "refresh_token";
    pub const ACCESS_TOKEN: &str = "access_token";
    pub const EXPIRES_AT: &str = "expires_at";
    pub const TOKEN_URL: &str = "token_url";
    pub const SCOPES: &str = "scopes";
    /// Who runs the sign-in of a remote tool, by the name it gives itself.
    pub const ISSUER: &str = "issuer";
    /// The address of the remote tool a sign-in is for.
    pub const SERVER: &str = "server";
    /// What the sign-in's own service calls that tool.
    pub const RESOURCE: &str = "resource";
    /// How the client's secret is sent when the sign-in is renewed.
    pub const CLIENT_AUTH: &str = "client_auth";

    /// Fields that are not themselves secret, so they are not searched for in text.
    pub(super) const PLAIN: &[&str] = &[
        CLIENT_ID,
        EXPIRES_AT,
        TOKEN_URL,
        SCOPES,
        USERNAME,
        ISSUER,
        SERVER,
        RESOURCE,
        CLIENT_AUTH,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// One key for a service's API.
    ApiKey,
    /// A sign-in to a tool that renews itself (OAuth).
    SignIn,
    /// An account name and password for a website.
    WebsiteLogin,
}

/// How a key is put on a request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SendAs {
    /// `Authorization: Bearer <key>`
    Bearer,
    /// `<name>: <key>`
    Header(String),
    /// `Authorization: Basic <username:password>`
    Basic,
    /// Never on a request HQ makes: a website login is typed into the site.
    Nowhere,
}

impl SendAs {
    /// `bearer`, `basic`, `header:<name>` or `typed` (a website login), as the owner and a model write it.
    pub fn parse(text: &str) -> Result<Self> {
        let text = text.trim();
        match text.to_ascii_lowercase().as_str() {
            "" | "bearer" => Ok(Self::Bearer),
            "basic" => Ok(Self::Basic),
            "typed" => Ok(Self::Nowhere),
            lower if lower.starts_with("header:") => {
                let name = text["header:".len()..].trim();
                check_header(name)?;
                Ok(Self::Header(name.to_string()))
            }
            _ => Err(LockboxError::Invalid(format!(
                "{text:?} is not a way to send a key; use bearer, basic, header:<name> or typed"
            ))),
        }
    }

    /// The values an item sent this way holds, with what each is called on a form.
    pub fn fields(&self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Bearer | Self::Header(_) => &[(field::KEY, "Key")],
            Self::Basic | Self::Nowhere => &[
                (field::USERNAME, "Account name"),
                (field::PASSWORD, "Password"),
            ],
        }
    }
}

/// The part of an item anyone who may read the Lockbox folder can see. It is bound to the seal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    pub name: String,
    pub label: String,
    pub kind: Kind,
    /// Where it may be sent, each a whole origin.
    pub origins: Vec<String>,
    pub send_as: SendAs,
    /// Off means HQ leaves it alone until the owner switches it on.
    pub on: bool,
    pub created_at: i64,
    pub updated_at: i64,
}

impl Meta {
    /// Whether this item may be sent to `url`.
    pub fn allows(&self, url: &Url) -> bool {
        origin_of(url).is_some_and(|o| self.origins.contains(&o))
    }

    /// [`Self::allows`], as an error that names the place and not the item's value.
    pub fn require(&self, url: &Url) -> Result<()> {
        if self.allows(url) {
            return Ok(());
        }
        Err(LockboxError::WrongPlace {
            item: self.name.clone(),
            to: url.host_str().unwrap_or("that address").to_string(),
        })
    }
}

/// An item to put in.
pub struct NewItem {
    pub name: String,
    pub label: String,
    pub kind: Kind,
    pub origins: Vec<String>,
    pub send_as: SendAs,
    pub on: bool,
}

impl NewItem {
    /// The checked readable part, before any value is asked for.
    pub fn check(&self, now: i64) -> Result<Meta> {
        check_name(&self.name)?;
        let label = match self.label.trim() {
            "" => self.name.clone(),
            l => l.to_string(),
        };
        if label.chars().count() > MAX_LABEL || label.chars().any(char::is_control) {
            return Err(LockboxError::Invalid(format!(
                "a label is one line of up to {MAX_LABEL} characters"
            )));
        }
        let mut origins = Vec::new();
        for text in &self.origins {
            let origin = parse_origin(text)?;
            if !origins.contains(&origin) {
                origins.push(origin);
            }
        }
        if origins.is_empty() || origins.len() > MAX_ORIGINS {
            return Err(LockboxError::Invalid(format!(
                "name the sites it is for, 1 to {MAX_ORIGINS}"
            )));
        }
        if let SendAs::Header(name) = &self.send_as {
            check_header(name)?;
        }
        if (self.kind == Kind::WebsiteLogin) != (self.send_as == SendAs::Nowhere) {
            return Err(LockboxError::Invalid(
                "a website login is typed into its site and never sent on a request".into(),
            ));
        }
        if self.kind == Kind::WebsiteLogin {
            check_login_name(&self.name)?;
        }
        Ok(Meta {
            name: self.name.clone(),
            label,
            kind: self.kind,
            origins,
            send_as: self.send_as.clone(),
            on: self.on,
            created_at: now,
            updated_at: now,
        })
    }
}

/// A name is lowercase letters, digits, `_` and `-`: it is a file name and a word a model says.
pub fn check_name(name: &str) -> Result<()> {
    let ok = !name.is_empty()
        && name.len() <= MAX_NAME
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(LockboxError::Invalid(format!(
            "a name is up to {MAX_NAME} lowercase letters, digits, '_' or '-'"
        )))
    }
}

/// A login's name is also what the browser tool calls it, and that is stricter.
fn check_login_name(name: &str) -> Result<()> {
    let ok = name.len() <= MAX_LOGIN_NAME
        && name.as_bytes()[0].is_ascii_lowercase()
        && !name.contains('-')
        && !name.contains("__")
        && !name.ends_with('_');
    if ok {
        Ok(())
    } else {
        Err(LockboxError::Invalid(format!(
            "a website login's name starts with a letter and is up to {MAX_LOGIN_NAME} lowercase \
             letters, digits and single '_'"
        )))
    }
}

/// Headers that say where a request goes or how it is framed are never set from an item.
fn check_header(name: &str) -> Result<()> {
    const REFUSED: &[&str] = &[
        "host",
        "content-length",
        "transfer-encoding",
        "connection",
        "te",
        "trailer",
        "upgrade",
    ];
    let lower = name.to_ascii_lowercase();
    let ok = !name.is_empty()
        && name.len() <= 64
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        && !REFUSED.contains(&lower.as_str());
    if ok {
        Ok(())
    } else {
        Err(LockboxError::Invalid(format!(
            "{name:?} is not a header a key can go in"
        )))
    }
}

/// The values of an item. They are wiped when dropped and never printed.
#[derive(Default, Clone)]
pub struct Secret(BTreeMap<String, Zeroizing<String>>);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Secret({})", self.names().collect::<Vec<_>>().join(", "))
    }
}

impl Secret {
    pub fn new() -> Self {
        Self::default()
    }

    /// One value. A control character is refused: it could split a header or a form.
    pub fn with(mut self, name: &str, value: impl Into<Zeroizing<String>>) -> Result<Self> {
        self.set(name, value)?;
        Ok(self)
    }

    pub fn set(&mut self, name: &str, value: impl Into<Zeroizing<String>>) -> Result<()> {
        let value = value.into();
        if value.is_empty() || value.len() > MAX_VALUE {
            return Err(LockboxError::Invalid(format!(
                "a value is 1 to {MAX_VALUE} bytes"
            )));
        }
        if value.chars().any(char::is_control) {
            return Err(LockboxError::Invalid(
                "a value is one line, with no control characters".into(),
            ));
        }
        if self.0.len() >= MAX_FIELDS && !self.0.contains_key(name) {
            return Err(LockboxError::Invalid("too many values".into()));
        }
        self.0.insert(name.to_string(), value);
        Ok(())
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.0.get(name).map(|v| v.as_str())
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The header that carries this item on a request, by the item's own rule.
    pub fn header(&self, meta: &Meta) -> Result<(String, Zeroizing<String>)> {
        let need = |name: &str| {
            self.get(name).ok_or_else(|| {
                LockboxError::Invalid(format!("{:?} holds no {name} to send", meta.name))
            })
        };
        let key = || match meta.kind {
            Kind::SignIn => need(field::ACCESS_TOKEN),
            _ => need(field::KEY),
        };
        Ok(match &meta.send_as {
            SendAs::Bearer => (
                "Authorization".into(),
                Zeroizing::new(format!("Bearer {}", key()?)),
            ),
            SendAs::Header(name) => (name.clone(), Zeroizing::new(key()?.to_string())),
            SendAs::Basic => {
                let pair = Zeroizing::new(format!(
                    "{}:{}",
                    need(field::USERNAME)?,
                    need(field::PASSWORD)?
                ));
                (
                    "Authorization".into(),
                    Zeroizing::new(format!("Basic {}", STANDARD.encode(pair.as_bytes()))),
                )
            }
            SendAs::Nowhere => {
                return Err(LockboxError::Invalid(format!(
                    "{:?} is a website login and is never sent on a request",
                    meta.name
                )));
            }
        })
    }

    /// `text` with every form these values take in ordinary replies removed: as they are, in
    /// base64, in a web address and inside a JSON string.
    pub fn scrub(&self, text: &str) -> String {
        let mut forms: Vec<Zeroizing<String>> = Vec::new();
        for (name, value) in &self.0 {
            if field::PLAIN.contains(&name.as_str()) || value.len() < MIN_SCRUBBED {
                continue;
            }
            forms.push(value.clone());
            forms.push(Zeroizing::new(STANDARD_NO_PAD.encode(value.as_bytes())));
            forms.push(Zeroizing::new(URL_SAFE_NO_PAD.encode(value.as_bytes())));
            forms.push(Zeroizing::new(
                url::form_urlencoded::byte_serialize(value.as_bytes()).collect(),
            ));
            if let Ok(quoted) = serde_json::to_string(value.as_str()) {
                forms.push(Zeroizing::new(quoted[1..quoted.len() - 1].to_string()));
            }
        }
        if let (Some(u), Some(p)) = (self.get(field::USERNAME), self.get(field::PASSWORD)) {
            let pair = Zeroizing::new(format!("{u}:{p}"));
            forms.push(Zeroizing::new(STANDARD_NO_PAD.encode(pair.as_bytes())));
        }
        // Longest first, so a form inside another does not leave its ends behind.
        forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
        let mut out = text.to_string();
        for form in &forms {
            if out.contains(form.as_str()) {
                let clean = out.replace(form.as_str(), REMOVED);
                out.zeroize();
                out = clean;
            }
        }
        out
    }

    pub(crate) fn to_bytes(&self) -> Zeroizing<Vec<u8>> {
        let plain: BTreeMap<&str, &str> = self
            .0
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        // Writing into a wiped buffer that is large enough, so no half-written copy stays behind.
        let size: usize = self.0.iter().map(|(k, v)| k.len() + v.len() * 6 + 8).sum();
        let mut out = Zeroizing::new(Vec::with_capacity(size + 2));
        serde_json::to_writer(&mut *out, &plain).expect("a map of strings serialises");
        out
    }

    pub(crate) fn from_bytes(bytes: &[u8]) -> Option<Self> {
        let map: BTreeMap<String, String> = serde_json::from_slice(bytes).ok()?;
        Some(Self(
            map.into_iter()
                .map(|(k, v)| (k, Zeroizing::new(v)))
                .collect(),
        ))
    }
}
