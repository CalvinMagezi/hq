//! `layout_study`: one vault note holding a study (the ```study block, which is the source) and
//! the canvas drawn from it (the ```canvas block, written over on every change). The sums and the
//! drawing are `hq-study`; this file reads and writes the note and the exports.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use async_trait::async_trait;
use hq_canvas::{Format, ModelFile, RenderOptions};
use hq_study::{Change, Entry, Reading, Study};
use hq_tool_api::office::SharedSeam;
use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};

use crate::note::{self, DESIGN_DIR, VaultPictures};
use crate::{CATEGORY, look, shared, text, write};

const BLOCK: &str = "study";

pub(crate) struct StudyTool {
    pub vault: PathBuf,
    pub seam: Option<SharedSeam>,
}

#[async_trait]
impl HqTool for StudyTool {
    fn name(&self) -> &str {
        "layout_study"
    }

    fn search_hint(&self) -> Option<&str> {
        Some(
            "Compare layouts or options before building or buying: measurements, quantities, bill \
             of materials, costs in UGX, unknown prices, plan and 3D, review task",
        )
    }

    fn description(&self) -> &str {
        "Compare ways to build something (a pen, a room, a fence) before buying. You give \
         measurements, options and prices; HQ works out quantities, costs, drawings and a \
         comparison. Never invent a measurement or price: leave it out and it stays unknown. \
         Actions: `help` (fields and an example), `design` (new study, or changes), `inspect` \
         (what is known, one element), `explain` (where a total comes from), `simulate` (try a \
         change without saving, or export), `operate` (the review task, after the owner says yes)."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "required": ["action"],
            "properties": {
                "action": { "type": "string", "enum": ["help", "design", "inspect", "explain", "simulate", "operate"] },
                "path": { "type": "string", "description": "The study note, vault-relative. A new study picks Notebooks/Design/<title>.md without one." },
                "study": { "type": "object", "description": "design: a whole new study (see help)." },
                "changes": {
                    "type": "array",
                    "description": "design: saved. simulate: tried only. Each has `op`: measure {id, value, label?, unit?, method?, observed?, by?, uncertainty?, evidence?}; withdraw {id, reason}; price {id, price, quoted, source?, label?, unit?}; value {alternative, name, value}; element {alternative, element}; remove {alternative, id}; rename {alternative, id, name}; decide {alternative, revision, note} (the owner's choice); import {path} (Ekifo ingest lines in the vault, matched to a measurement by id or, for a field measurement, by its label; entity_id? narrows).",
                    "items": { "type": "object", "required": ["op"] }
                },
                "alternative": { "type": "string", "description": "An alternative's id." },
                "element": { "type": "string", "description": "inspect: an element's id or its number on the plan." },
                "line": { "type": "string", "description": "explain: `element.item`; without it, the whole total." },
                "revision": { "type": "string", "description": "operate: the revision the owner saw." },
                "task_id": { "type": "string", "description": "operate: the task you made from the proposal, to link it." },
                "if_hash": { "type": "string", "description": "design: refused if the note changed since this hash." }
            }
        })
    }

    fn category(&self) -> &str {
        CATEGORY
    }

    async fn execute(&self, args: Value) -> Result<Value> {
        let (vault, seam) = (self.vault.clone(), self.seam.clone());
        tokio::task::spawn_blocking(move || run(&vault, seam.as_ref(), &args)).await?
    }
}

fn today() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

fn run(vault: &Path, seam: Option<&SharedSeam>, args: &Value) -> Result<Value> {
    let action = text(args, "action")?;
    if action == "help" {
        return Ok(json!({
            "reference": hq_study::REFERENCE,
            "example": serde_json::from_str::<Value>(hq_study::EXAMPLE)?,
        }));
    }
    if action == "design" && args.get("study").is_some_and(|s| !s.is_null()) {
        return create(vault, seam, args);
    }
    let rel = note::note_path(vault, text(args, "path")?)?;
    match action {
        "design" => design(vault, seam, &rel, args),
        "inspect" => inspect(vault, &rel, args),
        "explain" => {
            let study = load(vault, &rel)?.1;
            Ok(hq_study::explain(
                &study,
                &today(),
                text(args, "alternative")?,
                args.get("line").and_then(Value::as_str),
            )?)
        }
        "simulate" => match changes(args) {
            Some(changes) => what_if(vault, &rel, &changes),
            None => publish(vault, seam, &rel, args),
        },
        "operate" => operate(vault, seam, &rel, args),
        other => bail!(
            "there is no action `{other}`; use help, design, inspect, explain, simulate or operate"
        ),
    }
}

/// The note's text and the study in it.
fn load(vault: &Path, rel: &str) -> Result<(String, Study)> {
    let content = std::fs::read_to_string(vault.join(rel))
        .with_context(|| format!("note not found in the vault: {rel}"))?;
    let (_, body) = note::find_fence(&content, BLOCK)
        .with_context(|| format!("{rel} holds no study; make one with action design"))?;
    let study = Study::read(&content[body])?;
    Ok((content, study))
}

/// `content` with the study and the drawing made from it.
fn rendered(content: &str, study: &Study) -> Result<String> {
    let markup = hq_study::canvas_markup(study, &today())?;
    let block = note::fenced(BLOCK, &study.write());
    let content = match note::find_fence(content, BLOCK) {
        Some((whole, _)) => format!(
            "{}{block}{}",
            &content[..whole.start],
            &content[whole.end..]
        ),
        None => format!("{}\n\n{block}\n", content.trim_end()),
    };
    Ok(note::with_markup(&content, &markup))
}

/// Changes the study under the note's lock and redraws it. Nothing is written if `edit` fails.
fn update(
    vault: &Path,
    seam: Option<&SharedSeam>,
    rel: &str,
    args: &Value,
    edit: &mut dyn FnMut(&mut Study) -> Result<()>,
) -> Result<Study> {
    let mut out = None;
    write::locked(seam, rel, args, &mut || {
        let (content, mut study) = load(vault, rel)?;
        if let Some(seen) = args.get("if_hash").and_then(Value::as_str)
            && seen != shared::note_hash(vault, rel)
        {
            bail!("{rel} changed since you read it; inspect it again");
        }
        edit(&mut study)?;
        write::save(vault, rel, &rendered(&content, &study)?)?;
        out = Some(study);
        Ok(())
    })?;
    write::told(rel);
    out.context("the change produced no result")
}

/// The revisions and costs of every alternative, as an answer.
fn summary(study: &Study) -> Result<Value> {
    Ok(json!(
        hq_study::compute_all(study)?
            .iter()
            .map(|c| json!({
                "alternative": c.alternative,
                "revision": c.revision,
                "known_total": c.totals.known(),
                "unknown_lines": c.totals.missing.len(),
                "currency": study.currency,
            }))
            .collect::<Vec<_>>()
    ))
}

/// Puts one board of the study's drawing in the reply.
fn show(vault: &Path, rel: &str, board: &str, out: &mut Value) {
    let drawn = || -> Result<Value> {
        let laid = look::lay(vault, rel)?;
        let picture = hq_canvas::render(
            &laid,
            Some(board),
            &RenderOptions {
                format: Format::Png,
                ..Default::default()
            },
        )?;
        let stem = format!("{} {board}", stem(rel));
        let mut entry = write::keep(vault, rel, &stem, &picture)?;
        entry["shows"] = json!(true);
        Ok(entry)
    };
    // The note is saved, so a picture that cannot be made is only reported.
    match drawn() {
        Ok(entry) => out["files"] = json!([entry]),
        Err(e) => out["not_shown"] = json!(format!("{e:#}")),
    }
}

fn stem(rel: &str) -> String {
    Path::new(rel)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("study")
        .to_string()
}

fn create(vault: &Path, seam: Option<&SharedSeam>, args: &Value) -> Result<Value> {
    let given = args.get("study").context("`study` is required")?;
    // A model may send the object as text.
    let mut study: Study = match given {
        Value::String(s) => Study::read(s)?,
        other => Study::read(&other.to_string())?,
    };
    // HQ keeps the log; what arrives with a new study is not history.
    study.log.clear();
    let rel = match args
        .get("path")
        .and_then(Value::as_str)
        .filter(|p| !p.trim().is_empty())
    {
        Some(path) => note::note_path(vault, path)?,
        None => {
            let clean = hq_tool_api::files::clean_stem(&study.title);
            let free = hq_tool_api::files::unique_path(&vault.join(DESIGN_DIR), &clean, "md");
            let name = free.file_name().context("a note has a name")?;
            note::note_path(vault, &format!("{DESIGN_DIR}/{}", name.to_string_lossy()))?
        }
    };
    if vault.join(&rel).exists() {
        bail!("{rel} is there already; send `changes` to change it, or pick another path");
    }
    let title = study.title.replace(['\n', '\r'], " ");
    let head = format!(
        "---\ntitle: \"{}\"\nsuite_kind: {}\n---\n\n# {title}\n\nA layout study. The `study` block \
         is the source. The drawing is made from it and written over on every change.\n",
        title.replace('\\', "\\\\").replace('"', "\\\""),
        note::KIND,
    );
    write::save(vault, &rel, &rendered(&head, &study)?)?;
    if let Some(seam) = seam {
        seam.created(&rel, args);
    }
    write::told(&rel);
    let mut out = json!({
        "path": rel,
        "hash": shared::note_hash(vault, &rel),
        "alternatives": summary(&study)?,
        "next": "The comparison is in your reply. inspect shows what is still unknown; simulate \
                 exports the comparison, the 3D models and their bindings.",
    });
    show(vault, &rel, "compare", &mut out);
    Ok(out)
}

fn changes(args: &Value) -> Option<Vec<Value>> {
    args.get("changes")
        .and_then(Value::as_array)
        .filter(|c| !c.is_empty())
        .cloned()
}

/// The changes an `import` stands for: a new reading or a withdrawal for each measurement the
/// batches speak of, by property name or, for a field measurement, by its words.
fn imported(vault: &Path, study: &Study, change: &Value) -> Result<Vec<Change>> {
    let path = text(change, "path")?;
    let bytes = hq_canvas::Assets::read(&VaultPictures(vault), path)
        .with_context(|| format!("{path} cannot be read from the vault"))?;
    let batch = String::from_utf8(bytes).context("the file is not text")?;
    let entity = change.get("entity_id").and_then(Value::as_str);
    let export = hq_study::readings(&[&batch])?;
    let mut out = Vec::new();
    for m in &study.measurements {
        let spoken = |what: &str| {
            what.trim().eq_ignore_ascii_case(m.label.trim())
                || what.trim().eq_ignore_ascii_case(&m.id)
        };
        let found: Vec<&Reading> = export
            .readings
            .iter()
            .filter(|((e, property), reading)| {
                let named = property == &m.id
                    || matches!(reading, Reading::Known { what: Some(w), .. } if spoken(w));
                named && entity.is_none_or(|want| want == e)
            })
            .map(|(_, r)| r)
            .collect();
        let withdraw = |reason: String| Change::Withdraw {
            id: m.id.clone(),
            reason,
        };
        let reading = match found[..] {
            // Read from this source before, and its complete export no longer has it.
            [] if m.current().is_some()
                && !m.evidence.is_empty()
                && m.by.as_ref().is_some_and(|by| export.complete.contains(by)) =>
            {
                out.push(withdraw("left out of the latest complete export".into()));
                continue;
            }
            [] => continue,
            [one] => one,
            _ => bail!("`{}` is read more than once; give `entity_id`", m.id),
        };
        out.push(match reading {
            Reading::Known {
                value,
                unit,
                evidence,
                source,
                method,
                ..
            } => {
                let value = match (unit.as_str(), m.unit.as_str()) {
                    (a, b) if a == b => *value,
                    ("m", "mm") => (value * 1_000_000.0).round() / 1000.0,
                    (there, here) => bail!("`{}` is in {here} here and in {there} there", m.id),
                };
                if m.current() == Some(value) && &m.evidence == evidence {
                    continue;
                }
                Change::Measure {
                    id: m.id.clone(),
                    value: Some(value),
                    label: None,
                    unit: None,
                    method: method.clone(),
                    observed: None,
                    by: Some(source.clone()),
                    uncertainty: None,
                    evidence: evidence.clone(),
                    image: None,
                }
            }
            Reading::Withdrawn { reason } if m.current().is_some() => withdraw(reason.clone()),
            Reading::Conflict { values } => {
                withdraw(format!("the readings disagree: {}", values.join(", ")))
            }
            Reading::Withdrawn { .. } => continue,
        });
    }
    if out.is_empty() {
        bail!("{path} changes none of this study's measurements");
    }
    Ok(out)
}

/// Applies the asked changes, in order. Returns the alternatives whose numbers moved.
fn apply(vault: &Path, study: &mut Study, asked: &[Value]) -> Result<Vec<String>> {
    let at = today();
    let before = hq_study::compute_all(study)?;
    for change in asked {
        match change.get("op").and_then(Value::as_str) {
            Some("decide") => hq_study::record_decision(
                study,
                text(change, "alternative")?,
                text(change, "revision")?,
                change.get("note").and_then(Value::as_str).unwrap_or(""),
                &at,
            )?,
            Some("import") => {
                let more = imported(vault, study, change)?;
                hq_study::apply(study, &more, &at)?;
            }
            _ => {
                let one: Change = serde_json::from_value(change.clone())
                    .with_context(|| format!("this change does not read: {change}"))?;
                hq_study::apply(study, &[one], &at)?;
            }
        }
    }
    Ok(hq_study::compute_all(study)?
        .into_iter()
        .filter(|c| {
            before
                .iter()
                .any(|b| b.alternative == c.alternative && b.revision != c.revision)
        })
        .map(|c| c.alternative)
        .collect())
}

fn design(vault: &Path, seam: Option<&SharedSeam>, rel: &str, args: &Value) -> Result<Value> {
    let asked = changes(args).context("design needs `study` (new) or `changes`")?;
    let mut changed = Vec::new();
    let study = update(vault, seam, rel, args, &mut |study| {
        changed = apply(vault, study, &asked)?;
        Ok(())
    })?;
    let mut out = json!({
        "path": rel,
        "hash": shared::note_hash(vault, rel),
        "numbers_changed_for": changed,
        "alternatives": summary(&study)?,
        "exports_out_of_date": hq_study::stale(&study)?,
    });
    show(vault, rel, "compare", &mut out);
    Ok(out)
}

fn what_if(vault: &Path, rel: &str, asked: &[Value]) -> Result<Value> {
    if asked
        .iter()
        .any(|c| c.get("op").and_then(Value::as_str) == Some("decide"))
    {
        bail!("a decision is recorded with design, not tried");
    }
    let mut study = load(vault, rel)?.1;
    let now = summary(&study)?;
    let changed = apply(vault, &mut study, asked)?;
    Ok(json!({
        "saved": false,
        "now": now,
        "with_changes": summary(&study)?,
        "numbers_would_change_for": changed,
    }))
}

fn inspect(vault: &Path, rel: &str, args: &Value) -> Result<Value> {
    let study = load(vault, rel)?.1;
    let arg = |name: &str| {
        args.get(name)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    };
    let mut out = hq_study::inspect(&study, &today(), arg("alternative"), arg("element"))?;
    // A picture is named only when this study may show it.
    if let Some(image) = out.get("image").and_then(Value::as_str)
        && hq_canvas::Assets::read(&VaultPictures(vault), image).is_none()
    {
        out["image"] = json!("named, but not available here");
    }
    out["path"] = json!(rel);
    out["hash"] = json!(shared::note_hash(vault, rel));
    Ok(out)
}

/// Writes `bytes` under a name nothing else has, and answers with its vault path.
fn keep_new(vault: &Path, dir: &Path, name: &str, ext: &str, bytes: &[u8]) -> Result<String> {
    std::fs::create_dir_all(vault.join(dir))?;
    let path = hq_tool_api::files::unique_path(
        &vault.join(dir),
        &hq_tool_api::files::clean_stem(name),
        ext,
    );
    std::fs::write(&path, bytes)?;
    let file = path.file_name().context("a file has a name")?;
    Ok(format!(
        "{}/{}",
        dir.to_string_lossy(),
        file.to_string_lossy()
    ))
}

/// The node names of a model file HQ wrote.
fn node_names(glb: &[u8]) -> Result<Vec<String>> {
    let bad = || anyhow::anyhow!("the model file does not read");
    let len = u32::from_le_bytes(glb.get(12..16).ok_or_else(bad)?.try_into()?) as usize;
    let doc: Value = serde_json::from_slice(glb.get(20..20 + len).ok_or_else(bad)?)?;
    Ok(doc["nodes"]
        .as_array()
        .ok_or_else(bad)?
        .iter()
        .filter(|n| n.get("mesh").is_some())
        .filter_map(|n| n["name"].as_str().map(str::to_string))
        .collect())
}

/// Every alternative's model and binding, as `(glb, binding)` bytes by alternative.
fn models(study: &Study) -> Result<BTreeMap<String, (Vec<u8>, Value)>> {
    let mut out = BTreeMap::new();
    for c in hq_study::compute_all(study)? {
        let alt = study.alternative(&c.alternative)?;
        let Some(markup) = hq_study::model_canvas(alt, &c) else {
            continue;
        };
        let laid = hq_canvas::layout(&hq_canvas::parse(&markup)?, &hq_canvas::NoAssets)?;
        let glb = laid
            .boards
            .first()
            .and_then(|b| b.model_file(ModelFile::Glb))
            .context("the model could not be written")?;
        let binding = hq_study::binding(study, alt, &c, &node_names(&glb)?);
        out.insert(c.alternative.clone(), (glb, binding));
    }
    Ok(out)
}

/// The files of the last export, when nothing has happened to the study since.
fn exported(study: &Study) -> Option<&[String]> {
    match study.log.last() {
        Some(Entry::Published { files, .. }) => Some(files),
        _ => None,
    }
}

/// Writes the comparison note, the models and their bindings, and records which revisions they
/// were made from. Nothing earlier is written over.
fn publish(vault: &Path, seam: Option<&SharedSeam>, rel: &str, args: &Value) -> Result<Value> {
    let current = load(vault, rel)?.1;
    if let Some(files) = exported(&current)
        && files.iter().all(|f| vault.join(f).is_file())
    {
        return Ok(json!({
            "path": rel,
            "files_written": files,
            "next": "Nothing has changed since these were made.",
        }));
    }
    let mut written = Vec::new();
    let study = update(vault, seam, rel, args, &mut |study| {
        let all = hq_study::compute_all(study)?;
        let revision = hq_study::study_revision(&all);
        let folder = Path::new(rel).parent().context("a note sits in a folder")?;
        let name = format!("{} comparison {revision}", stem(rel));
        let note_text = hq_study::comparison_note(study, &today())?;
        written = vec![keep_new(vault, folder, &name, "md", note_text.as_bytes())?];
        let month = hq_tool_api::files::exports_month_dir();
        for (alt, (glb, binding)) in models(study)? {
            let name = format!("{} {alt} {revision}", stem(rel));
            written.push(keep_new(vault, &month, &name, "glb", &glb)?);
            let binding = serde_json::to_vec_pretty(&binding)?;
            written.push(keep_new(vault, &month, &name, "json", &binding)?);
        }
        let revisions = all
            .into_iter()
            .map(|c| (c.alternative, c.revision))
            .collect();
        hq_study::record_published(study, revisions, written.clone(), &today());
        Ok(())
    })?;
    if let Some(comparison) = written.first() {
        if let Some(seam) = seam {
            seam.created(comparison, args);
        }
        write::told(comparison);
    }
    let mut out = json!({
        "path": rel,
        "files_written": written,
        "alternatives": summary(&study)?,
        "next": "The comparison is a sheet note: office_export makes it an Excel file. A GLB \
                 opens in a 3D viewer and its .json says which part is which.",
    });
    show(vault, rel, "compare", &mut out);
    Ok(out)
}

fn operate(vault: &Path, seam: Option<&SharedSeam>, rel: &str, args: &Value) -> Result<Value> {
    let alternative = text(args, "alternative")?;
    let revision = text(args, "revision")?;
    let Some(task_id) = args
        .get("task_id")
        .and_then(Value::as_str)
        .filter(|t| !t.trim().is_empty())
    else {
        let study = load(vault, rel)?.1;
        let mut task = hq_study::task_proposal(&study, alternative, revision)?;
        task["description"] = json!(format!(
            "{}\nStudy: {rel}",
            task["description"].as_str().unwrap_or_default()
        ));
        return Ok(json!({
            "created": false,
            "task": task,
            "next": "Show this to the owner. Only if they say yes, create it with task_create \
                     using this external_id, then call operate again with its task_id.",
        }));
    };
    update(vault, seam, rel, args, &mut |study| {
        Ok(hq_study::record_task(
            study,
            alternative,
            revision,
            task_id,
            &today(),
        )?)
    })?;
    Ok(json!({ "path": rel, "linked": task_id, "alternative": alternative, "revision": revision }))
}
