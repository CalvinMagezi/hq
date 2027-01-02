//! The one rule for "has the person done this": the chips, the weekly report and the never-tried
//! list all ask it, so they cannot disagree.

use super::catalog;

/// A way the owner's sessions used a tool: its name and the tag stored with the calls, if any.
pub type Recorded = (String, Option<String>);

/// What the records settle about one capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Used,
    /// Only calls from before HQ noted what a call did could be it.
    Unknown,
    Never,
}

/// Whether a call of `tool` tagged `operation` counts for any of `entries` (`tool` or `tool=tag`).
/// Calls that did nothing are never read from the database, so no entry has to exclude them.
pub fn counts(entries: &[String], tool: &str, operation: Option<&str>) -> bool {
    entries.iter().any(|entry| match entry.split_once('=') {
        None => entry == tool,
        Some((name, tag)) => {
            name == tool && operation.is_some_and(|op| op.split(',').any(|t| t == tag))
        }
    })
}

pub fn of(entries: &[String], recorded: &[Recorded]) -> Use {
    if recorded
        .iter()
        .any(|(tool, op)| counts(entries, tool, op.as_deref()))
    {
        return Use::Used;
    }
    let untagged = |name: &str| {
        recorded
            .iter()
            .any(|(tool, op)| tool == name && op.is_none())
    };
    if entries
        .iter()
        .any(|e| e.split_once('=').is_some_and(|(name, _)| untagged(name)))
    {
        Use::Unknown
    } else {
        Use::Never
    }
}

/// What the owner's own sessions have ever done with the catalog's tools.
pub fn used_tools(db: &hq_db::Database) -> Vec<Recorded> {
    let mut tools: Vec<(&str, bool)> = catalog()
        .iter()
        .flat_map(|c| c.counted())
        .map(|e| match e.split_once('=') {
            Some((tool, _)) => (tool, true),
            None => (e.as_str(), false),
        })
        .collect();
    tools.sort_unstable();
    tools.dedup();
    db.with_conn(|c| hq_db::adoption::owner_has_used(c, &tools))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(e: &[&str]) -> Vec<String> {
        e.iter().map(|s| s.to_string()).collect()
    }

    fn rec(tool: &str, op: Option<&str>) -> Recorded {
        (tool.into(), op.map(Into::into))
    }

    #[test]
    fn a_tag_counts_only_for_its_own_entry_and_an_old_row_is_unknown() {
        let sheet = entries(&["office_create=sheet"]);
        let deck = entries(&["office_create=slides"]);
        let made = [rec("office_create", Some("sheet,template"))];
        assert_eq!(of(&sheet, &made), Use::Used);
        assert_eq!(of(&deck, &made), Use::Never);
        assert_eq!(of(&sheet, &[rec("office_create", None)]), Use::Unknown);
        // A single-purpose tool needs no tag, old row or new.
        let plain = entries(&["web_search"]);
        assert_eq!(of(&plain, &[rec("web_search", None)]), Use::Used);
        // Old evidence does not hide new evidence.
        let both = [
            rec("office_create", None),
            rec("office_create", Some("slides")),
        ];
        assert_eq!(of(&deck, &both), Use::Used);
    }
}
