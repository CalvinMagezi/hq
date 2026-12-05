//! People notes: who a note is about, where a fact came from, and the label a note carries.
//!
//! HQ talks only to its owner, so nothing here decides who may read what. A note's label is
//! still read where the owner's own files leave the machine (`hq_relay::turn_files`).

/// Vault folder whose `<slug>/` subfolders belong to one person each.
pub const PEOPLE_DIR: &str = "Notebooks/People";

/// Stable lowercase slug that names a person in labels and folder names.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PersonId(String);

impl PersonId {
    pub fn from_name(name: &str) -> Self {
        let slug: String = name
            .trim()
            .to_lowercase()
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '-' })
            .collect();
        Self(slug.trim_matches('-').to_string())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvenanceKind {
    Config,
    Platform,
    Vault,
    UserStated,
    Quoted,
    Inferred,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Provenance {
    pub kind: ProvenanceKind,
    pub reference: String,
}

impl Provenance {
    pub fn new(kind: ProvenanceKind, reference: impl Into<String>) -> Self {
        Self {
            kind,
            reference: reference.into(),
        }
    }

    /// Only operator config, the platform itself and the vault are authoritative.
    pub fn is_authoritative(&self) -> bool {
        matches!(
            self.kind,
            ProvenanceKind::Config | ProvenanceKind::Platform | ProvenanceKind::Vault
        )
    }
}

/// A statement about a person with its source; `verified` is derived from the
/// provenance, never set by the caller, so an assumption cannot pass as a fact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fact {
    pub text: String,
    pub provenance: Provenance,
    pub verified: bool,
}

impl Fact {
    pub fn new(text: impl Into<String>, provenance: Provenance) -> Self {
        let verified = provenance.is_authoritative();
        Self {
            text: text.into(),
            provenance,
            verified,
        }
    }
}

/// Vault folder whose `<slug>/` subfolders belong to one person each.
fn folder_owner(path: &str) -> Option<PersonId> {
    let rest = path.strip_prefix(PEOPLE_DIR)?.strip_prefix('/')?;
    let (slug, _) = rest.split_once('/')?;
    Some(PersonId::from_name(slug))
}

/// Who may see a piece of context, from its frontmatter and location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Label {
    Public,
    Shared,
    Private(Vec<PersonId>),
    /// No marker at all; treated as owner-only.
    Unmarked,
}

impl Label {
    /// `people` wins over `visibility`, and the people folder wins over both,
    /// so the most restrictive marker applies.
    pub fn classify(path: &str, visibility: Option<&str>, people: &[String]) -> Self {
        let named: Vec<PersonId> = people.iter().map(|p| PersonId::from_name(p)).collect();
        if !named.is_empty() {
            return Label::Private(named);
        }
        if let Some(owner) = folder_owner(path) {
            return Label::Private(vec![owner]);
        }
        match visibility.map(|v| v.trim().to_lowercase()).as_deref() {
            Some("public") => Label::Public,
            Some("shared") => Label::Shared,
            _ => Label::Unmarked,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn private_to(name: &str) -> Label {
        Label::Private(vec![PersonId::from_name(name)])
    }

    #[test]
    fn labels_take_the_most_restrictive_marker() {
        let named = vec!["Bob".to_string()];
        assert_eq!(
            Label::classify("Notebooks/Plain.md", Some("public"), &named),
            private_to("Bob")
        );
        assert_eq!(
            Label::classify("Notebooks/People/carol/x.md", Some("public"), &[]),
            private_to("carol")
        );
        assert_eq!(
            Label::classify("Notebooks/Plain.md", Some("public"), &[]),
            Label::Public
        );
        assert_eq!(
            Label::classify("Notebooks/Plain.md", Some("shared"), &[]),
            Label::Shared
        );
        assert_eq!(
            Label::classify("Notebooks/Plain.md", None, &[]),
            Label::Unmarked
        );
    }

    #[test]
    fn quoted_and_stated_facts_are_never_verified() {
        for kind in [
            ProvenanceKind::UserStated,
            ProvenanceKind::Quoted,
            ProvenanceKind::Inferred,
        ] {
            assert!(!Fact::new("x", Provenance::new(kind, "r")).verified);
        }
        assert!(Fact::new("x", Provenance::new(ProvenanceKind::Vault, "r")).verified);
    }
}
