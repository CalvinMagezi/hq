//! Looking at a study without changing it: what is known and how old it is (`inspect`), where a
//! number came from (`explain`), and the task that would follow a choice (`task_proposal`).

use serde_json::{Value, json};

use crate::StudyError;
use crate::calc::{self, Computed, Line, compute, compute_all};
use crate::change::stale;
use crate::draw::cost_words;
use crate::formula::{self, written};
use crate::model::{Alternative, Element, Entry, Study, in_order, valid_date};

/// Days from the civil date `from` to `to`, both `YYYY-MM-DD`.
pub fn days_between(from: &str, to: &str) -> Option<i64> {
    fn day(date: &str) -> Option<i64> {
        if !valid_date(date) {
            return None;
        }
        let (y, m, d): (i64, i64, i64) = (
            date[..4].parse().ok()?,
            date[5..7].parse().ok()?,
            date[8..].parse().ok()?,
        );
        let y = y - i64::from(m <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
        Some(era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy)
    }
    Some(day(to)? - day(from)?)
}

fn measurement(study: &Study, id: &str, today: &str) -> Value {
    let Some(m) = study.measurement(id) else {
        return Value::Null;
    };
    json!({
        "id": m.id,
        "label": m.label,
        "state": m.state(),
        "value": m.current(),
        "unit": m.unit,
        "method": m.method,
        "observed": m.observed,
        "age_days": m.observed.as_deref().and_then(|d| days_between(d, today)),
        "uncertainty": m.uncertainty,
        "by": m.by,
        "evidence": m.evidence,
        "image": m.image,
        "withdrawn": m.withdrawn,
    })
}

/// What is wrong or unfinished across the study.
fn issues(study: &Study, all: &[Computed]) -> Vec<String> {
    let mut out = Vec::new();
    for m in &study.measurements {
        let needed: Vec<&str> = all
            .iter()
            .filter(|c| c.unmeasured.contains(&m.id))
            .map(|c| c.alternative.as_str())
            .collect();
        if !needed.is_empty() {
            let state = match m.state() {
                "withdrawn" => "was withdrawn",
                _ => "is not measured",
            };
            out.push(format!(
                "{} {state}; {} needs it",
                m.label,
                needed.join(", ")
            ));
        } else if m.current().is_some() && m.evidence.is_empty() {
            out.push(format!("{} has no evidence recorded", m.label));
        }
    }
    for p in &study.prices {
        if p.price.is_none() {
            out.push(format!("no price for {}", p.label));
        }
    }
    for entry in &study.log {
        if let Entry::Decision {
            alternative,
            revision,
            at,
            ..
        } = entry
            && !all
                .iter()
                .any(|c| &c.alternative == alternative && &c.revision == revision)
        {
            out.push(format!(
                "the {at} decision for {alternative} was made on earlier numbers"
            ));
        }
    }
    out
}

fn find<'a>(alt: &'a Alternative, id: &str) -> Result<&'a Element, StudyError> {
    alt.elements
        .iter()
        .enumerate()
        .find(|(i, e)| e.id == id || (i + 1).to_string() == id)
        .map(|(_, e)| e)
        .ok_or_else(|| {
            let ids: Vec<&str> = alt.elements.iter().map(|e| e.id.as_str()).collect();
            StudyError::invalid(format!(
                "there is no element `{id}` in `{}`; there is {}",
                alt.id,
                ids.join(", ")
            ))
        })
}

/// The names the sums of one element read.
fn reads(el: &Element) -> Result<std::collections::BTreeSet<String>, StudyError> {
    let mut out = std::collections::BTreeSet::new();
    let exprs = el.at.iter().flatten().chain(el.size.iter().flatten());
    for expr in exprs.chain(el.items.iter().map(|i| &i.qty)) {
        out.extend(formula::names(&expr.text())?);
    }
    Ok(out)
}

fn line_json(study: &Study, line: &Line, today: &str) -> Value {
    json!({
        "item": line.item,
        "material": line.label,
        "net": line.net,
        "waste_pct": line.waste_pct,
        "buy": line.buy,
        "unit": line.unit,
        "unit_price": line.unit_price,
        "cost": line.cost,
        "currency": study.currency,
        "quoted": line.quoted,
        "quote_age_days": line.quoted.as_deref().and_then(|d| days_between(d, today)),
        "source": line.source,
        "labour": line.labour,
        "unknown": line.unknown,
    })
}

/// The study, or one element of one alternative (by id or by its number on the plan).
pub fn inspect(
    study: &Study,
    today: &str,
    alternative: Option<&str>,
    element: Option<&str>,
) -> Result<Value, StudyError> {
    if let Some(element) = element {
        let alternative = alternative
            .ok_or_else(|| StudyError::invalid("say which `alternative` the element is in"))?;
        let alt = study.alternative(alternative)?;
        let el = find(alt, element)?;
        let c = compute(study, alternative)?;
        let measured: Vec<Value> = reads(el)?
            .iter()
            .filter(|n| study.measurement(n).is_some())
            .map(|n| measurement(study, n, today))
            .collect();
        let lines: Vec<Value> = c
            .lines
            .iter()
            .filter(|l| l.element == el.id)
            .map(|l| line_json(study, l, today))
            .collect();
        let name_of = |id: &String| {
            alt.elements
                .iter()
                .find(|e| &e.id == id)
                .map(|e| e.name.clone())
        };
        let then: Vec<String> = alt
            .elements
            .iter()
            .filter(|e| e.after.contains(&el.id))
            .map(|e| e.name.clone())
            .collect();
        return Ok(json!({
            "alternative": alt.id,
            "element": el.id,
            "name": el.name,
            "entity_id": el.entity_id,
            "entity": if el.entity_id.is_some() { "bound" } else { "not bound" },
            "size_mm": c.geometry.get(&el.id).copied().flatten()
                .map(|g| json!({ "w": g.w, "d": g.d, "h": g.h })),
            "image": el.image,
            "measurements": measured,
            "materials_and_work": lines,
            "chosen_values": alt.values,
            "task": el.task,
            "after": el.after.iter().filter_map(name_of).collect::<Vec<_>>(),
            "then": then,
            "revision": c.revision,
        }));
    }
    let all = compute_all(study)?;
    let alternatives: Vec<Value> = study
        .alternatives
        .iter()
        .zip(&all)
        .filter(|(a, _)| alternative.is_none_or(|id| a.id == id))
        .map(|(a, c)| {
            let elements: Vec<String> = a
                .elements
                .iter()
                .enumerate()
                .map(|(i, e)| format!("{}. {} ({})", i + 1, e.name, e.id))
                .collect();
            json!({
                "id": a.id,
                "name": a.name,
                "revision": c.revision,
                "cost": cost_words(c, &study.currency),
                "elements": elements,
            })
        })
        .collect();
    if let Some(id) = alternative {
        study.alternative(id)?;
    }
    let measurements: Vec<Value> = study
        .measurements
        .iter()
        .map(|m| measurement(study, &m.id, today))
        .collect();
    Ok(json!({
        "title": study.title,
        "site": study.site,
        "alternatives": alternatives,
        "measurements": measurements,
        "issues": issues(study, &all),
        "exports_out_of_date": stale(study)?,
    }))
}

/// A sum with each name's value and where that value is from.
fn worked(study: &Study, alt: &Alternative, el: &Element, sum: &str) -> Result<Value, StudyError> {
    let size = calc::size_of(study, alt, el)?;
    let mut inputs = Vec::new();
    for name in formula::names(sum)? {
        let axis = ["w", "d", "h"].iter().position(|a| *a == name);
        inputs.push(
            if let (Some(axis), Some(sizes), Some(values)) = (axis, &el.size, &size) {
                let value = match values[axis] {
                    formula::Value::Known(v) => Some(v),
                    formula::Value::Missing(_) => None,
                };
                let from = format!("element size: {}", sizes[axis].text());
                json!({ "name": name, "value": value, "from": from })
            } else if let Some(v) = alt.values.get(&name) {
                let from = "chosen in this alternative, not measured";
                json!({ "name": name, "value": v, "from": from })
            } else {
                let m = study.measurement(&name);
                json!({
                    "name": name,
                    "value": m.and_then(|m| m.current()),
                    "from": "measurement",
                    "state": m.map(|m| m.state()),
                    "observed": m.and_then(|m| m.observed.clone()),
                    "evidence": m.map(|m| m.evidence.clone()),
                })
            },
        );
    }
    Ok(json!({ "sum": sum, "with": inputs }))
}

/// Where a cost comes from: one line (`element.item`), or every line of the total.
pub fn explain(
    study: &Study,
    today: &str,
    alternative: &str,
    of: Option<&str>,
) -> Result<Value, StudyError> {
    let alt = study.alternative(alternative)?;
    let c = compute(study, alternative)?;
    let wanted = of.filter(|o| *o != "total");
    let mut lines = Vec::new();
    for line in &c.lines {
        let key = format!("{}.{}", line.element, line.item);
        if wanted.is_some_and(|w| w != key && w != line.element) {
            continue;
        }
        let el = find(alt, &line.element)?;
        let Some(item) = el.items.iter().find(|i| i.id == line.item) else {
            continue;
        };
        let mut out = line_json(study, line, today);
        out["line"] = json!(key);
        out["quantity"] = worked(study, alt, el, &item.qty.text())?;
        if let (Some(buy), Some(price), Some(cost)) = (line.buy, line.unit_price, line.cost) {
            out["arithmetic"] = json!(format!("{} x {price} = {cost}", written(buy)));
        }
        lines.push(out);
    }
    if lines.is_empty() && wanted.is_some() {
        return Err(StudyError::invalid(format!(
            "there is no line `{}` in `{alternative}`; lines are {}",
            wanted.unwrap_or_default(),
            c.lines
                .iter()
                .map(|l| format!("{}.{}", l.element, l.item))
                .collect::<Vec<_>>()
                .join(", ")
        )));
    }
    let mut out = json!({
        "alternative": alt.id,
        "revision": c.revision,
        "lines": lines,
    });
    if wanted.is_none() {
        out["total"] = json!({
            "materials": c.totals.materials,
            "labour": c.totals.labour,
            "known_total": c.totals.known(),
            "unknown_lines": c.totals.missing.len(),
            "says": cost_words(&c, &study.currency),
        });
    }
    Ok(out)
}

/// The one review task for one revision of an alternative. Nothing is created here.
pub fn task_proposal(
    study: &Study,
    alternative: &str,
    revision: &str,
) -> Result<Value, StudyError> {
    let alt = study.alternative(alternative)?;
    let c = compute(study, alternative)?;
    if c.revision != revision {
        return Err(StudyError::invalid(format!(
            "`{alternative}` is at revision {}, not {revision}: the numbers changed. Look at it \
             again first.",
            c.revision
        )));
    }
    let mut body = format!(
        "Review {} ({}) of the study \"{}\" at revision {revision}.\nCost: {}.\n",
        alt.name,
        alt.id,
        study.title,
        cost_words(&c, &study.currency)
    );
    if !c.totals.complete() {
        body.push_str("\nFind out first:\n");
        for m in &c.totals.missing {
            body.push_str(&format!("- {}: {}\n", m.element, m.why));
        }
    }
    let work: Vec<&Element> = in_order(alt)?
        .into_iter()
        .filter(|e| e.task.is_some())
        .collect();
    if !work.is_empty() {
        body.push_str("\nWork, in order, if approved:\n");
        for (i, e) in work.iter().enumerate() {
            body.push_str(&format!(
                "{}. {}\n",
                i + 1,
                e.task.as_deref().unwrap_or_default()
            ));
        }
    }
    body.push_str("\nApproving records a choice. It is done only when new measurements show it.\n");
    Ok(json!({
        "title": format!("Review {}: {} ({revision})", study.title, alt.name),
        "description": body,
        "external_id": format!("study-{}-{revision}", alt.id),
    }))
}
