//! Quantities and costs from the explicit geometry of one alternative.
//!
//! A line with an unknown quantity or no quoted price has no cost. It is left out of the known
//! total and listed, so the total is never mistaken for the whole.

use std::collections::{BTreeMap, BTreeSet};

use sha2::{Digest, Sha256};

use crate::StudyError;
use crate::formula::{self, Value};
use crate::model::{Alternative, Element, MAX_LENGTH, Study};

/// Units that can be bought in parts. Anything else is rounded up to a whole one.
const DIVISIBLE: &[&str] = &["m", "m2", "m3", "kg", "l", "day", "hour"];

/// A drawn element's place on the plan and its size, in mm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geometry {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub d: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub element: String,
    pub item: String,
    pub price_id: String,
    pub label: String,
    pub unit: String,
    /// The quantity the geometry asks for.
    pub net: Option<f64>,
    pub waste_pct: f64,
    /// What has to be bought: net plus waste, whole where the unit cannot be split.
    pub buy: Option<f64>,
    pub unit_price: Option<u64>,
    pub quoted: Option<String>,
    pub source: Option<String>,
    pub cost: Option<u64>,
    pub labour: bool,
    /// Why there is no cost.
    pub unknown: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unpriced {
    pub element: String,
    pub item: String,
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Totals {
    pub materials: u64,
    pub labour: u64,
    pub missing: Vec<Unpriced>,
}

impl Totals {
    pub fn known(&self) -> u64 {
        self.materials.saturating_add(self.labour)
    }

    pub fn complete(&self) -> bool {
        self.missing.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Computed {
    pub alternative: String,
    pub name: String,
    /// Changes when anything this alternative is worked out from changes, and only then.
    pub revision: String,
    /// Geometry by element id; `None` when a measurement it needs is missing.
    pub geometry: BTreeMap<String, Option<Geometry>>,
    pub lines: Vec<Line>,
    pub totals: Totals,
    /// Measurements this alternative needs and does not have.
    pub unmeasured: BTreeSet<String>,
}

/// What a name means inside one element of one alternative.
pub(crate) fn lookup<'a>(
    study: &'a Study,
    alt: &'a Alternative,
    size: Option<&'a [Value; 3]>,
) -> impl Fn(&str) -> Value + 'a {
    move |name| {
        if let (Some(size), Some(axis)) = (size, ["w", "d", "h"].iter().position(|a| *a == name)) {
            return size[axis].clone();
        }
        if let Some(v) = alt.values.get(name) {
            return Value::Known(*v);
        }
        match study.measurement(name).and_then(|m| m.current()) {
            Some(v) => Value::Known(v),
            None => Value::Missing(BTreeSet::from([name.to_string()])),
        }
    }
}

pub(crate) fn size_of(
    study: &Study,
    alt: &Alternative,
    el: &Element,
) -> Result<Option<[Value; 3]>, StudyError> {
    let Some(size) = &el.size else {
        return Ok(None);
    };
    let one = |i: usize| formula::eval(&size[i].text(), lookup(study, alt, None));
    let out = [one(0)?, one(1)?, one(2)?];
    for v in &out {
        if let Value::Known(v) = v
            && !(0.0 < *v && *v <= MAX_LENGTH)
        {
            return Err(StudyError::invalid(format!(
                "`{}` in `{}` has a size of {} mm: sizes are more than 0 and at most 100000",
                el.id,
                alt.id,
                formula::written(*v)
            )));
        }
    }
    Ok(Some(out))
}

fn why(study: &Study, missing: &BTreeSet<String>) -> String {
    let parts: Vec<String> = missing
        .iter()
        .map(|id| match study.measurement(id) {
            Some(m) if m.withdrawn.is_some() => format!("{} was withdrawn", m.label),
            Some(m) => format!("{} is not measured", m.label),
            None => format!("{id} is missing"),
        })
        .collect();
    parts.join(", ")
}

/// Works out one alternative.
pub fn compute(study: &Study, id: &str) -> Result<Computed, StudyError> {
    let alt = study.alternative(id)?;
    let mut out = Computed {
        alternative: alt.id.clone(),
        name: alt.name.clone(),
        revision: revision(study, alt)?,
        geometry: BTreeMap::new(),
        lines: Vec::new(),
        totals: Totals::default(),
        unmeasured: BTreeSet::new(),
    };
    for el in &alt.elements {
        let size = size_of(study, alt, el)?;
        if let (Some(at), Some(size)) = (&el.at, &size) {
            let x = formula::eval(&at[0].text(), lookup(study, alt, None))?;
            let y = formula::eval(&at[1].text(), lookup(study, alt, None))?;
            let all = [&x, &y, &size[0], &size[1], &size[2]];
            let mut known = Vec::new();
            for v in all {
                match v {
                    Value::Known(v) => known.push(*v),
                    Value::Missing(names) => out.unmeasured.extend(names.iter().cloned()),
                }
            }
            let geometry = match known[..] {
                [x, y, w, d, h] if x.abs() <= MAX_LENGTH && y.abs() <= MAX_LENGTH => {
                    Some(Geometry { x, y, w, d, h })
                }
                [_, _, _, _, _] => {
                    return Err(StudyError::invalid(format!(
                        "`{}` in `{}` is placed more than 100 m away",
                        el.id, alt.id
                    )));
                }
                _ => None,
            };
            out.geometry.insert(el.id.clone(), geometry);
        }
        for item in &el.items {
            let Some(price) = study.price(&item.price) else {
                continue;
            };
            let qty = formula::eval(&item.qty.text(), lookup(study, alt, size.as_ref()))?;
            let mut line = Line {
                element: el.id.clone(),
                item: item.id.clone(),
                price_id: price.id.clone(),
                label: price.label.clone(),
                unit: price.unit.clone(),
                net: None,
                waste_pct: item.waste_pct,
                buy: None,
                unit_price: price.price,
                quoted: price.quoted.clone(),
                source: price.source.clone(),
                cost: None,
                labour: item.labour,
                unknown: None,
            };
            match qty {
                Value::Missing(names) => {
                    line.unknown = Some(why(study, &names));
                    out.unmeasured.extend(names);
                }
                Value::Known(net) => {
                    if !(0.0..=1e9).contains(&net) {
                        return Err(StudyError::invalid(format!(
                            "`{}.{}` works out to a quantity of {}",
                            el.id,
                            item.id,
                            formula::written(net)
                        )));
                    }
                    let with_waste = net * (1.0 + item.waste_pct / 100.0);
                    let buy = if DIVISIBLE.contains(&price.unit.as_str()) {
                        (with_waste * 1000.0).round() / 1000.0
                    } else {
                        (with_waste - 1e-9).ceil().max(0.0)
                    };
                    line.net = Some(net);
                    line.buy = Some(buy);
                    match price.price {
                        Some(each) => {
                            line.cost = Some((buy * each as f64 - 1e-6).ceil().max(0.0) as u64);
                        }
                        None => line.unknown = Some(format!("no price for {}", price.label)),
                    }
                }
            }
            match line.cost {
                Some(cost) if line.labour => {
                    out.totals.labour = out.totals.labour.saturating_add(cost)
                }
                Some(cost) => out.totals.materials = out.totals.materials.saturating_add(cost),
                None => out.totals.missing.push(Unpriced {
                    element: el.id.clone(),
                    item: item.id.clone(),
                    why: line.unknown.clone().unwrap_or_default(),
                }),
            }
            out.lines.push(line);
        }
    }
    Ok(out)
}

pub fn compute_all(study: &Study) -> Result<Vec<Computed>, StudyError> {
    study
        .alternatives
        .iter()
        .map(|a| compute(study, &a.id))
        .collect()
}

/// JSON with every object's keys in order, whatever order they were held in.
fn canonical(value: &serde_json::Value, out: &mut String) {
    match value {
        serde_json::Value::Object(map) => {
            let sorted: BTreeMap<&String, &serde_json::Value> = map.iter().collect();
            out.push('{');
            for (k, v) in sorted {
                out.push_str(k);
                out.push(':');
                canonical(v, out);
                out.push(',');
            }
            out.push('}');
        }
        serde_json::Value::Array(items) => {
            out.push('[');
            for v in items {
                canonical(v, out);
                out.push(',');
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

fn digest(value: &serde_json::Value) -> String {
    let mut text = String::new();
    canonical(value, &mut text);
    let hash = Sha256::digest(text.as_bytes());
    hash.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

/// The names every sum of an alternative uses.
fn used(alt: &Alternative) -> Result<BTreeSet<String>, StudyError> {
    let mut out = BTreeSet::new();
    for el in &alt.elements {
        let exprs = el.at.iter().flatten().chain(el.size.iter().flatten());
        for expr in exprs.chain(el.items.iter().map(|i| &i.qty)) {
            out.extend(formula::names(&expr.text())?);
        }
    }
    Ok(out)
}

/// A digest of the alternative, the measurements its sums read and the prices its items name.
fn revision(study: &Study, alt: &Alternative) -> Result<String, StudyError> {
    let names = used(alt)?;
    let measurements: Vec<_> = study
        .measurements
        .iter()
        .filter(|m| names.contains(&m.id))
        .collect();
    let prices: Vec<_> = study
        .prices
        .iter()
        .filter(|p| {
            alt.elements
                .iter()
                .any(|e| e.items.iter().any(|i| i.price == p.id))
        })
        .collect();
    // A new name is the same numbers, so names are left out.
    let mut alternative = serde_json::json!(alt);
    let unname = |v: &mut serde_json::Value| {
        if let Some(map) = v.as_object_mut() {
            map.remove("name");
        }
    };
    unname(&mut alternative);
    if let Some(elements) = alternative
        .get_mut("elements")
        .and_then(|e| e.as_array_mut())
    {
        elements.iter_mut().for_each(unname);
    }
    Ok(digest(&serde_json::json!({
        "currency": study.currency,
        "alternative": alternative,
        "measurements": measurements,
        "prices": prices,
    })))
}

/// One revision for the whole study.
pub fn study_revision(all: &[Computed]) -> String {
    let revisions: Vec<&str> = all.iter().map(|c| c.revision.as_str()).collect();
    digest(&serde_json::json!(revisions))
}
