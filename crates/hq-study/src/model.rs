//! The study as written: JSON in, checked before anything is worked out from it.

use std::collections::{BTreeMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::StudyError;
use crate::formula;

pub const SCHEMA: &str = "hq.study.v1";

/// Most of each thing a study may hold, so that a study stays readable on a phone.
const MAX_MEASUREMENTS: usize = 200;
const MAX_ALTERNATIVES: usize = 6;
const MAX_ELEMENTS: usize = 80;
const MAX_ITEMS: usize = 20;
/// The largest length in millimetres (100 m), which is also the canvas's largest part.
pub(crate) const MAX_LENGTH: f64 = 100_000.0;
const MAX_PRICE: u64 = 1_000_000_000_000;

fn default_currency() -> String {
    "UGX".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Study {
    pub schema: String,
    pub title: String,
    /// The site or lab the study is about.
    pub site: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site_entity_id: Option<String>,
    #[serde(default = "default_currency")]
    pub currency: String,
    #[serde(default)]
    pub measurements: Vec<Measurement>,
    #[serde(default)]
    pub prices: Vec<Price>,
    pub alternatives: Vec<Alternative>,
    /// What happened to the study. Written by HQ, only ever added to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub log: Vec<Entry>,
}

/// Something read off the world. No `value` means nobody has measured it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Measurement {
    pub id: String,
    pub label: String,
    /// `mm` or `count`.
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub method: Option<String>,
    /// The day it was read, `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observed: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// Plus or minus, in the same unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uncertainty: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
    /// A picture in the vault that supports it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Why the value no longer counts. A withdrawn value is not used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withdrawn: Option<String>,
}

impl Measurement {
    /// The value to work with: none when unmeasured or withdrawn.
    pub fn current(&self) -> Option<f64> {
        if self.withdrawn.is_some() {
            return None;
        }
        self.value
    }

    pub fn state(&self) -> &'static str {
        match (&self.withdrawn, self.value) {
            (Some(_), _) => "withdrawn",
            (None, Some(_)) => "measured",
            (None, None) => "unknown",
        }
    }
}

/// What one unit of a material or of work costs. No `price` means nobody has quoted it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Price {
    pub id: String,
    pub label: String,
    /// What one price buys: `each`, `sheet`, `bag`, `m`, `m2`, `day`…
    pub unit: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<u64>,
    /// The day of the quote, `YYYY-MM-DD`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quoted: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Alternative {
    pub id: String,
    pub name: String,
    /// Numbers that are chosen, not measured: post spacing, rail count.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumptions: Vec<String>,
    #[serde(default)]
    pub elements: Vec<Element>,
}

/// A number, or a sum over measurements, chosen values and the element's own `w`, `d`, `h`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum Expr {
    Number(f64),
    Text(String),
}

impl Expr {
    pub fn text(&self) -> String {
        match self {
            Expr::Number(n) => formula::written(*n),
            Expr::Text(s) => s.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Element {
    /// Stays the same when the element is renamed.
    pub id: String,
    pub name: String,
    /// `box`, `fence` (a rectangle of posts and rails), `roof` (a sheet on four posts) or `none`
    /// (work or material with nothing to draw).
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entity_id: Option<String>,
    /// The corner nearest the plan's top left, `[x, y]` in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<[Expr; 2]>,
    /// `[width, depth, height]` in mm.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<[Expr; 3]>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Item>,
    /// What installing it is, as a task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// Elements whose tasks come first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
}

/// One thing to buy or one piece of work for an element.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Item {
    pub id: String,
    /// A price's id.
    pub price: String,
    pub qty: Expr,
    #[serde(default)]
    pub waste_pct: f64,
    #[serde(default)]
    pub labour: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Entry {
    Change {
        at: String,
        what: String,
    },
    /// Files were made from these revisions.
    Published {
        at: String,
        revisions: BTreeMap<String, String>,
        files: Vec<String>,
    },
    /// The owner chose. Kept as it was even when the numbers change later.
    Decision {
        at: String,
        alternative: String,
        revision: String,
        known_total: u64,
        missing: usize,
        note: String,
    },
    Task {
        at: String,
        alternative: String,
        revision: String,
        task_id: String,
    },
}

/// Ids name things in formulas, markup and model files.
fn valid_id(id: &str, dots: bool) -> bool {
    id.len() <= 48
        && id.chars().next().is_some_and(|c| c.is_ascii_lowercase())
        && id.chars().all(|c| {
            c.is_ascii_lowercase()
                || c.is_ascii_digit()
                || c == '_'
                || (c == '-' && !dots)
                || (c == '.' && dots)
        })
}

/// `YYYY-MM-DD`.
pub(crate) fn valid_date(date: &str) -> bool {
    let b = date.as_bytes();
    b.len() == 10
        && b.iter().enumerate().all(|(i, c)| match i {
            4 | 7 => *c == b'-',
            _ => c.is_ascii_digit(),
        })
        && (1..=12).contains(&date[5..7].parse::<u8>().unwrap_or(0))
        && (1..=31).contains(&date[8..10].parse::<u8>().unwrap_or(0))
}

fn unique<'a>(ids: impl Iterator<Item = &'a str>, what: &str) -> Result<(), StudyError> {
    let mut seen = HashSet::new();
    for id in ids {
        if !seen.insert(id) {
            return Err(StudyError::invalid(format!(
                "two {what} have the id `{id}`"
            )));
        }
    }
    Ok(())
}

impl Study {
    /// Reads and checks a study.
    pub fn read(json: &str) -> Result<Study, StudyError> {
        let study: Study =
            serde_json::from_str(json).map_err(|e| StudyError::Read(e.to_string()))?;
        study.check()?;
        Ok(study)
    }

    pub fn write(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn alternative(&self, id: &str) -> Result<&Alternative, StudyError> {
        self.alternatives
            .iter()
            .find(|a| a.id == id)
            .ok_or_else(|| {
                let ids: Vec<&str> = self.alternatives.iter().map(|a| a.id.as_str()).collect();
                StudyError::invalid(format!(
                    "there is no alternative `{id}`; there is {}",
                    ids.join(", ")
                ))
            })
    }

    pub fn measurement(&self, id: &str) -> Option<&Measurement> {
        self.measurements.iter().find(|m| m.id == id)
    }

    pub fn price(&self, id: &str) -> Option<&Price> {
        self.prices.iter().find(|p| p.id == id)
    }

    pub fn check(&self) -> Result<(), StudyError> {
        let bad = |m: String| Err(StudyError::Invalid(m));
        if self.schema != SCHEMA {
            return bad(format!("`schema` is `{}`; use {SCHEMA}", self.schema));
        }
        if self.title.trim().is_empty() || self.site.trim().is_empty() {
            return bad("`title` and `site` are required".into());
        }
        if self.measurements.len() > MAX_MEASUREMENTS || self.prices.len() > MAX_MEASUREMENTS {
            return bad(format!(
                "at most {MAX_MEASUREMENTS} measurements and prices"
            ));
        }
        if self.alternatives.is_empty() || self.alternatives.len() > MAX_ALTERNATIVES {
            return bad(format!("a study has 1 to {MAX_ALTERNATIVES} alternatives"));
        }
        unique(
            self.measurements.iter().map(|m| m.id.as_str()),
            "measurements",
        )?;
        unique(self.prices.iter().map(|p| p.id.as_str()), "prices")?;
        unique(
            self.alternatives.iter().map(|a| a.id.as_str()),
            "alternatives",
        )?;
        for m in &self.measurements {
            check_measurement(m)?;
        }
        for p in &self.prices {
            if !valid_id(&p.id, true) {
                return bad(format!("price id `{}`: use a-z, 0-9, _ and .", p.id));
            }
            if p.unit.trim().is_empty() {
                return bad(format!("price `{}` needs a unit", p.id));
            }
            if p.price.is_some_and(|v| v > MAX_PRICE) {
                return bad(format!("price `{}` is too large", p.id));
            }
            if p.price.is_some() && !p.quoted.as_deref().is_some_and(valid_date) {
                return bad(format!(
                    "price `{}` needs `quoted`, the day of the quote (YYYY-MM-DD)",
                    p.id
                ));
            }
        }
        for a in &self.alternatives {
            self.check_alternative(a)?;
        }
        Ok(())
    }

    fn check_alternative(&self, a: &Alternative) -> Result<(), StudyError> {
        let bad = |m: String| Err(StudyError::Invalid(format!("alternative `{}`: {m}", a.id)));
        if !valid_id(&a.id, false) {
            return bad("use a-z, 0-9, _ and - in its id".into());
        }
        if a.elements.len() > MAX_ELEMENTS {
            return bad(format!("at most {MAX_ELEMENTS} elements"));
        }
        unique(a.elements.iter().map(|e| e.id.as_str()), "elements")?;
        for (name, value) in &a.values {
            if !valid_id(name, true) || matches!(name.as_str(), "w" | "d" | "h") {
                return bad(format!("`{name}` cannot name a value"));
            }
            // A chosen number must never stand in for one nobody has measured.
            if self.measurement(name).is_some() {
                return bad(format!(
                    "`{name}` is a measurement; a value cannot replace it"
                ));
            }
            if !value.is_finite() || value.abs() > MAX_LENGTH {
                return bad(format!("`{name}` is out of range"));
            }
        }
        let known = |name: &str| a.values.contains_key(name) || self.measurement(name).is_some();
        for el in &a.elements {
            // `-` only: ids become model node names, and a fence's nodes add their own suffix.
            if !valid_id(&el.id, false) || el.id == "ground" {
                return bad(format!("element id `{}`: use a-z, 0-9, _ and -", el.id));
            }
            if !matches!(el.kind.as_str(), "box" | "fence" | "roof" | "none") {
                return bad(format!(
                    "`{}` is a `{}`; use box, fence, roof or none",
                    el.id, el.kind
                ));
            }
            if el.kind == "none" && (el.at.is_some() || el.size.is_some()) {
                return bad(format!(
                    "`{}` is not drawn, so give no `at` or `size`",
                    el.id
                ));
            }
            if el.kind != "none" && (el.at.is_none() || el.size.is_none()) {
                return bad(format!("`{}` needs `at` and `size`", el.id));
            }
            if el.items.len() > MAX_ITEMS {
                return bad(format!("`{}` has more than {MAX_ITEMS} items", el.id));
            }
            unique(el.items.iter().map(|i| i.id.as_str()), "items")?;
            for other in &el.after {
                if other == &el.id || !a.elements.iter().any(|e| &e.id == other) {
                    return bad(format!(
                        "`{}` is after `{other}`, which is not there",
                        el.id
                    ));
                }
            }
            for expr in el.at.iter().flatten().chain(el.size.iter().flatten()) {
                for name in formula::names(&expr.text())? {
                    if !known(&name) {
                        return bad(format!("`{}` uses `{name}`, which is not there", el.id));
                    }
                }
            }
            for item in &el.items {
                if !valid_id(&item.id, false) {
                    return bad(format!("item id `{}`: use a-z, 0-9, _ and -", item.id));
                }
                if self.price(&item.price).is_none() {
                    return bad(format!(
                        "`{}.{}` names the price `{}`, which is not there (add it without a \
                         `price` if nobody has quoted it)",
                        el.id, item.id, item.price
                    ));
                }
                if !(0.0..=100.0).contains(&item.waste_pct) {
                    return bad(format!("`{}.{}`: waste_pct is 0 to 100", el.id, item.id));
                }
                for name in formula::names(&item.qty.text())? {
                    let size = matches!(name.as_str(), "w" | "d" | "h") && el.size.is_some();
                    if !size && !known(&name) {
                        return bad(format!(
                            "`{}.{}` uses `{name}`, which is not there",
                            el.id, item.id
                        ));
                    }
                }
            }
        }
        in_order(a)?;
        Ok(())
    }
}

fn check_measurement(m: &Measurement) -> Result<(), StudyError> {
    let bad = |what: &str| {
        Err(StudyError::invalid(format!(
            "measurement `{}`: {what}",
            m.id
        )))
    };
    if !valid_id(&m.id, true) || matches!(m.id.as_str(), "w" | "d" | "h") {
        return bad("use a-z, 0-9, _ and . in its id");
    }
    if !matches!(m.unit.as_str(), "mm" | "count") {
        return bad("`unit` is mm or count; convert other units first");
    }
    if m.value
        .is_some_and(|v| !v.is_finite() || !(0.0..=MAX_LENGTH).contains(&v))
    {
        return bad("the value is out of range (0 to 100000)");
    }
    if m.uncertainty.is_some_and(|v| !v.is_finite() || v < 0.0) {
        return bad("`uncertainty` is zero or more");
    }
    if m.observed.as_deref().is_some_and(|d| !valid_date(d)) {
        return bad("`observed` is YYYY-MM-DD");
    }
    Ok(())
}

/// The elements with every one after those it waits for, or an error naming a circle.
pub(crate) fn in_order(a: &Alternative) -> Result<Vec<&Element>, StudyError> {
    let mut done: Vec<&Element> = Vec::new();
    while done.len() < a.elements.len() {
        let next = a.elements.iter().find(|e| {
            !done.iter().any(|d| d.id == e.id)
                && e.after.iter().all(|w| done.iter().any(|d| &d.id == w))
        });
        match next {
            Some(e) => done.push(e),
            None => {
                return Err(StudyError::invalid(format!(
                    "alternative `{}`: `after` goes round in a circle",
                    a.id
                )));
            }
        }
    }
    Ok(done)
}
