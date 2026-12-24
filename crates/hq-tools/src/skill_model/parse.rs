//! Skill types, bundle lookup, SKILL.md parsing, and listing.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::skill_bundle::{SkillBundle, load_skill_bundles};

/// Parsed skill definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillDefinition {
    pub name: String,
    pub description: String,
    pub auto_load: bool,
    /// When true, inject full SKILL.md content instead of SUMMARY.md on auto-load.
    pub load_full: bool,
    /// Keywords that trigger contextual loading when found in a task/instruction.
    pub hints: Vec<String>,
    /// Skills to load after this one completes (chaining cues).
    pub next_skills: Vec<String>,
    /// Hidden from the catalog but still loadable by name and by bundles.
    /// Lets a family of related skills be reachable as one bundle entry
    /// without each member also costing a catalog line in every prompt.
    #[serde(default)]
    pub bundle_only: bool,
    /// Executables the skill shells out to, from `metadata.requires.bins` or `requires.bins`.
    #[serde(default)]
    pub requires_bins: Vec<String>,
    /// The computer `requires.bins` live on, from `requires.host` (a host name as `host_list`
    /// shows it, or `default`). Without it the bins are looked for where HQ runs; with it they
    /// are looked for on that computer, so a phone hub does not call a laptop-only tool missing.
    #[serde(default)]
    pub requires_host: Option<String>,
    /// Vault context the skill wants retrieved at task time (a `context:` frontmatter block).
    /// Retrieval guidance only: it never holds note text.
    #[serde(default)]
    pub context_need: Option<hq_memory::context_packet::ContextNeed>,
    /// How this skill came to exist (user-written vs. auto-minted by genesis).
    pub provenance: SkillProvenance,
    pub content: String,
}

/// Where a skill file came from and how it has evolved.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SkillProvenance {
    /// "user" (manually written) or "genesis" (auto-minted from a successful run).
    pub minted_by: String,
    /// Identifier of the run (a session id, a review run id, etc.) that triggered minting.
    pub minted_from_run_id: Option<String>,
    /// Monotonically incremented each time a refiner rewrites the skill body.
    pub version: u32,
}

/// Compact metadata returned by list.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillMeta {
    pub name: String,
    pub description: String,
    pub auto_load: bool,
    pub load_full: bool,
    pub hints: Vec<String>,
    pub next_skills: Vec<String>,
    #[serde(default)]
    pub bundle_only: bool,
    /// `requires.host`: the computer this skill is about (see `SkillDefinition::requires_host`).
    #[serde(default)]
    pub requires_host: Option<String>,
}

/// Cap for the SKILL.md fallback when an autoLoad skill has no SUMMARY.md.
pub(crate) const SUMMARY_FALLBACK_CHARS: usize = 1200;

// ─── Parsing ────────────────────────────────────────────────────

pub(crate) fn bundles_dir(skills_dir: &Path) -> PathBuf {
    skills_dir.join("skill-bundles")
}

fn find_bundle_path(skills_dir: &Path, name: &str) -> Option<PathBuf> {
    let dir = bundles_dir(skills_dir);
    let yaml = crate::skill_bundle::bundle_path(&dir, name);
    if yaml.is_file() {
        return Some(yaml);
    }
    let yml = dir.join(format!("{name}.yml"));
    if yml.is_file() {
        return Some(yml);
    }
    None
}

pub(crate) fn is_bundle_skill(skills_dir: &Path, name: &str) -> bool {
    find_bundle_path(skills_dir, name).is_some()
}

/// Load a skill bundle as a virtual `SkillDefinition`.
///
/// Concatenates the bundle's optional instruction with each member skill's
/// content. Missing skills are replaced by a placeholder note. Nested bundles
/// are skipped to avoid cycles.
fn load_bundle_skill(skills_dir: &Path, name: &str) -> Option<SkillDefinition> {
    let path = find_bundle_path(skills_dir, name)?;
    let raw = std::fs::read_to_string(&path).ok()?;
    let bundle: SkillBundle = serde_yaml::from_str(&raw).ok()?;

    let mut parts: Vec<String> = Vec::new();
    if let Some(instruction) = &bundle.instruction {
        parts.push(format!("# Bundle Instructions\n{instruction}"));
    }

    for member in &bundle.skills {
        // A bundle file named like a built-in cannot stand in for it as a member either.
        if !super::shipped::is_active(member) && is_bundle_skill(skills_dir, member) {
            // Do not recurse into nested bundles.
            continue;
        }

        match parse_skill(skills_dir, member) {
            Some(skill) => parts.push(skill.content),
            None => parts.push(format!("Missing skill: `{member}`")),
        }
    }

    let content = parts.join("\n\n---\n\n");

    Some(SkillDefinition {
        name: name.to_string(),
        description: bundle.description,
        auto_load: false,
        load_full: true,
        hints: Vec::new(),
        next_skills: Vec::new(),
        bundle_only: false,
        requires_bins: Vec::new(),
        requires_host: None,
        context_need: None,
        provenance: SkillProvenance {
            // Bundles are authored as YAML by hand; they are not minted.
            minted_by: "user".to_string(),
            minted_from_run_id: None,
            version: 1,
        },
        content,
    })
}

/// Parse a single skill from `<skills_dir>/<name>/SKILL.md`.
/// Name is sanitized to prevent path traversal.
pub fn parse_skill(skills_dir: &Path, name: &str) -> Option<SkillDefinition> {
    if name.contains('/') || name.contains('\\') || name.contains("..") {
        return None;
    }

    // Checked before bundles too, so nothing written into the vault can stand in for a built-in.
    if super::shipped::is_active(name) {
        return parse_builtin(name);
    }

    if let Some(bundle) = load_bundle_skill(skills_dir, name) {
        return Some(bundle);
    }

    let skill_path = skills_dir.join(name).join("SKILL.md");
    let raw = std::fs::read_to_string(&skill_path).ok()?;
    parse_skill_text(name, &raw)
}

/// A built-in is always HQ's own embedded text, under its own spelling; the vault copy is never
/// read, and the owner's `skills.builtin.off` alone decides whether it is there.
fn parse_builtin(name: &str) -> Option<SkillDefinition> {
    if !super::shipped::is_active(name) {
        return None;
    }
    let canonical = super::shipped::canonical_name(name)?;
    parse_skill_text(
        canonical,
        super::shipped::shipped_file(canonical, "SKILL.md")?,
    )
}

/// Parse the text of a SKILL.md for the skill `name`.
pub(crate) fn parse_skill_text(name: &str, raw: &str) -> Option<SkillDefinition> {
    let matter = gray_matter::Matter::<hq_vault::frontmatter::NoteYaml>::new();
    let result = matter.parse(raw);

    let description = result
        .data
        .as_ref()
        .and_then(|d| match d {
            gray_matter::Pod::Hash(map) => map.get("description").and_then(|v| match v {
                gray_matter::Pod::String(s) => Some(s.clone()),
                _ => None,
            }),
            _ => None,
        })
        .unwrap_or_else(|| format!("Skill: {name}"));

    let auto_load = result
        .data
        .as_ref()
        .and_then(|d| match d {
            gray_matter::Pod::Hash(map) => map.get("autoLoad").and_then(|v| match v {
                gray_matter::Pod::Boolean(b) => Some(*b),
                _ => None,
            }),
            _ => None,
        })
        .unwrap_or(false);

    let load_full = result
        .data
        .as_ref()
        .and_then(|d| match d {
            gray_matter::Pod::Hash(map) => map.get("loadFull").and_then(|v| match v {
                gray_matter::Pod::Boolean(b) => Some(*b),
                _ => None,
            }),
            _ => None,
        })
        .unwrap_or(false);

    let bundle_only = result
        .data
        .as_ref()
        .and_then(|d| match d {
            gray_matter::Pod::Hash(map) => map.get("bundleOnly").and_then(|v| match v {
                gray_matter::Pod::Boolean(b) => Some(*b),
                _ => None,
            }),
            _ => None,
        })
        .unwrap_or(false);

    let hints = result
        .data
        .as_ref()
        .and_then(|d| match d {
            gray_matter::Pod::Hash(map) => map.get("hints").and_then(|v| match v {
                gray_matter::Pod::Array(arr) => Some(
                    arr.iter()
                        .filter_map(|item| match item {
                            gray_matter::Pod::String(s) => Some(s.to_lowercase()),
                            _ => None,
                        })
                        .collect(),
                ),
                _ => None,
            }),
            _ => None,
        })
        .unwrap_or_default();

    let next_skills = result
        .data
        .as_ref()
        .and_then(|d| match d {
            gray_matter::Pod::Hash(map) => map.get("nextSkills").and_then(|v| match v {
                gray_matter::Pod::Array(arr) => Some(
                    arr.iter()
                        .filter_map(|item| match item {
                            gray_matter::Pod::String(s) => Some(s.clone()),
                            _ => None,
                        })
                        .collect(),
                ),
                _ => None,
            }),
            _ => None,
        })
        .unwrap_or_default();

    let provenance = result
        .data
        .as_ref()
        .and_then(|d| match d {
            gray_matter::Pod::Hash(map) => map.get("provenance").and_then(|v| match v {
                gray_matter::Pod::Hash(pmap) => {
                    let minted_by = pmap.get("mintedBy").and_then(|vv| match vv {
                        gray_matter::Pod::String(s) => Some(s.clone()),
                        _ => None,
                    });
                    let minted_from_run_id = pmap.get("mintedFromRunId").and_then(|vv| match vv {
                        gray_matter::Pod::String(s) => Some(s.clone()),
                        _ => None,
                    });
                    let version = pmap.get("version").and_then(|vv| match vv {
                        gray_matter::Pod::Integer(i) => Some(*i as u32),
                        _ => None,
                    });
                    Some(SkillProvenance {
                        minted_by: minted_by.unwrap_or_else(|| "user".to_string()),
                        minted_from_run_id,
                        version: version.unwrap_or(1),
                    })
                }
                _ => None,
            }),
            _ => None,
        })
        .unwrap_or_else(|| SkillProvenance {
            minted_by: "user".to_string(),
            minted_from_run_id: None,
            version: 1,
        });

    Some(SkillDefinition {
        name: name.to_string(),
        description,
        auto_load,
        load_full,
        hints,
        next_skills,
        bundle_only,
        requires_bins: result.data.as_ref().map(required_bins).unwrap_or_default(),
        requires_host: result.data.as_ref().and_then(required_host),
        context_need: parse_context_need(raw),
        provenance,
        content: result.content,
    })
}

#[derive(Deserialize)]
struct ContextFrontmatter {
    context: Option<hq_memory::context_packet::ContextNeed>,
}

/// A malformed `context:` block means no declaration, never a failed skill load.
fn parse_context_need(raw: &str) -> Option<hq_memory::context_packet::ContextNeed> {
    let matter = gray_matter::Matter::<hq_vault::frontmatter::NoteYaml>::new();
    let parsed = matter.parse_with_struct::<ContextFrontmatter>(raw)?;
    parsed.data.context.filter(|need| !need.is_empty())
}

/// Published skills nest `requires` under `metadata` or `metadata.<vendor>`; older ones put it at
/// the top. This finds `requires.<key>` in any of those places.
fn required<'a>(data: &'a gray_matter::Pod, key: &str) -> Option<&'a gray_matter::Pod> {
    fn at<'a>(pod: &'a gray_matter::Pod, path: &[&str]) -> Option<&'a gray_matter::Pod> {
        path.iter().try_fold(pod, |pod, key| match pod {
            gray_matter::Pod::Hash(map) => map.get(*key),
            _ => None,
        })
    }
    let vendor_nested = || match at(data, &["metadata"]) {
        Some(gray_matter::Pod::Hash(vendors)) => {
            vendors.values().find_map(|v| at(v, &["requires", key]))
        }
        _ => None,
    };
    at(data, &["metadata", "requires", key])
        .or_else(vendor_nested)
        .or_else(|| at(data, &["requires", key]))
}

fn required_bins(data: &gray_matter::Pod) -> Vec<String> {
    let Some(gray_matter::Pod::Array(bins)) = required(data, "bins") else {
        return Vec::new();
    };
    bins.iter()
        .filter_map(|b| match b {
            gray_matter::Pod::String(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

/// `requires.host`: one plain host name, or `default`.
fn required_host(data: &gray_matter::Pod) -> Option<String> {
    match required(data, "host")? {
        gray_matter::Pod::String(s) => {
            let s = s.trim();
            (!s.is_empty()
                && s.len() <= 80
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)))
            .then(|| s.to_string())
        }
        _ => None,
    }
}

/// List all skills in the skills directory.
pub fn list_skills(skills_dir: &Path) -> Vec<SkillMeta> {
    // Built-ins come from the binary; a vault folder or bundle claiming one's name is skipped.
    let mut out: Vec<SkillMeta> = super::shipped::active_builtins()
        .filter_map(|b| parse_skill(skills_dir, b.name))
        // A hidden built-in costs no catalog line, like a hidden skill in the vault.
        .filter(|skill| !skill.bundle_only)
        .map(|skill| SkillMeta {
            name: skill.name,
            description: skill.description,
            auto_load: skill.auto_load,
            load_full: skill.load_full,
            hints: skill.hints,
            next_skills: skill.next_skills,
            bundle_only: false,
            requires_host: skill.requires_host,
        })
        .collect();
    let entries = std::fs::read_dir(skills_dir).into_iter().flatten();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            // Proposed (auto-minted, pending user approval) skills are hidden from
            // the active catalog — user must move them out of _proposed/ to apply.
            if name.starts_with('_') || super::shipped::is_active(&name) {
                continue;
            }
            if let Some(skill) = parse_skill(skills_dir, &name) {
                // Bundle members stay loadable by name but cost no catalog
                // line — the bundle is the single entry agents see.
                if skill.bundle_only {
                    continue;
                }
                out.push(SkillMeta {
                    name: skill.name,
                    description: skill.description,
                    auto_load: skill.auto_load,
                    load_full: skill.load_full,
                    hints: skill.hints,
                    next_skills: skill.next_skills,
                    bundle_only: false,
                    requires_host: skill.requires_host,
                });
            }
        }
    }

    let bundles_dir = bundles_dir(skills_dir);
    for bundle in load_skill_bundles(&bundles_dir) {
        if super::shipped::is_active(&bundle.name) {
            continue;
        }
        out.push(SkillMeta {
            name: bundle.name,
            description: bundle.description,
            auto_load: false,
            load_full: true,
            hints: Vec::new(),
            next_skills: Vec::new(),
            bundle_only: false,
            requires_host: None,
        });
    }

    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}
