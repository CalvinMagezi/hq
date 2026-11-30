//! Customer names and amounts must have no code path to a model, an index or a sync layer. The
//! cheapest proof is that this crate cannot name them: its manifest is an allowlist, so a new
//! dependency, a rename or a target-specific table fails here until someone argues for it.

const ALLOWED: &[(&str, &[&str])] = &[
    ("dependencies", &["chrono"]),
    ("dev-dependencies", &["rand", "tempfile"]),
];

/// Everything in the manifest that is not on the allowlist.
fn violations(manifest: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut allowed: Option<&[&str]> = None;
    for raw in manifest.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[') {
            let name = name.trim_end_matches(']').trim();
            allowed = ALLOWED.iter().find(|(n, _)| *n == name).map(|(_, a)| *a);
            let dep_table = name.contains("dependencies") || name.starts_with("patch");
            if dep_table && allowed.is_none() {
                found.push(format!("table [{name}]"));
            }
            continue;
        }
        let Some(allowed) = allowed else { continue };
        let key = line
            .split(['=', '.', ' '])
            .next()
            .unwrap_or("")
            .trim_matches('"');
        if !allowed.contains(&key) {
            found.push(format!("dependency {key}"));
        }
        if line.contains("package") {
            found.push(format!("rename in `{line}`"));
        }
    }
    found
}

#[test]
fn manifest_has_no_path_to_a_model_or_the_network() {
    let found = violations(include_str!("../Cargo.toml"));
    assert!(found.is_empty(), "{found:?}");
}

#[test]
fn the_check_catches_a_rename_a_new_crate_and_a_target_table() {
    let ok = "[dependencies]\nchrono = { workspace = true }\n[dev-dependencies]\ntempfile = { workspace = true }\n";
    assert!(violations(ok).is_empty());
    for bad in [
        "[dependencies]\nllm = { package = \"hq-llm\", workspace = true }\n",
        "[dependencies]\nchrono = { workspace = true }\nreqwest = \"0.12\"\n",
        "[dependencies]\nrusqlite = { workspace = true }\n",
        "[dev-dependencies]\nrand = { workspace = true }\nhq-db = { workspace = true }\n",
        "[target.'cfg(unix)'.dependencies]\nlibc = \"0.2\"\n",
        "[dependencies.reqwest]\nversion = \"0.12\"\n",
        "[dependencies]\nchrono.package = \"hq-llm\"\n",
        "[build-dependencies]\ncc = \"1\"\n",
    ] {
        assert!(!violations(bad).is_empty(), "{bad}");
    }
}
