//! The two things a note can say about itself that make it easier to find: the questions it
//! answers and a one-line summary. The write tools take them and remind when they are missing.

use std::collections::HashMap;

use serde_json::Value;

const TIP: &str = "Give a note `answers` (a few questions it answers) and a one-line `summary`, so \
                   a search for those questions finds it.";

/// Put the `answers` and `summary` of a write call into the note's properties.
pub(crate) fn take(args: &Value, frontmatter: &mut HashMap<String, serde_yaml::Value>) {
    let answers = hq_tool_api::util::arg_str_list(args, "answers");
    if !answers.is_empty() {
        let list = answers.into_iter().map(serde_yaml::Value::String).collect();
        frontmatter.insert("answers".into(), serde_yaml::Value::Sequence(list));
    }
    if let Some(summary) = args
        .get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        frontmatter.insert(
            "summary".into(),
            serde_yaml::Value::String(summary.to_string()),
        );
    }
}

/// The reminder for a knowledge note that lists no questions and has no summary.
pub(crate) fn tip(
    path: &str,
    frontmatter: &HashMap<String, serde_yaml::Value>,
    content: &str,
) -> Option<&'static str> {
    let listed = content.lines().any(|l| {
        l.trim_start_matches('#')
            .trim()
            .eq_ignore_ascii_case("answers these questions")
    });
    let has_answers = frontmatter.contains_key("answers") || listed;
    let wanted = path.starts_with("Notebooks/") && !hq_db::search::is_background(path);
    (wanted && !(has_answers && frontmatter.contains_key("summary"))).then_some(TIP)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_a_call_says_lands_in_the_properties_and_silences_the_reminder() {
        let mut front = HashMap::new();
        assert!(tip("Notebooks/a.md", &front, "text").is_some());
        assert!(tip("_system/a.md", &front, "text").is_none());
        take(
            &json!({ "answers": ["Who mends the roof?"], "summary": " The roof. " }),
            &mut front,
        );
        assert_eq!(front["summary"], serde_yaml::Value::from("The roof."));
        assert!(tip("Notebooks/a.md", &front, "text").is_none());
        front.remove("answers");
        assert!(
            tip(
                "Notebooks/a.md",
                &front,
                "## Answers these questions\n- Who?\n"
            )
            .is_none()
        );
    }
}
