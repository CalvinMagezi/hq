//! Per-brand asset resolution — logo/palette/font/reference-doc lookup so
//! generated documents never mix branding across clients.
//!
//! Deliberately independent of `hq-core::config::company::CompanyConfig`:
//! that registry exists for email/budget routing under
//! `Notebooks/Companies/<id>`, an unrelated tree whose entries need not match
//! the brands here. Branding reads straight from the vault convention
//! instead, so a brand doesn't need a company registered to get styled.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::types::ConvertError;

/// A brand discovered in the vault: its slug (used in tool calls and
/// the settings) paired with its `Notebooks/Projects/<dir_name>` directory.
#[derive(Debug, Clone)]
pub struct BrandProject {
    pub slug: String,
    pub dir_name: String,
}

#[derive(Deserialize)]
struct BrandSlugOnly {
    brand: String,
}

/// The note that holds a brand's kit for people, beside its `Assets/`.
const KIT_NOTE: &str = "brand-kit.md";

/// A brand's settings as YAML and the file they came from: the first `yaml` block of
/// `brand-kit.md` that names a `brand`, else `brand.yaml`. The note wins, so changing the kit is
/// editing one note, from any device, and the two can never disagree about what is used.
fn settings(branding_dir: &Path) -> std::io::Result<(String, PathBuf)> {
    let note = branding_dir.join(KIT_NOTE);
    if let Some(block) = fs::read_to_string(&note)
        .ok()
        .and_then(|t| settings_block(&t))
    {
        return Ok((block, note));
    }
    let manifest = branding_dir.join("brand.yaml");
    fs::read_to_string(&manifest).map(|raw| (raw, manifest))
}

fn settings_block(note: &str) -> Option<String> {
    let mut lines = note.lines();
    while let Some(line) = lines.next() {
        let Some(fence) = line.trim_start().strip_prefix("```") else {
            continue;
        };
        let body: Vec<&str> = lines
            .by_ref()
            .take_while(|l| !l.trim_start().starts_with("```"))
            .collect();
        if matches!(fence.trim(), "yaml" | "yml") && body.iter().any(|l| l.starts_with("brand:")) {
            return Some(body.join("\n"));
        }
    }
    None
}

/// Discover every brand registered in the vault: any
/// `Notebooks/Projects/<X>/Branding/` directory. The slug comes from
/// settings' `brand` field when there are any, else the
/// project directory name lowercased. Brands are vault content, not a
/// compiled-in list — registering a new one needs only a new vault folder,
/// no code change or rebuild.
pub fn discover_brands(vault_path: &Path) -> Vec<BrandProject> {
    let mut brands = Vec::new();
    let Ok(entries) = fs::read_dir(vault_path.join("Notebooks/Projects")) else {
        return brands;
    };
    for entry in entries.flatten() {
        let Ok(true) = entry.file_type().map(|t| t.is_dir()) else {
            continue;
        };
        let branding_dir = entry.path().join("Branding");
        if !branding_dir.is_dir() {
            continue;
        }
        let dir_name = entry.file_name().to_string_lossy().into_owned();
        let slug = settings(&branding_dir)
            .ok()
            .and_then(|(raw, _)| serde_yaml::from_str::<BrandSlugOnly>(&raw).ok())
            .map(|b| b.brand)
            .unwrap_or_else(|| dir_name.to_lowercase());
        brands.push(BrandProject { slug, dir_name });
    }
    brands.sort_by(|a, b| a.slug.cmp(&b.slug));
    brands
}

fn unknown_brand_error(vault_path: &Path, brand_slug: &str) -> ConvertError {
    let known: Vec<String> = discover_brands(vault_path)
        .into_iter()
        .map(|b| b.slug)
        .collect();
    let known_str = if known.is_empty() {
        "(none registered yet — add Notebooks/Projects/<Name>/Branding/)".to_string()
    } else {
        known.join(", ")
    };
    ConvertError::Other(format!(
        "unknown brand '{brand_slug}'; known brands: {known_str}"
    ))
}

/// Where a brand's titles sit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TitleAlign {
    #[default]
    Left,
    Center,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct BrandKit {
    pub brand: String,
    /// The name printed in a file's footer. Left out, it is the project folder's name.
    #[serde(default)]
    pub name: String,
    pub primary_color: String,
    #[serde(default)]
    pub secondary_colors: Vec<String>,
    pub font: String,
    #[serde(default)]
    pub logo_light: Option<PathBuf>,
    #[serde(default)]
    pub logo_dark: Option<PathBuf>,
    /// The colour of a thin line under a title. Left out, there is no line.
    #[serde(default)]
    pub title_rule: Option<String>,
    #[serde(default)]
    pub title_align: TitleAlign,
    /// `Branding/Fonts/`, when the kit carries its own font files.
    #[serde(skip)]
    pub font_dir: Option<PathBuf>,
    #[serde(default)]
    pub reference_docx: Option<PathBuf>,
    #[serde(default)]
    pub reference_pptx: Option<PathBuf>,
    /// Points at `prose_lint` rather than restating its style rules.
    #[serde(default = "default_voice_notes")]
    pub voice_notes: String,
}

fn default_voice_notes() -> String {
    "No brand-specific voice override; pass drafts through prose_lint before delivery.".to_string()
}

/// `Notebooks/Projects/<Brand>/Branding` for a known brand slug (matched
/// case-insensitively against the vault's discovered brands).
pub fn branding_dir(vault_path: &Path, brand_slug: &str) -> Result<PathBuf, ConvertError> {
    discover_brands(vault_path)
        .into_iter()
        .find(|b| b.slug.eq_ignore_ascii_case(brand_slug))
        .map(|b| {
            vault_path
                .join("Notebooks/Projects")
                .join(b.dir_name)
                .join("Branding")
        })
        .ok_or_else(|| unknown_brand_error(vault_path, brand_slug))
}

/// Resolve a brand asset against the `Branding/` dir; unset unless it really lives in the vault
/// outside private and dot folders (a brand.yaml is writable by a model).
fn resolve_relative(vault: &Path, base: &Path, path: PathBuf) -> Option<PathBuf> {
    let joined = if path.is_absolute() {
        path
    } else {
        base.join(path)
    };
    let real = fs::canonicalize(joined).ok()?;
    let root = fs::canonicalize(vault).ok()?;
    crate::vault_guard::readable_in_vault(&root, &real).then_some(real)
}

/// The brand a note is for, from its `suite_brand` frontmatter key.
pub fn note_brand(raw: &str) -> Option<String> {
    let (front, _) = crate::note_pdf::split_frontmatter(raw);
    let front: serde_yaml::Value = serde_yaml::from_str(&front?).ok()?;
    let slug = front.get("suite_brand")?.as_str()?.trim();
    (!slug.is_empty()).then(|| slug.to_owned())
}

/// Read a brand's settings (the `yaml` block of `Branding/brand-kit.md`, else
/// `Branding/brand.yaml`), resolving asset paths relative to that `Branding/`
/// directory so the settings themselves stay portable.
pub fn load_brand_kit(vault_path: &Path, brand_slug: &str) -> Result<BrandKit, ConvertError> {
    let dir = branding_dir(vault_path, brand_slug)?;
    let (raw, from) = settings(&dir).map_err(|e| {
        ConvertError::Other(format!(
            "no brand.yaml for '{brand_slug}' at {}, and no yaml block in its {KIT_NOTE}: {e}",
            dir.display()
        ))
    })?;
    let mut kit: BrandKit = serde_yaml::from_str(&raw).map_err(|e| {
        let file = from.file_name().unwrap_or_default().to_string_lossy();
        ConvertError::Other(format!(
            "invalid settings for '{brand_slug}' in {file}: {e}"
        ))
    })?;
    if kit.name.trim().is_empty() {
        kit.name = dir
            .parent()
            .and_then(Path::file_name)
            .map_or_else(|| kit.brand.clone(), |n| n.to_string_lossy().into_owned());
    }
    kit.font_dir =
        resolve_relative(vault_path, &dir, PathBuf::from("Fonts")).filter(|p| p.is_dir());

    kit.logo_light = kit
        .logo_light
        .and_then(|p| resolve_relative(vault_path, &dir, p));
    kit.logo_dark = kit
        .logo_dark
        .and_then(|p| resolve_relative(vault_path, &dir, p));
    kit.reference_docx = kit
        .reference_docx
        .and_then(|p| resolve_relative(vault_path, &dir, p));
    kit.reference_pptx = kit
        .reference_pptx
        .and_then(|p| resolve_relative(vault_path, &dir, p));

    Ok(kit)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_northwind_kit(vault: &Path) {
        let dir = vault.join("Notebooks/Projects/Northwind/Branding");
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        std::fs::write(dir.join("Assets/logo.png"), b"fake-png").unwrap();
        std::fs::write(
            dir.join("brand.yaml"),
            r##"
brand: northwind
primary_color: "#30b040"
secondary_colors: ["#e0f5e3", "#207a2c"]
font: Inter
logo_light: Assets/logo.png
"##,
        )
        .unwrap();
    }

    #[test]
    fn loads_and_resolves_asset_paths_relative_to_branding_dir() {
        let vault = tempfile::tempdir().unwrap();
        write_northwind_kit(vault.path());

        let kit = load_brand_kit(vault.path(), "northwind").unwrap();
        assert_eq!(kit.primary_color, "#30b040");
        assert_eq!(kit.font, "Inter");
        assert_eq!(
            kit.logo_light.unwrap(),
            std::fs::canonicalize(
                vault
                    .path()
                    .join("Notebooks/Projects/Northwind/Branding/Assets/logo.png")
            )
            .unwrap()
        );
    }

    fn kit_with(vault: &Path, yaml_paths: &str) -> BrandKit {
        let dir = vault.join("Notebooks/Projects/Northwind/Branding");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("brand.yaml"),
            format!("brand: northwind\nprimary_color: \"#000000\"\nfont: Inter\n{yaml_paths}\n"),
        )
        .unwrap();
        load_brand_kit(vault, "northwind").unwrap()
    }

    #[test]
    fn asset_paths_into_private_folders_or_outside_the_vault_are_unset() {
        let vault = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        for f in ["_data/shot.png", "_data/ref.docx", "_data/ref.pptx"] {
            std::fs::create_dir_all(vault.path().join("_data")).unwrap();
            std::fs::write(vault.path().join(f), b"x").unwrap();
        }
        std::fs::write(outside.path().join("x.png"), b"x").unwrap();
        std::fs::write(outside.path().join("r.docx"), b"x").unwrap();
        let out = outside.path().display();
        let kit = kit_with(
            vault.path(),
            &format!(
                "logo_light: ../../../../_data/shot.png\nlogo_dark: {out}/x.png\n\
                 reference_docx: ../../../../_data/ref.docx\nreference_pptx: {out}/r.docx"
            ),
        );
        assert!(kit.logo_light.is_none() && kit.logo_dark.is_none());
        assert!(kit.reference_docx.is_none() && kit.reference_pptx.is_none());
        let kit = kit_with(
            vault.path(),
            "logo_light: ../../../../../escape.png\nreference_docx: ../../../../_data/ref.pptx",
        );
        assert!(kit.logo_light.is_none() && kit.reference_docx.is_none());
    }

    #[test]
    fn legitimate_relative_assets_still_resolve() {
        let vault = tempfile::tempdir().unwrap();
        let dir = vault.path().join("Notebooks/Projects/Northwind/Branding");
        std::fs::create_dir_all(dir.join("Assets")).unwrap();
        std::fs::write(dir.join("Assets/logo.png"), b"x").unwrap();
        std::fs::write(dir.join("ref.docx"), b"x").unwrap();
        let kit = kit_with(
            vault.path(),
            "logo_light: Assets/logo.png\nreference_docx: ref.docx",
        );
        assert!(kit.logo_light.is_some() && kit.reference_docx.is_some());
    }

    #[test]
    fn the_kit_note_holds_the_settings_and_wins_over_the_file() {
        let vault = tempfile::tempdir().unwrap();
        write_northwind_kit(vault.path());
        let dir = vault.path().join("Notebooks/Projects/Northwind/Branding");
        assert_eq!(
            load_brand_kit(vault.path(), "northwind").unwrap().name,
            "Northwind"
        );
        let note = |yaml: &str| {
            let text =
                format!("# Kit\n\n```yaml\nother: 1\n```\n\n```yaml\n{yaml}\n```\n\nMore.\n");
            std::fs::write(dir.join("brand-kit.md"), text).unwrap();
        };
        note(
            "brand: northwind\nname: Northwind Ltd\nprimary_color: \"#0b6e4f\"\nfont: Poppins\ntitle_rule: \"#d9a441\"\ntitle_align: center\nlogo_light: Assets/logo.png",
        );
        std::fs::create_dir_all(dir.join("Fonts")).unwrap();
        let kit = load_brand_kit(vault.path(), "northwind").unwrap();
        assert_eq!(
            (kit.name.as_str(), kit.primary_color.as_str()),
            ("Northwind Ltd", "#0b6e4f")
        );
        assert_eq!(kit.title_align, TitleAlign::Center);
        assert!(kit.title_rule.is_some() && kit.logo_light.is_some() && kit.font_dir.is_some());

        std::fs::remove_file(dir.join("brand.yaml")).unwrap();
        assert!(
            load_brand_kit(vault.path(), "northwind").is_ok(),
            "the note is enough"
        );
        note("brand: northwind\nfont: 3: 4");
        let err = load_brand_kit(vault.path(), "Northwind")
            .unwrap_err()
            .to_string();
        assert!(err.contains("brand-kit.md"), "{err}");
    }

    #[test]
    fn unknown_brand_is_rejected() {
        let vault = tempfile::tempdir().unwrap();
        let err = load_brand_kit(vault.path(), "acme").unwrap_err();
        assert!(err.to_string().contains("unknown brand"));
    }

    #[test]
    fn missing_manifest_is_a_clear_error_not_a_panic() {
        let vault = tempfile::tempdir().unwrap();
        // A brand is "known" once its Branding/ dir exists, even before it
        // has a brand.yaml manifest (see BrandAssetsAddTool, which creates
        // this dir on a brand's first uploaded asset).
        std::fs::create_dir_all(
            vault
                .path()
                .join("Notebooks/Projects/ExampleProject/Branding"),
        )
        .unwrap();
        let err = load_brand_kit(vault.path(), "exampleproject").unwrap_err();
        assert!(err.to_string().contains("no brand.yaml"));
    }
}
