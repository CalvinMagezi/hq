//! Reads a pack directory and checks the manifest. Collects every problem it can find.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Serialize;

use crate::catalogue::{BaseEntry, catalogue, placeholders};
use crate::contrast::{ResolvedTokens, contrast, parse_hex, stock};
use crate::manifest::{FirstRunStep, Manifest, Mode, StringOverride};
use crate::policy::{DEFAULT_KEYS, is_denied_default};
use crate::text::text_problem;
use crate::yamlscan::{self, Scan};
use crate::{MAX_MANIFEST_BYTES, SCHEMA};

const MAX_TEXT_CHARS: usize = 500;
const MAX_APP_NAME_CHARS: usize = 40;
const MAX_LIST: usize = 100;
const PLURAL_FORMS: &[&str] = &["zero", "one", "two", "few", "many", "other"];

/// Everything wrong with a pack. Values taken from the pack are cut short so a message stays small.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum Problem {
    #[error("the pack path is not a directory")]
    NotADirectory,
    #[error("{0} is a symbolic link")]
    Symlink(String),
    #[error("{0} does not belong in a pack: the directory holds only pack.yaml")]
    ExtraEntry(String),
    #[error("pack.yaml is missing")]
    MissingManifest,
    #[error("pack.yaml is {0} bytes, over the 256 KiB limit")]
    TooLarge(u64),
    #[error("{0} is writable by its group or by everyone")]
    GroupOrWorldWritable(String),
    #[error("{0} belongs to another user")]
    WrongOwner(String),
    #[error("pack.yaml has more than one hard link")]
    HardLinked,
    #[error("pack.yaml is not valid UTF-8")]
    NotUtf8,
    #[error("pack.yaml could not be read: {0}")]
    Io(String),
    #[error("pack.yaml is not valid: {0}")]
    Yaml(String),
    #[error("pack.yaml uses a YAML tag, which is not allowed")]
    YamlTag,
    #[error("pack.yaml is too deeply nested")]
    TooComplex,
    #[error("schema {0} is not supported (this build reads schema 1)")]
    Schema(u32),
    #[error("name must be 1 to 40 characters of a-z, 0-9 and -")]
    BadName,
    #[error("version must be 1 to 20 characters of letters, digits, . + and -")]
    BadVersion,
    #[error("{field}: {reason}")]
    BadText { field: String, reason: &'static str },
    #[error("brand.tokens.{token}: {value:?} is not a #RRGGBB color")]
    BadColor { token: &'static str, value: String },
    #[error("{fg} on {bg} has contrast {ratio}, below the minimum")]
    LowContrast {
        fg: &'static str,
        bg: &'static str,
        ratio: String,
    },
    #[error("strings.{0}: no such sentence in the catalogue")]
    UnknownString(String),
    #[error("strings.{0}: the catalogue has a different shape (sentence or plural)")]
    ShapeMismatch(String),
    #[error("strings.{key}: placeholders {found:?} do not match {expected:?}")]
    PlaceholderMismatch {
        key: String,
        expected: Vec<String>,
        found: Vec<String>,
    },
    #[error("defaults.{0}: a pack may never set this key")]
    ForbiddenDefault(String),
    #[error("defaults.{0}: not a key a pack may set")]
    UnknownDefault(String),
    #[error("defaults.{0}: the value must be a plain true/false, number or short text")]
    BadDefaultValue(String),
    #[error("first_run: unknown step {0:?}")]
    UnknownFirstRun(String),
    #[error("first_run: step {0:?} is listed twice")]
    DuplicateFirstRun(String),
}

/// A checked pack.
#[derive(Debug, Clone)]
pub struct Pack {
    pub name: String,
    pub version: String,
    pub keep_categories: Option<Vec<String>>,
    pub keep_builtin_skills: Option<Vec<String>>,
    /// A nested object built from the dotted keys, scalars only.
    pub defaults: serde_json::Value,
    pub view: PackView,
}

impl Pack {
    pub fn keeps_category(&self, category: &str) -> bool {
        self.keep_categories
            .as_ref()
            .is_none_or(|k| k.iter().any(|c| c == category))
    }

    pub fn keeps_builtin_skill(&self, name: &str) -> bool {
        self.keep_builtin_skills
            .as_ref()
            .is_none_or(|k| k.iter().any(|c| c == name))
    }
}

/// Everything the apps see. Nothing about tools, skills or defaults.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PackView {
    pub name: String,
    pub version: String,
    pub app_name: Option<String>,
    pub mode: Mode,
    /// Every token, resolved against the stock values of `mode`, as `#RRGGBB`.
    pub tokens: BTreeMap<&'static str, String>,
    pub strings: BTreeMap<String, ViewString>,
    pub first_run: Option<Vec<FirstRunStep>>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ViewString {
    #[serde(flatten)]
    pub text: ViewText,
    /// The catalogue's placeholder order, which the call sites pass their values in.
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(untagged)]
pub enum ViewText {
    Sentence { text: String },
    Plural { forms: BTreeMap<String, String> },
}

pub(crate) fn cut(s: &str, max: usize) -> String {
    let mut out: String = s.chars().take(max).collect();
    if s.chars().count() > max {
        out.push('…');
    }
    out
}

/// Check a pack directory: the directory and its one file first, then the manifest.
pub fn load_dir(dir: &Path) -> Result<Pack, Vec<Problem>> {
    let bytes = crate::dir::read_pack(dir)?;
    validate_bytes(&bytes)
}

/// Check manifest bytes (size, UTF-8, then everything `validate_text` checks).
pub fn validate_bytes(bytes: &[u8]) -> Result<Pack, Vec<Problem>> {
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(vec![Problem::TooLarge(bytes.len() as u64)]);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| vec![Problem::NotUtf8])?;
    validate_text(text)
}

fn has_tag(v: &serde_yaml::Value) -> bool {
    use serde_yaml::Value;
    match v {
        Value::Tagged(_) => true,
        Value::Sequence(s) => s.iter().any(has_tag),
        Value::Mapping(m) => m.iter().any(|(k, v)| has_tag(k) || has_tag(v)),
        _ => false,
    }
}

/// Check manifest text. Never panics; returns every problem found after the text parses.
pub fn validate_text(text: &str) -> Result<Pack, Vec<Problem>> {
    if text.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(vec![Problem::TooLarge(text.len() as u64)]);
    }
    // Before serde_yaml sees the text: its cost grows with the square of the depth.
    match yamlscan::scan(text) {
        Scan::Clean => {}
        Scan::Tag => return Err(vec![Problem::YamlTag]),
        Scan::TooDeep => return Err(vec![Problem::TooComplex]),
    }
    let value: serde_yaml::Value =
        serde_yaml::from_str(text).map_err(|e| vec![Problem::Yaml(cut(&e.to_string(), 300))])?;
    if has_tag(&value) {
        return Err(vec![Problem::YamlTag]);
    }
    if let Some(schema) = value.get("schema").and_then(serde_yaml::Value::as_i64)
        && schema != i64::from(SCHEMA)
    {
        return Err(vec![Problem::Schema(
            u32::try_from(schema).unwrap_or(u32::MAX),
        )]);
    }
    let manifest: Manifest =
        serde_yaml::from_value(value).map_err(|e| vec![Problem::Yaml(cut(&e.to_string(), 300))])?;
    check(manifest)
}

fn name_ok(s: &str, max: usize, extra: &[u8]) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || extra.contains(&b))
}

fn check(m: Manifest) -> Result<Pack, Vec<Problem>> {
    let mut problems = Vec::new();

    if !name_ok(&m.name, 40, b"-") {
        problems.push(Problem::BadName);
    }
    let version_ok = !m.version.is_empty()
        && m.version.len() <= 20
        && m.version
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b".+-".contains(&b));
    if !version_ok {
        problems.push(Problem::BadVersion);
    }

    if let Some(app) = &m.brand.app_name
        && let Some(reason) = text_problem(app, MAX_APP_NAME_CHARS, "is over 40 characters")
    {
        problems.push(Problem::BadText {
            field: "brand.app_name".into(),
            reason,
        });
    }

    let tokens = resolve_tokens(&m, &mut problems);
    let strings = check_strings(&m, &mut problems);
    let keep_categories = check_list(
        &m.tools.as_ref().map(|t| &t.categories),
        "tools.categories",
        &mut problems,
    );
    let keep_builtin_skills = check_list(
        &m.skills.as_ref().map(|s| &s.builtin),
        "skills.builtin",
        &mut problems,
    );
    let defaults = check_defaults(&m, &mut problems);
    let first_run = check_first_run(&m, &mut problems);

    if !problems.is_empty() {
        return Err(problems);
    }
    let view = PackView {
        name: m.name.clone(),
        version: m.version.clone(),
        app_name: m.brand.app_name.clone(),
        mode: m.brand.mode,
        tokens: tokens
            .iter()
            .map(|(k, c)| (*k, format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])))
            .collect(),
        strings,
        first_run,
    };
    Ok(Pack {
        name: m.name,
        version: m.version,
        keep_categories,
        keep_builtin_skills,
        defaults,
        view,
    })
}

fn resolve_tokens(m: &Manifest, problems: &mut Vec<Problem>) -> ResolvedTokens {
    let mut resolved = stock(m.brand.mode);
    let mut bad: Vec<&'static str> = Vec::new();
    for (name, value) in m.brand.tokens.entries() {
        let Some(value) = value else { continue };
        match parse_hex(value) {
            Some(rgb) => {
                resolved.insert(name, rgb);
            }
            None => {
                bad.push(name);
                problems.push(Problem::BadColor {
                    token: name,
                    value: cut(value, 40),
                });
            }
        }
    }
    let pairs: [(&'static str, &'static str, f64); 11] = [
        ("ink", "surface_000", 4.5),
        ("ink", "surface_100", 4.5),
        ("ink", "surface_200", 4.5),
        ("ink_muted", "surface_000", 4.5),
        ("ink_muted", "surface_100", 4.5),
        ("on_accent", "accent", 4.5),
        ("on_danger", "danger", 4.5),
        ("line", "surface_000", 3.0),
        ("link", "surface_000", 3.0),
        ("danger", "surface_000", 3.0),
        ("warn", "surface_000", 3.0),
    ];
    for (fg, bg, min) in pairs {
        if bad.contains(&fg) || bad.contains(&bg) {
            continue;
        }
        let ratio = contrast(resolved[fg], resolved[bg]);
        if ratio < min {
            problems.push(Problem::LowContrast {
                fg,
                bg,
                ratio: format!("{ratio:.2}"),
            });
        }
    }
    resolved
}

fn check_strings(m: &Manifest, problems: &mut Vec<Problem>) -> BTreeMap<String, ViewString> {
    let mut out = BTreeMap::new();
    for (key, over) in &m.strings {
        let Some(base) = catalogue().get(key) else {
            problems.push(Problem::UnknownString(cut(key, 60)));
            continue;
        };
        let args = base.args().to_vec();
        let mismatch = |found: Vec<String>, expected: Vec<String>| Problem::PlaceholderMismatch {
            key: key.clone(),
            expected,
            found,
        };
        let same_set =
            |a: &[String], b: &[String]| a.len() == b.len() && a.iter().all(|x| b.contains(x));
        match (over, base) {
            (StringOverride::Sentence(text), BaseEntry::Sentence { args: expected }) => {
                if let Some(reason) = text_problem(text, MAX_TEXT_CHARS, "is over 500 characters") {
                    problems.push(Problem::BadText {
                        field: format!("strings.{key}"),
                        reason,
                    });
                    continue;
                }
                let found = placeholders(text);
                if !same_set(&found, expected) {
                    problems.push(mismatch(found, expected.clone()));
                    continue;
                }
                out.insert(
                    key.clone(),
                    ViewString {
                        text: ViewText::Sentence { text: text.clone() },
                        args,
                    },
                );
            }
            (
                StringOverride::Plural(forms),
                BaseEntry::Plural {
                    forms: base_forms,
                    args: all,
                    form_args,
                },
            ) => {
                let mut ok = true;
                if !forms.contains_key("other") {
                    problems.push(Problem::BadText {
                        field: format!("strings.{key}"),
                        reason: "needs an other form",
                    });
                    ok = false;
                }
                for (form, text) in forms {
                    let field = format!("strings.{key}.{}", cut(form, 40));
                    if !PLURAL_FORMS.contains(&form.as_str()) {
                        problems.push(Problem::BadText {
                            field,
                            reason: "is not a plural form",
                        });
                        ok = false;
                        continue;
                    }
                    if let Some(reason) =
                        text_problem(text, MAX_TEXT_CHARS, "is over 500 characters")
                    {
                        problems.push(Problem::BadText { field, reason });
                        ok = false;
                        continue;
                    }
                    let found = placeholders(text);
                    // `other` carries every placeholder; a form like `one` may leave the count out.
                    let expected = if form == "other" {
                        base_forms
                            .iter()
                            .position(|f| f == "other")
                            .map(|i| form_args[i].clone())
                    } else {
                        None
                    };
                    let bad = match &expected {
                        Some(e) => !same_set(&found, e),
                        None => !found.iter().all(|n| all.contains(n)),
                    };
                    if bad {
                        problems.push(mismatch(found, expected.unwrap_or_else(|| all.clone())));
                        ok = false;
                    }
                }
                if ok {
                    out.insert(
                        key.clone(),
                        ViewString {
                            text: ViewText::Plural {
                                forms: forms.clone(),
                            },
                            args,
                        },
                    );
                }
            }
            _ => problems.push(Problem::ShapeMismatch(cut(key, 60))),
        }
    }
    out
}

/// Syntax only: whether a tool category or skill exists is for the loader, which can see the registry.
fn check_list(
    list: &Option<&Vec<String>>,
    field: &str,
    problems: &mut Vec<Problem>,
) -> Option<Vec<String>> {
    let list = (*list)?;
    let before = problems.len();
    if list.is_empty() {
        problems.push(Problem::BadText {
            field: field.into(),
            reason: "is empty",
        });
    }
    if list.len() > MAX_LIST {
        problems.push(Problem::BadText {
            field: field.into(),
            reason: "has over 100 entries",
        });
    }
    for (i, item) in list.iter().enumerate().take(MAX_LIST) {
        if !name_ok(item, 64, b"-_") {
            problems.push(Problem::BadText {
                field: format!("{field}[{i}]"),
                reason: "is not a plain name (a-z, 0-9, - and _)",
            });
        } else if list[..i].contains(item) {
            problems.push(Problem::BadText {
                field: format!("{field}[{i}]"),
                reason: "is listed twice",
            });
        }
    }
    (problems.len() == before).then(|| list.clone())
}

fn check_defaults(m: &Manifest, problems: &mut Vec<Problem>) -> serde_json::Value {
    use serde_json::{Map, Number, Value};
    let mut root = Map::new();
    for (key, value) in &m.defaults {
        let shown = cut(key, 60);
        if is_denied_default(key) {
            problems.push(Problem::ForbiddenDefault(shown));
            continue;
        }
        if !DEFAULT_KEYS.contains(&key.as_str()) {
            problems.push(Problem::UnknownDefault(shown));
            continue;
        }
        let json = match value {
            serde_yaml::Value::Bool(b) => Some(Value::Bool(*b)),
            serde_yaml::Value::Number(n) => n
                .as_i64()
                .map(Number::from)
                .or_else(|| n.as_u64().map(Number::from))
                .or_else(|| n.as_f64().and_then(Number::from_f64))
                .map(Value::Number),
            serde_yaml::Value::String(s)
                if s.chars().count() <= 200 && !s.chars().any(char::is_control) =>
            {
                Some(Value::String(s.clone()))
            }
            _ => None,
        };
        let Some(json) = json else {
            problems.push(Problem::BadDefaultValue(shown));
            continue;
        };
        // Allowlisted keys never nest inside one another, so a plain walk is enough.
        let mut cur = &mut root;
        let mut parts = key.split('.').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_none() {
                cur.insert(part.to_string(), json.clone());
            } else {
                let next = cur
                    .entry(part.to_string())
                    .or_insert_with(|| Value::Object(Map::new()));
                match next {
                    Value::Object(o) => cur = o,
                    _ => break,
                }
            }
        }
    }
    Value::Object(root)
}

fn check_first_run(m: &Manifest, problems: &mut Vec<Problem>) -> Option<Vec<FirstRunStep>> {
    let ids = m.first_run.as_ref()?;
    let before = problems.len();
    if ids.is_empty() {
        problems.push(Problem::BadText {
            field: "first_run".into(),
            reason: "is empty",
        });
    }
    let mut steps = Vec::new();
    for id in ids.iter().take(MAX_LIST) {
        match FirstRunStep::parse(id) {
            None => problems.push(Problem::UnknownFirstRun(cut(id, 40))),
            Some(s) if steps.contains(&s) => problems.push(Problem::DuplicateFirstRun(cut(id, 40))),
            Some(s) => steps.push(s),
        }
    }
    if ids.len() > MAX_LIST {
        problems.push(Problem::BadText {
            field: "first_run".into(),
            reason: "has over 100 entries",
        });
    }
    (problems.len() == before).then_some(steps)
}
