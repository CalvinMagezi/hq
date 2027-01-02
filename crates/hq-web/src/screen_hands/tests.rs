use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::*;

/// Routes that change something and may still be taken while HQ is at a screen: they take
/// something back, stop something, keep the owner's own things tidy, or are called by programs
/// with credentials of their own.
const SAFE: &str = include_str!("safe_routes.txt");

fn sources(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.contains("tests") {
            continue;
        }
        if path.is_dir() {
            sources(&path, out);
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

/// The text of the `(...)` that starts just before `from`.
fn call_body(text: &str, from: usize) -> &str {
    let mut depth = 1usize;
    for (at, c) in text[from..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &text[from..from + at];
                }
            }
            _ => {}
        }
    }
    panic!("a route that never closes");
}

fn calls(body: &str, name: &str) -> bool {
    let wanted = format!("{name}(");
    body.match_indices(&wanted).any(|(at, _)| {
        !body[..at]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// Every `(method, path)` this crate routes that is not a plain read.
fn changing_routes() -> BTreeSet<(String, String)> {
    let mut files = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    let texts: Vec<String> = files
        .iter()
        .map(|f| {
            let text = std::fs::read_to_string(f).unwrap();
            let end = text.find("#[cfg(test)]\nmod tests {").unwrap_or(text.len());
            text[..end].to_string()
        })
        .collect();
    let mut constants = HashMap::new();
    for line in texts.iter().flat_map(|t| t.lines()) {
        if let Some((_, rest)) = line.split_once("const ")
            && let Some((name, value)) = rest.split_once(": &str = \"")
            && let Some((value, _)) = value.split_once('"')
        {
            constants.insert(name.to_string(), value.to_string());
        }
    }
    // Some routes are built by a `fn x() -> MethodRouter` beside their handlers: `module::x()`.
    let mut built = HashMap::new();
    for (file, text) in files.iter().zip(&texts) {
        let module = file.file_stem().unwrap().to_string_lossy().into_owned();
        for (at, _) in text.match_indices("() -> MethodRouter<") {
            let name = text[..at].rsplit("fn ").next().unwrap();
            let body = text[at..].split("\n}").next().unwrap();
            built.insert(format!("{module}::{name}()"), body.to_string());
        }
    }
    let mut found = BTreeSet::new();
    for text in &texts {
        for (at, open) in text.match_indices(".route(") {
            let body = call_body(text, at + open.len());
            let (path, handlers) = body.split_once(',').expect("a path and its handlers");
            let mut handlers = handlers.to_string();
            for (call, body) in &built {
                if handlers.contains(call.as_str()) {
                    handlers.push_str(body);
                }
            }
            let handlers = handlers.as_str();
            let methods: Vec<&str> = ["post", "put", "patch", "delete", "any"]
                .into_iter()
                .filter(|m| calls(handlers, m))
                .collect();
            assert!(
                !methods.is_empty() || calls(handlers, "get"),
                "cannot tell what {path} takes"
            );
            // A plain read's path may come from another crate; only the rest are read.
            if methods.is_empty() {
                continue;
            }
            let path = path.trim();
            let path = match path.strip_prefix('"') {
                Some(literal) => literal.trim_end_matches('"').to_string(),
                None => {
                    let name = path.rsplit("::").next().unwrap();
                    constants
                        .get(name)
                        .unwrap_or_else(|| panic!("cannot read the route path {path}"))
                        .clone()
                }
            };
            for method in methods {
                found.insert((method.to_string(), path.clone()));
            }
        }
    }
    found
}

fn safe_routes() -> BTreeSet<(String, String)> {
    SAFE.lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let (method, path) = l.split_once(' ').expect("method and path");
            (method.to_string(), path.to_string())
        })
        .collect()
}

/// Whether the block would stop this route, with its `{names}` filled in.
fn stopped(method: &str, path: &str) -> bool {
    let method = match method {
        "put" => Method::PUT,
        "patch" => Method::PATCH,
        "delete" => Method::DELETE,
        _ => Method::POST,
    };
    let filled: Vec<&str> = path
        .split('/')
        .map(|p| if p.starts_with('{') { "x1" } else { p })
        .collect();
    is_a_yes(&method, &filled.join("/"))
}

#[test]
fn every_route_that_changes_something_is_either_the_owners_alone_or_named_safe() {
    let routes = changing_routes();
    assert!(routes.len() > 200, "found only {} routes", routes.len());
    let safe = safe_routes();
    let unsorted: Vec<_> = routes
        .iter()
        .filter(|(m, p)| !stopped(m, p) && !safe.contains(&(m.clone(), p.clone())))
        .collect();
    assert!(
        unsorted.is_empty(),
        "add each of these to `is_a_yes` (screen_hands.rs) or to screen_hands/safe_routes.txt: {unsorted:#?}"
    );
    let both: Vec<_> = safe.iter().filter(|(m, p)| stopped(m, p)).collect();
    assert!(both.is_empty(), "named safe and also stopped: {both:?}");
    let gone: Vec<_> = safe.difference(&routes).collect();
    assert!(gone.is_empty(), "no such route any more: {gone:?}");
}

#[test]
fn letting_something_in_is_stopped_and_taking_it_back_is_not() {
    for (method, path) in [
        ("post", "/api/oauth/requests/{id}/approve"),
        ("post", "/api/oauth/connector/arm"),
        ("post", "/api/oauth/grants/{id}/scope"),
        ("post", "/api/oauth/grants/{id}/resume"),
        ("post", "/api/sandbox-grants/profile"),
        ("post", "/api/settings/cards/{id}"),
        ("post", "/api/chat-apps/{platform}/pair"),
        ("post", "/api/skip-permissions"),
        ("delete", "/api/lockbox/items/{name}"),
        ("delete", "/api/talk/{id}"),
        ("post", "/api/talk/{id}/answer"),
        ("put", "/api/talk/settings"),
    ] {
        assert!(stopped(method, path), "{method} {path}");
        assert!(!is_a_yes(&Method::GET, path), "{path}");
    }
    for (method, path) in [
        ("post", "/api/stop-everything"),
        ("post", "/api/skip-permissions/off"),
        ("post", "/api/walk-away/stop"),
        ("post", "/api/oauth/requests/{id}/deny"),
        ("post", "/api/screen/{host}/look"),
        ("post", "/api/screen/{host}/stop"),
    ] {
        assert!(!stopped(method, path), "{method} {path}");
    }
}

#[test]
fn a_click_on_a_screen_names_the_computer_it_would_take_over() {
    assert_eq!(clicked_screen("/api/screen/desk/act"), Some("desk"));
    for other in ["/api/screen/desk/look", "/api/model", "/api/screen/desk"] {
        assert_eq!(clicked_screen(other), None, "{other}");
    }
}
