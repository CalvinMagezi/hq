//! Shortens a result that is too long for one reply, without breaking it.
//!
//! Cutting the middle out of serialized JSON left text that does not parse, lost whole rows
//! without saying which, and let a paged list go on claiming `has_more: false`. So the result is
//! shortened as data: a paged list ends early and says where to go on, long text fields lose
//! their middle, long lists lose rows from their middle, and `shortened` says what was left out.

use serde_json::{Value, json};

/// Room kept under the budget for the `shortened` note.
const NOTE_ROOM: usize = 500;
/// A text field is not cut below this while there are rows that could be dropped instead.
const TEXT_FLOOR: usize = 1_500;
/// The floor when nothing else is left to cut.
const LAST_TEXT_FLOOR: usize = 200;
/// The field that tells the reader what is missing.
const NOTE_KEY: &str = "shortened";

/// Shorten `value` until it serializes to at most `budget` bytes, and return the reply text.
/// `None` when it could not be done, so the caller can fall back to cutting the text.
pub(crate) fn fit(mut value: Value, budget: usize) -> Option<String> {
    let room = budget.saturating_sub(NOTE_ROOM);
    let mut said: Vec<String> = Vec::new();

    end_page_early(&mut value, room, &mut said);
    cap_text(&mut value, room, TEXT_FLOOR, &mut said);
    drop_rows(&mut value, room, &mut said);
    cap_text(&mut value, room, LAST_TEXT_FLOOR, &mut said);
    if size(&value) > room || said.is_empty() {
        return None;
    }

    let mut note = said.join("; ");
    if note.len() > NOTE_ROOM - 40 {
        note.truncate(note.floor_char_boundary(NOTE_ROOM - 40));
        note.push('…');
    }
    match value.as_object_mut() {
        Some(obj) => {
            obj.insert(NOTE_KEY.into(), json!(note));
            serde_json::to_string(&value).ok()
        }
        None => Some(format!("[Shortened to fit: {note}]\n{value}")),
    }
}

fn size(value: &Value) -> usize {
    serde_json::to_string(value).map_or(usize::MAX, |s| s.len())
}

/// A reply that already pages (`offset` and `has_more` beside a list) ends its page early, so the
/// next call picks up exactly where this one stops and nothing is skipped.
fn end_page_early(value: &mut Value, room: usize, said: &mut Vec<String>) {
    let over = size(value).saturating_sub(room);
    let Some(obj) = value.as_object_mut() else {
        return;
    };
    let (Some(offset), true) = (
        obj.get("offset").and_then(Value::as_u64),
        obj.get("has_more").is_some_and(Value::is_boolean),
    ) else {
        return;
    };
    if over == 0 {
        return;
    }
    let Some((key, _)) = obj
        .iter()
        .filter(|(k, _)| *k != "columns")
        .filter_map(|(k, v)| Some((k.clone(), v.as_array().filter(|a| a.len() > 1)?)))
        .max_by_key(|(_, a)| a.iter().map(size).sum::<usize>())
    else {
        return;
    };
    let Some(rows) = obj.get_mut(&key).and_then(Value::as_array_mut) else {
        return;
    };
    let before = rows.len();
    let mut freed = 0;
    while rows.len() > 1 && freed < over {
        freed += rows.pop().map_or(0, |r| size(&r) + 1);
    }
    let kept = rows.len();
    if kept == before {
        return;
    }
    let next = offset + kept as u64;
    obj.insert("has_more".into(), json!(true));
    obj.insert("next_offset".into(), json!(next));
    if obj.get("count").and_then(Value::as_u64) == Some(before as u64) {
        obj.insert("count".into(), json!(kept));
    }
    said.push(format!(
        "this page holds {kept} of {before} `{key}`, pass offset {next} for the rest"
    ));
}

/// Take the middle out of the longest text fields, evenly: every field is held to the same length,
/// the largest one that fits, so one long field does not cost the others anything.
fn cap_text(value: &mut Value, room: usize, floor: usize, said: &mut Vec<String>) {
    let over = size(value).saturating_sub(room);
    if over == 0 {
        return;
    }
    let mut lengths = Vec::new();
    for_each_text(value, "", &mut |_, text| {
        if text.len() > floor {
            // Its length, and how many serialized bytes each of those costs (escapes).
            let written = serde_json::to_string(text).map_or(text.len(), |s| s.len());
            lengths.push((text.len(), written as f64 / text.len() as f64));
        }
    });
    let Some(longest) = lengths.iter().map(|(len, _)| *len).max() else {
        return;
    };
    let freed = |cap: usize| -> usize {
        lengths
            .iter()
            .map(|(len, cost)| (len.saturating_sub(cap) as f64 * cost) as usize)
            .sum()
    };
    let (mut low, mut high) = (floor, longest);
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        // The marker left in each cut field takes a little back.
        if freed(mid) >= over + lengths.len() * 48 {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let cap = low;
    let mut cut: Vec<(String, usize)> = Vec::new();
    for_each_text(value, "", &mut |key, text| {
        if text.len() <= cap {
            return;
        }
        // Half from each end: a note opens with what it is, a log ends with what just happened.
        let head = text.floor_char_boundary(cap / 2);
        let tail = text.ceil_char_boundary(text.len() - cap / 2);
        let gone = tail.saturating_sub(head);
        if gone <= 48 {
            return;
        }
        *text = format!(
            "{}\n…[{gone} characters left out]…\n{}",
            &text[..head],
            &text[tail..]
        );
        cut.push((key.to_string(), gone));
    });
    match cut.as_slice() {
        [] => {}
        [(key, gone)] => said.push(format!("{gone} characters left out of `{key}`")),
        many => {
            let mut keys: Vec<&str> = many.iter().map(|(k, _)| k.as_str()).collect();
            keys.sort_unstable();
            keys.dedup();
            said.push(format!(
                "the middle of {} long text fields was left out ({})",
                many.len(),
                keys.join(", ")
            ));
        }
    }
}

/// Every text field, with the name of the key it sits under.
fn for_each_text(value: &mut Value, key: &str, f: &mut impl FnMut(&str, &mut String)) {
    match value {
        Value::String(text) => f(key, text),
        Value::Array(items) => {
            for item in items {
                for_each_text(item, key, f);
            }
        }
        Value::Object(obj) => {
            for (k, v) in obj.iter_mut() {
                for_each_text(v, k, f);
            }
        }
        _ => {}
    }
}

/// Take rows out of the middle of the biggest lists, keeping the first and the last ones and
/// leaving a row that says how many are gone.
fn drop_rows(value: &mut Value, room: usize, said: &mut Vec<String>) {
    // Each round cuts one list once; a result has only a few worth cutting.
    for _ in 0..8 {
        let over = size(value).saturating_sub(room);
        if over == 0 {
            return;
        }
        let mut best: Option<(usize, Vec<String>, String)> = None;
        biggest_list(value, &mut Vec::new(), "", &mut best);
        let Some((_, path, key)) = best else {
            return;
        };
        let Some(Value::Array(rows)) = at(value, &path) else {
            return;
        };
        // Running totals, so trying each block size stays cheap on a list of thousands.
        let mut totals = vec![0];
        totals.extend(rows.iter().scan(0, |sum, r| {
            *sum += size(r) + 1;
            Some(*sum)
        }));
        let most = rows.len() - 2;
        // Cut from the middle of the list.
        let start_of = |gone: usize| ((rows.len() - gone) / 2).clamp(1, rows.len() - gone - 1);
        let gone = (1..most)
            .find(|&gone| {
                let start = start_of(gone);
                totals[start + gone] - totals[start] >= over + 40
            })
            .unwrap_or(most);
        let start = start_of(gone);
        let before = rows.len();
        rows.splice(
            start..start + gone,
            [json!(format!("… {gone} items left out …"))],
        );
        said.push(format!("{gone} of {before} items left out of `{key}`"));
    }
}

/// The path to the list that takes the most room among those with rows to spare. A list already
/// cut is left alone.
fn biggest_list(
    value: &Value,
    path: &mut Vec<String>,
    key: &str,
    best: &mut Option<(usize, Vec<String>, String)>,
) {
    match value {
        Value::Array(rows) => {
            let cut_already = rows.iter().any(|r| {
                r.as_str()
                    .is_some_and(|s| s.starts_with("… ") && s.ends_with(" items left out …"))
            });
            if rows.len() > 3 && !cut_already && key != "columns" {
                let bytes = size(value);
                if best.as_ref().is_none_or(|(b, ..)| bytes > *b) {
                    *best = Some((bytes, path.clone(), key.to_string()));
                }
            }
            for (i, row) in rows.iter().enumerate() {
                path.push(i.to_string());
                biggest_list(row, path, key, best);
                path.pop();
            }
        }
        Value::Object(obj) => {
            for (k, v) in obj {
                path.push(k.clone());
                biggest_list(v, path, k, best);
                path.pop();
            }
        }
        _ => {}
    }
}

fn at<'a>(value: &'a mut Value, path: &[String]) -> Option<&'a mut Value> {
    path.iter().try_fold(value, |v, step| match v {
        Value::Array(rows) => rows.get_mut(step.parse::<usize>().ok()?),
        Value::Object(obj) => obj.get_mut(step),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUDGET: usize = 12_000;

    fn fitted(value: Value) -> Value {
        let text = fit(value, BUDGET).expect("fits");
        assert!(text.len() <= BUDGET, "{} bytes", text.len());
        serde_json::from_str(&text).expect("still JSON")
    }

    fn row(i: usize) -> Value {
        json!({"id": format!("T-{i}"), "title": "a task with a title of ordinary length", "notes": "x".repeat(300)})
    }

    #[test]
    fn a_paged_list_ends_early_and_says_where_to_go_on() {
        let out = fitted(json!({
            "count": 80, "total": 200, "offset": 20, "has_more": false,
            "tasks": (0..80).map(row).collect::<Vec<_>>(),
        }));
        let rows = out["tasks"].as_array().unwrap();
        assert!(rows.len() > 1 && rows.len() < 80);
        assert_eq!(out["has_more"], json!(true));
        assert_eq!(out["count"], json!(rows.len()));
        assert_eq!(out["next_offset"], json!(20 + rows.len()));
        // The head of the page, unbroken: the next offset skips nothing.
        for (i, r) in rows.iter().enumerate() {
            assert_eq!(r["id"], json!(format!("T-{i}")));
        }
    }

    #[test]
    fn long_text_fields_are_all_kept_in_part() {
        let out = fitted(json!({
            "soul": "s".repeat(2_000),
            "memory": format!("START{}END", "m".repeat(40_000)),
            "preferences": "p".repeat(20_000),
            "heartbeat": "alive",
        }));
        assert_eq!(out["soul"].as_str().unwrap().len(), 2_000);
        assert_eq!(out["heartbeat"], json!("alive"));
        let memory = out["memory"].as_str().unwrap();
        assert!(memory.starts_with("START") && memory.ends_with("END"));
        assert!(memory.contains("characters left out"));
        assert!(out["preferences"].as_str().unwrap().len() > 2_000);
        let note = out["shortened"].as_str().unwrap();
        assert!(
            note.contains("memory") && note.contains("preferences"),
            "{note}"
        );
    }

    #[test]
    fn an_unpaged_list_keeps_both_ends() {
        let out = fitted(
            json!({"events": (0..500).map(|i| json!({"seq": i, "kind": "turn"})).collect::<Vec<_>>()}),
        );
        let rows = out["events"].as_array().unwrap();
        assert_eq!(rows.first().unwrap()["seq"], json!(0));
        assert_eq!(rows.last().unwrap()["seq"], json!(499));
        assert!(
            rows.iter()
                .any(|r| r.as_str().is_some_and(|s| s.contains("left out")))
        );
        assert!(out["shortened"].as_str().unwrap().contains("events"));
    }

    #[test]
    fn text_with_many_escapes_and_wide_characters_still_fits() {
        let out = fitted(json!({"log": "line \"quoted\" é漢\n".repeat(4_000)}));
        assert!(out["log"].as_str().unwrap().len() > 3_000);
    }

    #[test]
    fn a_bare_list_is_cut_and_labelled() {
        let text = fit(json!((0..5_000).collect::<Vec<_>>()), BUDGET).unwrap();
        assert!(text.starts_with("[Shortened to fit:") && text.len() <= BUDGET);
    }

    #[test]
    fn what_cannot_be_shortened_is_left_to_the_caller() {
        let keys: serde_json::Map<String, Value> =
            (0..3_000).map(|i| (format!("key-{i}"), json!(i))).collect();
        assert!(fit(Value::Object(keys), BUDGET).is_none());
    }
}
