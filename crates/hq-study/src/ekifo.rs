//! Current dimensions out of `ekifo.ingest.v0` batches, for a study that takes its measurements
//! from there.
//!
//! Only what was observed or reported counts: an intended, predicted or simulated value is never
//! the current one. A record's newest revision wins, a retracted statement is gone, and two
//! statements that disagree are a conflict, not a choice. A `complete` batch takes back what its
//! source said before and leaves out now.
//!
//! A value is a number, or a field measurement as the capture app sends it:
//! `{"what": "long wall", "metres": 12, "method": "tape"}`.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use serde_json::Value;

use crate::StudyError;
use crate::formula::written;

#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    Known {
        value: f64,
        unit: String,
        evidence: Vec<String>,
        /// Who said it: the batch's source id.
        source: String,
        /// The words it was measured under, for a field measurement.
        what: Option<String>,
        /// How it was taken: tape, laser, paced.
        method: Option<String>,
    },
    /// Every statement was taken back.
    Withdrawn {
        reason: String,
    },
    Conflict {
        values: Vec<String>,
    },
}

/// Readings by `(entity_id, property)`.
pub type Readings = BTreeMap<(String, String), Reading>;

#[derive(Debug, Clone, Default)]
pub struct Export {
    pub readings: Readings,
    /// Sources that sent a `complete` batch: what they leave out, they no longer say.
    pub complete: BTreeSet<String>,
}

struct Statement {
    rev: u64,
    entity: String,
    property: String,
    unit: String,
    assertion: String,
    value: f64,
    source: String,
    what: Option<String>,
    method: Option<String>,
}

/// The events of each batch, in the order given.
fn batched(files: &[&str]) -> Result<Vec<Vec<Value>>, StudyError> {
    let mut out: Vec<Vec<Value>> = Vec::new();
    for file in files {
        let mut open = None;
        for (n, line) in file
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
        {
            let event: Value = serde_json::from_str(line)
                .map_err(|e| StudyError::Read(format!("line {}: {e}", n + 1)))?;
            if event["schema"] != "ekifo.ingest.v0" {
                return Err(StudyError::invalid(format!(
                    "line {}: not an ekifo.ingest.v0 event",
                    n + 1
                )));
            }
            let id = event["batch"]["batch_id"].clone();
            match out.last_mut() {
                Some(batch) if open.as_ref() == Some(&id) => batch.push(event),
                _ => out.push(vec![event]),
            }
            open = Some(id);
        }
    }
    Ok(out)
}

/// Reads the batches in the order given.
pub fn readings(batches: &[&str]) -> Result<Export, StudyError> {
    // By source and record key: the newest revision of each record.
    let mut records: BTreeMap<(String, String), Statement> = BTreeMap::new();
    let mut retracted: BTreeMap<String, String> = BTreeMap::new();
    let mut seen: HashSet<(String, String)> = HashSet::new();
    let mut complete = BTreeSet::new();
    for events in batched(batches)? {
        // What a complete batch lists, by source.
        let mut listed: BTreeMap<String, HashSet<String>> = BTreeMap::new();
        for event in events {
            let structure = &event["payload"]["structure"];
            let content = &event["payload"]["content"];
            let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
            let source = text(&event["source_id"]);
            if event["batch"]["completeness"] == "complete" {
                complete.insert(source.clone());
                listed
                    .entry(source.clone())
                    .or_default()
                    .insert(text(&event["record_key"]));
            }
            match event["event_type"].as_str().unwrap_or_default() {
                "assertion.retracted" => {
                    retracted.insert(
                        text(&structure["target_assertion_id"]),
                        text(&content["reason"]),
                    );
                }
                "observation.recorded" => {
                    let kind = structure["epistemic_kind"].as_str().unwrap_or_default();
                    if !matches!(kind, "observed" | "reported" | "measured") {
                        continue;
                    }
                    let field = &content["value"];
                    let (value, what, method) = match (field.as_f64(), field["metres"].as_f64()) {
                        (Some(value), _) => (value, None, None),
                        (None, Some(metres)) => (
                            metres,
                            field["what"].as_str().map(str::to_string),
                            field["method"].as_str().map(str::to_string),
                        ),
                        (None, None) => continue,
                    };
                    let statement = Statement {
                        rev: event["record_rev"].as_u64().unwrap_or(0),
                        entity: text(&structure["entity_id"]),
                        property: text(&structure["property"]),
                        unit: text(&structure["unit"]),
                        assertion: text(&structure["assertion_id"]),
                        value,
                        source: source.clone(),
                        what,
                        method,
                    };
                    seen.insert((statement.entity.clone(), statement.property.clone()));
                    let key = (source, text(&event["record_key"]));
                    match records.get(&key) {
                        Some(had) if had.rev >= statement.rev => {}
                        _ => {
                            records.insert(key, statement);
                        }
                    }
                }
                _ => {}
            }
        }
        records.retain(|(source, record), _| {
            listed.get(source).is_none_or(|keys| keys.contains(record))
        });
    }
    let mut out = Readings::new();
    for key in seen {
        let all: Vec<&Statement> = records
            .values()
            .filter(|s| s.entity == key.0 && s.property == key.1)
            .collect();
        let live: Vec<&&Statement> = all
            .iter()
            .filter(|s| !retracted.contains_key(&s.assertion))
            .collect();
        let reading = match live.split_first() {
            None => Reading::Withdrawn {
                reason: all
                    .iter()
                    .find_map(|s| retracted.get(&s.assertion))
                    .cloned()
                    .unwrap_or_else(|| "left out of a complete export".into()),
            },
            Some((first, rest)) => {
                if rest
                    .iter()
                    .any(|s| s.value != first.value || s.unit != first.unit)
                {
                    Reading::Conflict {
                        values: live
                            .iter()
                            .map(|s| format!("{} {}", written(s.value), s.unit))
                            .collect(),
                    }
                } else {
                    Reading::Known {
                        value: first.value,
                        unit: first.unit.clone(),
                        evidence: live.iter().map(|s| s.assertion.clone()).collect(),
                        source: first.source.clone(),
                        what: first.what.clone(),
                        method: first.method.clone(),
                    }
                }
            }
        };
        out.insert(key, reading);
    }
    Ok(Export {
        readings: out,
        complete,
    })
}
