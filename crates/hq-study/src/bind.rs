//! Which model node is which entity, in the shape of the `site.model_binding.v1` sample. A node
//! nobody bound says so with `null`; nothing is ever guessed from a name.

use serde_json::{Value, json};

use crate::calc::Computed;
use crate::model::{Alternative, Study};

/// What a node id belongs to: a fence's or roof's posts and rails are their element's.
fn element_of<'a>(alt: &'a Alternative, node: &str) -> Option<&'a crate::Element> {
    alt.elements.iter().find(|e| e.id == node).or_else(|| {
        alt.elements.iter().find(|e| {
            let Some(rest) = node.strip_prefix(e.id.as_str()) else {
                return false;
            };
            match e.kind.as_str() {
                "fence" => rest.starts_with("-post") || rest.starts_with("-rail-"),
                "roof" => rest.starts_with("-post"),
                _ => false,
            }
        })
    })
}

/// The frame of a model file HQ writes: glTF, so metres with y up.
pub struct Frame;

impl Frame {
    pub const ORIGIN: &'static str =
        "middle of the plan's ground at its underside; +X is plan right, +Z is plan down";
    pub const UP: &'static str = "+Y";
    pub const UNIT: &'static str = "m";
}

/// The binding for the model of one alternative. `nodes` are the model file's node names.
pub fn binding(study: &Study, alt: &Alternative, c: &Computed, nodes: &[String]) -> Value {
    let evidence: std::collections::BTreeSet<&str> = study
        .measurements
        .iter()
        .filter(|m| m.current().is_some())
        .flat_map(|m| m.evidence.iter().map(String::as_str))
        .collect();
    let bound: Vec<Value> = nodes
        .iter()
        .map(|node| {
            let entity = match node.as_str() {
                "ground" => study.site_entity_id.as_deref(),
                other => element_of(alt, other).and_then(|e| e.entity_id.as_deref()),
            };
            json!({ "node_id": node, "entity_id": entity })
        })
        .collect();
    json!({
        "schema": "site.model_binding.v1",
        "site_id": study.site,
        "scenario": alt.id,
        "model_revision": c.revision,
        "origin": Frame::ORIGIN,
        "up_axis": Frame::UP,
        "unit": Frame::UNIT,
        "scale": 1,
        "evidence_ids": evidence,
        "nodes": bound,
    })
}
