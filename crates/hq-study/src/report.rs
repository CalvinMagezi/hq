//! The comparison as a Suite sheet note: a summary, a bill of materials per alternative with live
//! sums, what is not in the totals, the decisions and the tasks. Stamped with its revision.

use crate::StudyError;
use crate::calc::{Computed, compute_all, study_revision};
use crate::draw::cost_words;
use crate::formula::written;
use crate::model::{Entry, Study};

/// One table cell: on one line, with no bare pipe.
fn cell(text: &str) -> String {
    let flat = text.replace(['\n', '\r'], " ").replace('\\', "\\\\");
    let flat = flat.replace('|', "\\|");
    // A cell that starts like a formula would be one.
    match flat.trim_start().starts_with('=') {
        true => format!("'{flat}"),
        false => flat,
    }
}

fn bom(study: &Study, c: &Computed, out: &mut String) {
    let currency = study.currency.to_ascii_lowercase();
    let money = match currency.len() == 3 && currency.chars().all(|c| c.is_ascii_lowercase()) {
        true => currency.as_str(),
        false => "int",
    };
    out.push_str(&format!(
        "```sheet name=\"{}\" id=bom-{} types=\"text,text,num,pct,num,text,{money},{money},text\"\n\
         | element | item | net | waste | buy | unit | unit price | cost | basis |\n\
         |---------|------|-----|-------|-----|------|------------|------|-------|\n",
        c.alternative, c.alternative,
    ));
    for (i, line) in c.lines.iter().enumerate() {
        let row = i + 2;
        let number = |v: Option<f64>| v.map_or_else(|| "unknown".into(), written);
        let price = line
            .unit_price
            .map_or_else(|| "unknown".into(), |p| p.to_string());
        // A live sum only where both sides are known, so that an unknown never reads as zero.
        let cost = match line.cost {
            Some(_) => format!("=ROUNDUP(E{row}*G{row},0)"),
            None => "unknown".into(),
        };
        let basis = match (&line.unknown, &line.quoted) {
            (Some(why), _) => why.clone(),
            (None, Some(day)) => format!(
                "quoted {day}{}",
                line.source
                    .as_deref()
                    .map(|s| format!(", {s}"))
                    .unwrap_or_default()
            ),
            (None, None) => String::new(),
        };
        out.push_str(&format!(
            "| {} | {} | {} | {} | {} | {} | {price} | {cost} | {} |\n",
            cell(&line.element),
            cell(&line.label),
            number(line.net),
            written(line.waste_pct / 100.0),
            number(line.buy),
            cell(&line.unit),
            cell(&basis),
        ));
    }
    let last = c.lines.len() + 1;
    out.push_str(&format!(
        "| Known subtotal |  |  |  |  |  |  | =SUM(H2:H{last}) | {} |\n```\n\n",
        if c.totals.complete() {
            "every line priced"
        } else {
            "unknown lines left out"
        }
    ));
}

/// The note, whole. `today` is its date.
pub fn comparison_note(study: &Study, today: &str) -> Result<String, StudyError> {
    let all = compute_all(study)?;
    let revision = study_revision(&all);
    let title = format!("{}: comparison", study.title).replace(['\n', '\r'], " ");
    let mut out = format!(
        "---\ntitle: \"{}\"\nsuite_kind: sheet\n---\n\n# {}\n\n\
         Site {}. Made {today}. Study revision {revision}. Amounts are in {}.\n\n\
         ```sheet name=Summary id=summary types=\"text,int,int,int,int,text\"\n\
         | alternative | materials | labour | known total | unknown lines | revision |\n\
         |-------------|-----------|--------|-------------|---------------|----------|\n",
        title.replace('\\', "\\\\").replace('"', "\\\""),
        title,
        study.site,
        study.currency,
    );
    for (i, c) in all.iter().enumerate() {
        let row = i + 2;
        out.push_str(&format!(
            "| {} | {} | {} | =B{row}+C{row} | {} | {} |\n",
            cell(&c.name),
            c.totals.materials,
            c.totals.labour,
            c.totals.missing.len(),
            c.revision,
        ));
    }
    out.push_str("```\n\n");
    for (alt, c) in study.alternatives.iter().zip(&all) {
        out.push_str(&format!(
            "## {}\n\n{}. Revision {}.\n\n",
            alt.name,
            cost_words(c, &study.currency),
            c.revision
        ));
        if !c.lines.is_empty() {
            bom(study, c, &mut out);
        }
        if !alt.assumptions.is_empty() {
            out.push_str("Assumptions:\n\n");
            for a in &alt.assumptions {
                out.push_str(&format!("- {a}\n"));
            }
            out.push('\n');
        }
        if !alt.values.is_empty() {
            let chosen: Vec<String> = alt
                .values
                .iter()
                .map(|(k, v)| format!("{k} = {}", written(*v)))
                .collect();
            out.push_str(&format!("Chosen, not measured: {}.\n\n", chosen.join(", ")));
        }
        if !c.totals.complete() {
            out.push_str("Not in the total:\n\n");
            for m in &c.totals.missing {
                out.push_str(&format!("- {} ({}): {}\n", m.element, m.item, m.why));
            }
            out.push('\n');
        }
    }
    out.push_str("## Measurements\n\n");
    for m in &study.measurements {
        let value = match (m.current(), &m.withdrawn) {
            (Some(v), _) => format!("{} {}", written(v), m.unit),
            (None, Some(why)) => format!("withdrawn: {why}"),
            (None, None) => "not measured".into(),
        };
        let mut how = Vec::new();
        how.extend(m.observed.clone());
        how.extend(m.method.clone());
        how.extend(m.uncertainty.map(|u| format!("±{}", written(u))));
        how.extend(m.evidence.clone());
        out.push_str(&format!(
            "- {} (`{}`): {value}{}\n",
            m.label,
            m.id,
            match how.is_empty() {
                true => String::new(),
                false => format!(" ({})", how.join(", ")),
            }
        ));
    }
    let current = |alternative: &str, revision: &str| match all
        .iter()
        .any(|c| c.alternative == alternative && c.revision == revision)
    {
        true => "numbers unchanged since",
        false => "made on earlier numbers",
    };
    let mut decisions = String::new();
    let mut tasks = String::new();
    for entry in &study.log {
        match entry {
            Entry::Decision {
                at,
                alternative,
                revision,
                known_total,
                missing,
                note,
            } => decisions.push_str(&format!(
                "- {at}: chose {alternative} at revision {revision} ({} {known_total} known, \
                 {missing} unknown lines; {}). {note}\n",
                study.currency,
                current(alternative, revision),
            )),
            Entry::Task {
                at,
                alternative,
                revision,
                task_id,
            } => tasks.push_str(&format!(
                "- {at}: {task_id} reviews {alternative} at revision {revision} ({})\n",
                current(alternative, revision),
            )),
            _ => {}
        }
    }
    for (heading, body) in [("Decisions", decisions), ("Tasks", tasks)] {
        let body = if body.is_empty() {
            "None yet.\n".to_string()
        } else {
            body
        };
        out.push_str(&format!("\n## {heading}\n\n{body}"));
    }
    Ok(out)
}
