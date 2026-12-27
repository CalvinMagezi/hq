//! One vector per section and listed question, one byte a number, scanned in full. Made by the
//! daemon on a charger with the model on this machine; searching reads them and calls nothing.

use std::collections::HashMap;

use anyhow::Result;
use rusqlite::{Connection, params};

use super::Hit;

/// `vector` at unit length, each number kept as one signed byte.
fn quantize(vector: &[f32]) -> Vec<u8> {
    let norm = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
    vector
        .iter()
        .map(|x| {
            let unit = if norm > 0.0 { x / norm } else { 0.0 };
            // In -127..=127, so the cast keeps the number.
            ((unit * 127.0).round().clamp(-127.0, 127.0) as i8).cast_unsigned()
        })
        .collect()
}

/// Sections with no vector from `model`, with the text to embed.
pub fn pending(index: &Connection, model: &str, limit: usize) -> Result<Vec<(i64, String)>> {
    let mut stmt = index.prepare(
        "SELECT s.id, f.title || '\n' || f.heading || '\n' || f.body
           FROM sections s JOIN sections_fts f ON f.rowid = s.id
           LEFT JOIN vectors v ON v.section_id = s.id AND v.model = ?1
          WHERE v.section_id IS NULL ORDER BY s.id LIMIT ?2",
    )?;
    let rows = stmt.query_map(
        params![model, i64::try_from(limit).unwrap_or(i64::MAX)],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Keep the vector `model` made for a section. A section replaced meanwhile keeps none.
pub fn store(index: &Connection, id: i64, model: &str, vector: &[f32]) -> Result<()> {
    index.execute(
        "INSERT OR REPLACE INTO vectors (section_id, model, v)
         SELECT id, ?2, ?3 FROM sections WHERE id = ?1",
        params![id, model, quantize(vector)],
    )?;
    Ok(())
}

/// Whether nearly every section has a vector from `model`. Below that, a note's meaning is better
/// judged by its whole-note vector than by the few sections that happen to have one.
pub fn covered(index: &Connection, model: &str) -> Result<bool> {
    let (have, all): (i64, i64) = index.query_row(
        "SELECT (SELECT COUNT(*) FROM vectors WHERE model = ?1), (SELECT COUNT(*) FROM sections)",
        [model],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(all > 0 && have * 10 >= all * 9)
}

/// Each note's section closest in meaning to `query`, closest first. `words` of each hit is 0,
/// since meaning says nothing about which words it holds.
pub fn nearest(index: &Connection, query: &[f32], model: &str, limit: usize) -> Result<Vec<i64>> {
    let query = quantize(query);
    let mut stmt = index.prepare(
        "SELECT s.id, s.path, v.v FROM vectors v JOIN sections s ON s.id = v.section_id
          WHERE v.model = ?1",
    )?;
    let mut rows = stmt.query([model])?;
    let mut best: HashMap<String, (i64, i32)> = HashMap::new();
    while let Some(row) = rows.next()? {
        let blob = row.get_ref(2)?.as_blob()?;
        if blob.len() != query.len() {
            continue;
        }
        let score: i32 = query
            .iter()
            .zip(blob)
            .map(|(a, b)| i32::from(a.cast_signed()) * i32::from(b.cast_signed()))
            .sum();
        let path: String = row.get(1)?;
        let entry = best.entry(path).or_insert((row.get(0)?, score));
        if score > entry.1 {
            *entry = (row.get(0)?, score);
        }
    }
    let mut scored: Vec<(String, (i64, i32))> = best.into_iter().collect();
    scored.sort_by(|a, b| {
        crate::search::is_background(&a.0)
            .cmp(&crate::search::is_background(&b.0))
            .then_with(|| b.1.1.cmp(&a.1.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    Ok(scored
        .into_iter()
        .take(limit)
        .map(|(_, (id, _))| id)
        .collect())
}

/// The section with this id as a hit for `query`.
pub(super) fn hit(index: &Connection, id: i64, query: &str) -> Result<Hit> {
    Ok(index.query_row(
        "SELECT s.path, s.heading, s.start_line, s.end_line, f.title, f.body
           FROM sections s JOIN sections_fts f ON f.rowid = s.id WHERE s.id = ?1",
        [id],
        |r| {
            let (path, heading, start, end, title, text): (
                String,
                String,
                i64,
                i64,
                String,
                String,
            ) = (
                r.get(0)?,
                r.get(1)?,
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
            );
            let words = crate::chat_snippet::coverage(&format!("{title} {heading} {text}"), query);
            Ok(Hit {
                path,
                heading,
                start_line: usize::try_from(start).unwrap_or(1),
                end_line: usize::try_from(end).unwrap_or(1),
                text,
                words,
            })
        },
    )?)
}
