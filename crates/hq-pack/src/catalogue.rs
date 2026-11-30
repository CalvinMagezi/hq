//! The base sentences, so an override is checked against the real keys and placeholders.

use std::collections::BTreeMap;
use std::sync::OnceLock;

const CATALOGUE: &str = include_str!("../../../apps/strings/en.yaml");

/// A catalogue entry: one sentence, or a map of plural forms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BaseEntry {
    /// `args`: placeholders in order of first use, the order `scripts/strings/build.ts` numbers them.
    Sentence { args: Vec<String> },
    /// `args` follow the `other` form first, then any name only another form uses.
    Plural {
        forms: Vec<String>,
        args: Vec<String>,
        /// Placeholder names of each form, same order as `forms`.
        form_args: Vec<Vec<String>>,
    },
}

impl BaseEntry {
    pub fn args(&self) -> &[String] {
        match self {
            Self::Sentence { args } | Self::Plural { args, .. } => args,
        }
    }
}

/// Placeholder names (`{name}`) in order of first use, each once. Mirrors the build script's regex
/// `\{([a-z][a-z0-9_]*)\}`.
pub fn placeholders(s: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let start = i + 1;
            let mut j = start;
            if j < bytes.len() && bytes[j].is_ascii_lowercase() {
                j += 1;
                while j < bytes.len()
                    && (bytes[j].is_ascii_lowercase()
                        || bytes[j].is_ascii_digit()
                        || bytes[j] == b'_')
                {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'}' {
                    let name = &s[start..j];
                    if !out.iter().any(|n| n == name) {
                        out.push(name.to_string());
                    }
                    i = j + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

fn parse(text: &str) -> BTreeMap<String, BaseEntry> {
    let Ok(raw) = serde_yaml::from_str::<BTreeMap<String, serde_yaml::Value>>(text) else {
        return BTreeMap::new();
    };
    let mut out = BTreeMap::new();
    for (key, value) in raw {
        match value {
            serde_yaml::Value::String(s) => {
                out.insert(
                    key,
                    BaseEntry::Sentence {
                        args: placeholders(&s),
                    },
                );
            }
            serde_yaml::Value::Mapping(map) => {
                let mut forms = Vec::new();
                let mut form_args = Vec::new();
                for (form, text) in map {
                    if let (serde_yaml::Value::String(form), serde_yaml::Value::String(text)) =
                        (form, text)
                    {
                        forms.push(form);
                        form_args.push(placeholders(&text));
                    }
                }
                let mut args: Vec<String> = Vec::new();
                let other = forms.iter().position(|f| f == "other");
                let order = other
                    .into_iter()
                    .chain((0..forms.len()).filter(|i| Some(*i) != other));
                for i in order {
                    for name in &form_args[i] {
                        if !args.contains(name) {
                            args.push(name.clone());
                        }
                    }
                }
                out.insert(
                    key,
                    BaseEntry::Plural {
                        forms,
                        args,
                        form_args,
                    },
                );
            }
            _ => {}
        }
    }
    out
}

/// The English catalogue, parsed once. If the embedded file ever fails to parse this is empty, so
/// every override is refused as unknown: a safe failure, and a test keeps it from happening.
pub fn catalogue() -> &'static BTreeMap<String, BaseEntry> {
    static CELL: OnceLock<BTreeMap<String, BaseEntry>> = OnceLock::new();
    CELL.get_or_init(|| parse(CATALOGUE))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_embedded_catalogue_parses() {
        assert!(catalogue().len() > 1000, "got {}", catalogue().len());
        assert!(matches!(
            catalogue().get("state_connected"),
            Some(BaseEntry::Sentence { .. })
        ));
    }

    #[test]
    fn placeholders_follow_the_build_script() {
        assert_eq!(placeholders("{b} and {a} and {b}"), ["b", "a"]);
        assert_eq!(placeholders("{Bad} {1x} {} {open"), Vec::<String>::new());
        assert_eq!(placeholders("{{name}}"), ["name"]);
    }

    #[test]
    fn every_plural_has_other_and_forms_share_one_order() {
        for (key, entry) in catalogue() {
            if let BaseEntry::Plural {
                forms,
                form_args,
                args,
            } = entry
            {
                assert!(forms.iter().any(|f| f == "other"), "{key}: no other form");
                for fa in form_args {
                    let positions: Vec<usize> = fa
                        .iter()
                        .filter_map(|n| args.iter().position(|a| a == n))
                        .collect();
                    assert!(
                        positions.windows(2).all(|w| w[0] < w[1]),
                        "{key}: forms disagree on order"
                    );
                }
            }
        }
    }
}
