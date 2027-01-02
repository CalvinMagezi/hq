//! Changes to a study. Each is logged with what it replaced, and a change that would leave the
//! study unreadable changes nothing.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::StudyError;
use crate::calc::{compute, compute_all};
use crate::formula::written;
use crate::model::{Element, Entry, Measurement, Price, Study};

#[derive(Debug, Clone, Deserialize, PartialEq)]
#[serde(tag = "op", rename_all = "lowercase", deny_unknown_fields)]
pub enum Change {
    /// A new reading. It replaces the whole of the old one, how it was read included.
    Measure {
        id: String,
        value: Option<f64>,
        label: Option<String>,
        unit: Option<String>,
        method: Option<String>,
        observed: Option<String>,
        by: Option<String>,
        uncertainty: Option<f64>,
        #[serde(default)]
        evidence: Vec<String>,
        image: Option<String>,
    },
    Withdraw {
        id: String,
        reason: String,
    },
    /// A quote. With no `price` the price is unknown again.
    Price {
        id: String,
        price: Option<u64>,
        quoted: Option<String>,
        source: Option<String>,
        label: Option<String>,
        unit: Option<String>,
    },
    Value {
        alternative: String,
        name: String,
        value: Option<f64>,
    },
    Element {
        alternative: String,
        element: Box<Element>,
    },
    Remove {
        alternative: String,
        id: String,
    },
    Rename {
        alternative: String,
        id: String,
        name: String,
    },
}

fn shown(value: Option<f64>) -> String {
    value.map_or_else(|| "unknown".into(), written)
}

fn apply_one(study: &mut Study, change: &Change) -> Result<String, StudyError> {
    let missing = |what: &str| StudyError::invalid(format!("there is no {what}"));
    match change {
        Change::Measure {
            id,
            value,
            label,
            unit,
            method,
            observed,
            by,
            uncertainty,
            evidence,
            image,
        } => {
            let old = study.measurement(id).cloned();
            let label = label
                .clone()
                .or_else(|| old.as_ref().map(|m| m.label.clone()));
            let unit = unit
                .clone()
                .or_else(|| old.as_ref().map(|m| m.unit.clone()));
            let (Some(label), Some(unit)) = (label, unit) else {
                return Err(StudyError::invalid(format!(
                    "`{id}` is new, so give its `label` and `unit`"
                )));
            };
            let new = Measurement {
                id: id.clone(),
                label,
                unit,
                value: *value,
                method: method.clone(),
                observed: observed.clone(),
                by: by.clone(),
                uncertainty: *uncertainty,
                evidence: evidence.clone(),
                image: image.clone(),
                withdrawn: None,
            };
            let before = old.as_ref().and_then(Measurement::current);
            match study.measurements.iter_mut().find(|m| &m.id == id) {
                Some(slot) => *slot = new,
                None => study.measurements.push(new),
            }
            Ok(format!("{id}: {} -> {}", shown(before), shown(*value)))
        }
        Change::Withdraw { id, reason } => {
            if reason.trim().is_empty() {
                return Err(StudyError::invalid("say why in `reason`"));
            }
            let m = study
                .measurements
                .iter_mut()
                .find(|m| &m.id == id)
                .ok_or_else(|| missing(&format!("measurement `{id}`")))?;
            let before = m.current();
            m.withdrawn = Some(reason.clone());
            Ok(format!("{id}: {} withdrawn ({reason})", shown(before)))
        }
        Change::Price {
            id,
            price,
            quoted,
            source,
            label,
            unit,
        } => {
            let old = study.price(id).cloned();
            let label = label
                .clone()
                .or_else(|| old.as_ref().map(|p| p.label.clone()));
            let unit = unit
                .clone()
                .or_else(|| old.as_ref().map(|p| p.unit.clone()));
            let (Some(label), Some(unit)) = (label, unit) else {
                return Err(StudyError::invalid(format!(
                    "`{id}` is new, so give its `label` and `unit`"
                )));
            };
            let new = Price {
                id: id.clone(),
                label,
                unit,
                price: *price,
                quoted: quoted.clone(),
                source: source.clone(),
            };
            let money = |v: Option<u64>| v.map_or_else(|| "unknown".into(), |v| v.to_string());
            let before = old.as_ref().and_then(|p| p.price);
            match study.prices.iter_mut().find(|p| &p.id == id) {
                Some(slot) => *slot = new,
                None => study.prices.push(new),
            }
            Ok(format!(
                "price {id}: {} -> {}",
                money(before),
                money(*price)
            ))
        }
        Change::Value {
            alternative,
            name,
            value,
        } => {
            let alt = study
                .alternatives
                .iter_mut()
                .find(|a| &a.id == alternative)
                .ok_or_else(|| missing(&format!("alternative `{alternative}`")))?;
            let before = match value {
                Some(v) => alt.values.insert(name.clone(), *v),
                None => alt.values.remove(name),
            };
            Ok(format!(
                "{alternative} {name}: {} -> {}",
                shown(before),
                shown(*value)
            ))
        }
        Change::Element {
            alternative,
            element,
        } => {
            let alt = study
                .alternatives
                .iter_mut()
                .find(|a| &a.id == alternative)
                .ok_or_else(|| missing(&format!("alternative `{alternative}`")))?;
            let id = element.id.clone();
            let how = match alt.elements.iter_mut().find(|e| e.id == id) {
                Some(slot) => {
                    *slot = (**element).clone();
                    "changed"
                }
                None => {
                    alt.elements.push((**element).clone());
                    "added"
                }
            };
            Ok(format!("{alternative}: element {id} {how}"))
        }
        Change::Remove { alternative, id } => {
            let alt = study
                .alternatives
                .iter_mut()
                .find(|a| &a.id == alternative)
                .ok_or_else(|| missing(&format!("alternative `{alternative}`")))?;
            let before = alt.elements.len();
            alt.elements.retain(|e| &e.id != id);
            if alt.elements.len() == before {
                return Err(missing(&format!("element `{id}` in `{alternative}`")));
            }
            Ok(format!("{alternative}: element {id} removed"))
        }
        Change::Rename {
            alternative,
            id,
            name,
        } => {
            let el = study
                .alternatives
                .iter_mut()
                .find(|a| &a.id == alternative)
                .and_then(|a| a.elements.iter_mut().find(|e| &e.id == id))
                .ok_or_else(|| missing(&format!("element `{id}` in `{alternative}`")))?;
            let before = std::mem::replace(&mut el.name, name.clone());
            Ok(format!("{alternative} {id}: {before} renamed {name}"))
        }
    }
}

/// Applies every change or none, logging each. Returns the alternatives whose numbers changed.
pub fn apply(study: &mut Study, changes: &[Change], at: &str) -> Result<Vec<String>, StudyError> {
    let before = compute_all(study)?;
    let mut next = study.clone();
    for change in changes {
        let what = apply_one(&mut next, change)?;
        next.log.push(Entry::Change {
            at: at.to_string(),
            what,
        });
    }
    next.check()?;
    let changed = compute_all(&next)?
        .into_iter()
        .filter(|c| {
            before
                .iter()
                .any(|b| b.alternative == c.alternative && b.revision != c.revision)
        })
        .map(|c| c.alternative)
        .collect();
    *study = next;
    Ok(changed)
}

/// The owner's choice, kept with the numbers it was made on.
pub fn record_decision(
    study: &mut Study,
    alternative: &str,
    revision: &str,
    note: &str,
    at: &str,
) -> Result<(), StudyError> {
    let computed = current(study, alternative, revision)?;
    study.log.push(Entry::Decision {
        at: at.to_string(),
        alternative: alternative.to_string(),
        revision: revision.to_string(),
        known_total: computed.0,
        missing: computed.1,
        note: note.to_string(),
    });
    Ok(())
}

/// The known total and unknown lines of `alternative`, if `revision` is still its revision.
fn current(study: &Study, alternative: &str, revision: &str) -> Result<(u64, usize), StudyError> {
    let computed = compute(study, alternative)?;
    if computed.revision != revision {
        return Err(StudyError::invalid(format!(
            "`{alternative}` is at revision {}, not {revision}: the numbers changed. Look at it \
             again first.",
            computed.revision
        )));
    }
    Ok((computed.totals.known(), computed.totals.missing.len()))
}

/// Links the task that was made for one revision of one alternative.
pub fn record_task(
    study: &mut Study,
    alternative: &str,
    revision: &str,
    task_id: &str,
    at: &str,
) -> Result<(), StudyError> {
    current(study, alternative, revision)?;
    let had = study.log.iter().find_map(|e| match e {
        Entry::Task {
            alternative: a,
            revision: r,
            task_id,
            ..
        } if a == alternative && r == revision => Some(task_id.clone()),
        _ => None,
    });
    match had {
        Some(had) if had == task_id => Ok(()),
        Some(had) => Err(StudyError::invalid(format!(
            "`{alternative}` at {revision} already has the task {had}"
        ))),
        None => {
            study.log.push(Entry::Task {
                at: at.to_string(),
                alternative: alternative.to_string(),
                revision: revision.to_string(),
                task_id: task_id.to_string(),
            });
            Ok(())
        }
    }
}

pub fn record_published(
    study: &mut Study,
    revisions: BTreeMap<String, String>,
    files: Vec<String>,
    at: &str,
) {
    study.log.push(Entry::Published {
        at: at.to_string(),
        revisions,
        files,
    });
}

/// The alternatives whose exported files were made from other numbers than today's.
pub fn stale(study: &Study) -> Result<Vec<String>, StudyError> {
    let last = study.log.iter().rev().find_map(|e| match e {
        Entry::Published { revisions, .. } => Some(revisions),
        _ => None,
    });
    let Some(last) = last else {
        return Ok(Vec::new());
    };
    Ok(compute_all(study)?
        .into_iter()
        .filter(|c| last.get(&c.alternative) != Some(&c.revision))
        .map(|c| c.alternative)
        .collect())
}
