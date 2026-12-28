//! One agent, more than one spelling: the name HQ proves for it and writes on its leases, and the
//! shorter name tasks are assigned to it by. Everything that asks "is this mine?" reads both.

/// The marks HQ puts in front of an outside agent's name.
const PROVED_PREFIXES: [&str; 3] = ["pr_", "mcp:connector/", "mcp:tasks/"];

/// Every name `full` answers to: itself first, then the short name, if it has one.
pub fn name_forms(full: &str) -> Vec<String> {
    let mut names = vec![full.to_string()];
    let short = PROVED_PREFIXES
        .iter()
        .find_map(|prefix| full.strip_prefix(prefix));
    if let Some(short) = short.filter(|s| !s.is_empty()) {
        names.push(short.to_string());
    }
    names
}

#[cfg(test)]
mod tests {
    use super::name_forms;

    #[test]
    fn a_proved_name_also_answers_to_its_short_name() {
        assert_eq!(name_forms("pr_builder"), ["pr_builder", "builder"]);
        assert_eq!(
            name_forms("mcp:connector/Test app"),
            ["mcp:connector/Test app", "Test app"]
        );
        assert_eq!(name_forms("builder"), ["builder"]);
        assert_eq!(name_forms("pr_"), ["pr_"]);
    }
}
