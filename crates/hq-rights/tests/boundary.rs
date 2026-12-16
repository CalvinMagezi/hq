//! Customer names must have no path to a model, the network, an agent, a tool, the web server or a
//! relay. The manifest is an allowlist, so a new dependency, a rename or a target-specific table
//! fails here until someone argues for it.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

const ALLOWED: &[(&str, &[&str])] = &[
    (
        "dependencies",
        &["hq-books", "rusqlite", "serde", "serde_json", "thiserror"],
    ),
    (
        "dev-dependencies",
        &["hq-backup", "hq-db", "sha2", "tempfile"],
    ),
];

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

/// Crates that can reach the network, an async runtime or a model. Exact names; the families
/// below are matched by prefix.
const FORBIDDEN: &[&str] = &[
    "reqwest",
    "hyper",
    "tokio",
    "ureq",
    "async-openai",
    "hq-llm",
    "hq-memory",
    "hq-agent",
    "hq-acp",
    "hq-tools",
    "hq-tool-api",
    "hq-mcp",
    "hq-web",
    "hq-relay",
    "hq-bridge",
    "hq-daemon",
    "hq-cli",
    "hq-core",
    "hq-db",
    "hq-backup",
];
const FORBIDDEN_PREFIXES: &[&str] = &["reqwest-", "hyper-", "tokio-", "hq-tools-"];

fn is_forbidden(name: &str) -> bool {
    FORBIDDEN.contains(&name) || FORBIDDEN_PREFIXES.iter().any(|p| name.starts_with(p))
}

/// Package name to the names it depends on, over every version of it in the lockfile. A
/// dependency is written `"name"`, `"name 1.2.3"` or `"name 1.2.3 (source)"`.
fn lock_graph(lock: &str) -> BTreeMap<String, BTreeSet<String>> {
    let mut graph: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for block in lock.split("[[package]]").skip(1) {
        let mut name = None;
        let mut deps = Vec::new();
        let mut in_deps = false;
        for line in block.lines() {
            let line = line.trim();
            if let Some(n) = line.strip_prefix("name = ") {
                name = Some(n.trim_matches('"').to_owned());
            } else if line.starts_with("dependencies = [") {
                in_deps = true;
            } else if in_deps && line.starts_with(']') {
                in_deps = false;
            } else if in_deps {
                let entry = line.trim_end_matches(',').trim_matches('"');
                deps.push(entry.split(' ').next().unwrap_or("").to_owned());
            }
        }
        graph.entry(name.unwrap()).or_default().extend(deps);
    }
    graph
}

/// Everything reachable from `roots`, each with the chain that reaches it.
fn closure(graph: &BTreeMap<String, BTreeSet<String>>, roots: &[&str]) -> BTreeMap<String, String> {
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    let mut queue: Vec<(String, String)> = roots
        .iter()
        .map(|r| ((*r).to_owned(), (*r).to_owned()))
        .collect();
    while let Some((name, chain)) = queue.pop() {
        if seen.contains_key(&name) {
            continue;
        }
        for dep in graph.get(&name).into_iter().flatten() {
            queue.push((dep.clone(), format!("{chain} -> {dep}")));
        }
        seen.insert(name, chain);
    }
    seen
}

fn forbidden_in_closure(lock: &str, roots: &[&str]) -> Vec<String> {
    let graph = lock_graph(lock);
    closure(&graph, roots)
        .into_iter()
        .filter(|(name, _)| is_forbidden(name))
        .map(|(_, chain)| chain)
        .collect()
}

fn normal_dependencies(manifest: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in manifest.lines().map(str::trim) {
        if let Some(t) = line.strip_prefix('[') {
            inside = t.trim_end_matches(']').trim() == "dependencies";
        } else if inside
            && !line.is_empty()
            && !line.starts_with('#')
            && let Some((key, _)) = line.split_once('=')
        {
            out.push(key.trim().to_owned());
        }
    }
    out
}

#[test]
fn the_whole_normal_dependency_closure_is_free_of_network_and_model_crates() {
    let lock =
        fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock")).unwrap();
    let deps = normal_dependencies(include_str!("../Cargo.toml"));
    assert!(deps.len() >= 4, "{deps:?}");
    let roots: Vec<&str> = deps.iter().map(String::as_str).collect();
    let graph = lock_graph(&lock);
    let reached = closure(&graph, &roots);
    assert!(
        reached.len() > 10 && reached.contains_key("rusqlite"),
        "the walk found only {} crates",
        reached.len()
    );
    let found = forbidden_in_closure(&lock, &roots);
    assert!(found.is_empty(), "{found:#?}");
}

#[test]
fn the_closure_walk_handles_versioned_entries_and_finds_a_deep_path() {
    let lock = r#"
[[package]]
name = "ours"
dependencies = [
 "mid 1.0.0",
]

[[package]]
name = "mid"
version = "1.0.0"
dependencies = [
 "reqwest 0.12.28 (registry+https://example.invalid/index)",
 "plain",
]

[[package]]
name = "mid"
version = "2.0.0"
dependencies = [
 "tokio",
]

[[package]]
name = "reqwest"
version = "0.12.28"

[[package]]
name = "plain"
version = "1.0.0"
"#;
    let found = forbidden_in_closure(lock, &["ours"]);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().any(|c| c == "ours -> mid -> reqwest"));
    assert!(forbidden_in_closure(lock, &["plain"]).is_empty());
    assert!(is_forbidden("hyper-util") && is_forbidden("tokio-rustls") && !is_forbidden("tokens"));
}

/// Every crate in the workspace is one or the other. A crate that can reach a model, the network
/// or the person's own words may not list `hq-rights`; a new crate must be placed in one list.
const MODEL_OR_NETWORK_FACING: &[&str] = &[
    "hq-acp",
    "hq-agent",
    "hq-bridge",
    "hq-cli",
    "hq-daemon",
    "hq-desktop",
    "hq-edge",
    "hq-host",
    "hq-llm",
    "hq-mcp",
    "hq-memory",
    "hq-relay",
    "hq-tool-api",
    "hq-tools",
    "hq-tools-coding",
    "hq-tools-office",
    "hq-tools-web",
    "hq-web",
];
const OTHER_CRATES: &[&str] = &[
    "hq-backup",
    "hq-books",
    "hq-convert",
    "hq-core",
    "hq-db",
    "hq-export",
    "hq-finance",
    "hq-gate",
    "hq-mods",
    "hq-net",
    "hq-pack",
    "hq-rights",
    "hq-sandbox",
    "hq-syntax",
    "hq-tunnel",
    "hq-update",
    "hq-vault",
    "suite",
];

#[test]
fn no_model_or_network_facing_crate_depends_on_hq_rights() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let on_disk: BTreeSet<String> = fs::read_dir(&crates)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    let listed: BTreeSet<String> = MODEL_OR_NETWORK_FACING
        .iter()
        .chain(OTHER_CRATES)
        .map(|s| (*s).to_owned())
        .collect();
    assert_eq!(on_disk, listed, "place a new or removed crate in a list");
    for name in MODEL_OR_NETWORK_FACING {
        let manifest = fs::read_to_string(crates.join(name).join("Cargo.toml")).unwrap();
        assert!(!manifest.contains("hq-rights"), "{name} lists hq-rights");
    }
}

#[test]
fn the_check_catches_a_rename_a_new_crate_and_a_target_table() {
    let ok = "[dependencies]\nrusqlite = { workspace = true }\n[dev-dependencies]\ntempfile = { workspace = true }\n";
    assert!(violations(ok).is_empty());
    for bad in [
        "[dependencies]\nllm = { package = \"hq-llm\", workspace = true }\n",
        "[dependencies]\nrusqlite = { workspace = true }\nreqwest = \"0.12\"\n",
        "[dependencies]\nhq-tools = { workspace = true }\n",
        "[target.'cfg(unix)'.dependencies]\nlibc = \"0.2\"\n",
        "[dependencies.reqwest]\nversion = \"0.12\"\n",
        "[build-dependencies]\ncc = \"1\"\n",
    ] {
        assert!(!violations(bad).is_empty(), "{bad}");
    }
}
