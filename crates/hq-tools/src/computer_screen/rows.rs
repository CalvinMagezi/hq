//! A row of `computers` as a model reads it: times as times of day, and what a lock means.

use chrono::{Local, TimeZone};
use serde_json::{Value, json};

const LOCKED: &str = "Locked. Only the owner can unlock it, from the Screen page.";

pub(super) fn plain(mut row: Value) -> Value {
    if let Some(unlocks) = row.get_mut("unlocks").and_then(Value::as_array_mut) {
        for unlock in unlocks {
            let when = unlock["at"]
                .as_i64()
                .and_then(|at| Local.timestamp_opt(at, 0).single());
            if let Some(when) = when {
                unlock["at"] = json!(when.format("%Y-%m-%d %H:%M %:z").to_string());
            }
        }
    }
    if row["locked"] == true && row.get("note").is_none() {
        row["note"] = json!(LOCKED);
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unlock_reads_as_a_time_and_a_lock_says_who_can_open_it() {
        let row =
            plain(json!({"locked": true, "unlocks": [{"at": 1_800_000_000, "from": "phone"}]}));
        let at = row["unlocks"][0]["at"].as_str().unwrap_or_default();
        assert!(at.starts_with("2027-01-1"), "{at}");
        assert_eq!(row["note"], LOCKED);
    }

    #[test]
    fn a_row_keeps_its_own_note_and_an_open_screen_gets_none() {
        assert_eq!(plain(json!({"locked": true, "note": "x"}))["note"], "x");
        assert!(plain(json!({"locked": false})).get("note").is_none());
    }
}
