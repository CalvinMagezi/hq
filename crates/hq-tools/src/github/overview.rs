//! `github_read` with `action: overview`: what somebody picking up work on a repository needs
//! first, in one call. Without it a model reads these one at a time, one model call per step.

use anyhow::Result;
use base64::Engine;
use serde_json::{Map, Value, json};

use super::{ENDPOINT, read_json, repo, text};

const MAX_BRANCHES: usize = 15;
const MAX_COMMITS: usize = 10;
const MAX_OPEN_PRS: usize = 10;
const MAX_MERGED_PRS: usize = 8;
/// Closed pull requests looked through to find the merged ones.
const CLOSED_LOOKED_AT: usize = 20;
const MAX_ROOT_ENTRIES: usize = 60;
/// The whole answer stays under the page a chat reads at once.
const DOC_CHARS: usize = 2_500;
const MAX_DOCS: usize = 2;
const LINE_CHARS: usize = 100;
/// Files that say how a repository is worked on, the most telling first.
const DOCS: [&str; 4] = ["CLAUDE.md", "AGENTS.md", "HANDOVER.md", "README.md"];

/// What HQ says when GitHub answers 404 for a whole repository. HQ's own sign-in is one of the
/// owner's, not all of them, so the next step is named, as a call that runs as written.
pub(super) fn out_of_reach(repo: &str) -> String {
    format!(
        "GitHub answers 404 for {repo} to HQ's own sign-in: the name is wrong, or HQ cannot see it \
         (its GitHub App reaches only the owner's own account). The owner's computers may be signed \
         in with more. Try that now, before anything else: `host_overview` names the reachable \
         computers, then `host_run` on one with argv [\"gh\",\"repo\",\"view\",\"{repo}\"] and `cwd` the full path of a \
         project folder there (not `~`). In a chat this read needs no approval, and `gh api` reads work the same way. If it works, \
         keep reading there, or start a helper on that computer. Only if no computer can see it, \
         tell the owner what you need."
    )
}

pub(super) fn is_not_found(err: &anyhow::Error) -> bool {
    let words = err.to_string();
    words.contains("404 Not Found") || words.contains("HTTP 404")
}

/// A 404 can be a wrong path or number inside a repository HQ sees. Only when the repository
/// itself is missing does the error say where else to look.
pub(super) async fn explain_404(args: &Value, err: anyhow::Error) -> anyhow::Error {
    let Ok(repo) = repo(args) else { return err };
    match read_json(&format!("repos/{repo}")).await {
        Err(e) if is_not_found(&e) => anyhow::anyhow!("{err}\n{}", out_of_reach(&repo)),
        _ => err,
    }
}

pub(super) async fn overview(args: &Value) -> Result<Value> {
    let repo = repo(args)?;
    let at = match text(args, "ref") {
        Some(r) if r.starts_with('-') || !ENDPOINT.is_match(r) || r.contains("..") => {
            anyhow::bail!("`ref` must be a plain branch, tag or commit")
        }
        other => other,
    };
    let meta = match read_json(&format!("repos/{repo}")).await {
        Ok(meta) => meta,
        Err(e) if is_not_found(&e) => {
            return Ok(json!({ "visible": false, "note": out_of_reach(&repo) }));
        }
        Err(e) => return Err(e),
    };
    let (sha, contents) = match at {
        Some(r) => (format!("&sha={r}"), format!("?ref={r}")),
        None => (String::new(), String::new()),
    };
    let paths = [
        format!("repos/{repo}/branches?per_page={MAX_BRANCHES}"),
        format!("repos/{repo}/commits?per_page={MAX_COMMITS}{sha}"),
        format!(
            "repos/{repo}/pulls?state=open&sort=updated&direction=desc&per_page={MAX_OPEN_PRS}"
        ),
        format!(
            "repos/{repo}/pulls?state=closed&sort=updated&direction=desc&per_page={CLOSED_LOOKED_AT}"
        ),
        format!("repos/{repo}/contents{contents}"),
    ];
    let [branches, commits, open, closed, root] = paths;
    let (branches, commits, open, closed, root) = tokio::join!(
        read_json(&branches),
        read_json(&commits),
        read_json(&open),
        read_json(&closed),
        read_json(&root),
    );

    let mut out = Map::new();
    out.insert("visible".into(), json!(true));
    out.insert("about".into(), about(&meta));
    let full = |v: &Value| v.as_array().is_some_and(|all| all.len() == MAX_BRANCHES);
    let more_branches = branches.as_ref().is_ok_and(full);
    section(&mut out, "branches", branches, branch_line);
    if more_branches && let Some(Value::Array(lines)) = out.get_mut("branches") {
        lines.push(json!("and more: these are the first by name"));
    }
    section(&mut out, "recent_commits", commits, commit_line);
    section(&mut out, "open_pull_requests", open, pull_line);
    let merged = closed.map(|v| merged_only(&v));
    section(&mut out, "recently_merged", merged, pull_line);

    let names = root.as_ref().ok().map(root_names);
    section(&mut out, "files_at_the_top", root, entry_name);
    let docs = names.map(|n| docs_in(&n)).unwrap_or_default();
    let read = futures::future::join_all(docs.iter().map(|name| {
        let path = format!("repos/{repo}/contents/{name}{contents}");
        async move { (name, read_json(&path).await) }
    }))
    .await;
    let docs: Map<String, Value> = read
        .into_iter()
        .filter_map(|(name, file)| Some((name.clone(), json!(doc_text(&file.ok()?)?))))
        .collect();
    out.insert("docs".into(), Value::Object(docs));
    Ok(Value::Object(out))
}

/// A list from GitHub as short lines, or the reason it could not be read.
fn section(
    out: &mut Map<String, Value>,
    key: &str,
    answer: Result<Value>,
    line: fn(&Value) -> String,
) {
    let value = match answer {
        Ok(Value::Array(items)) => items
            .iter()
            .take(MAX_ROOT_ENTRIES)
            .map(|i| json!(cut(&line(i), LINE_CHARS)))
            .collect::<Vec<_>>()
            .into(),
        Ok(_) => json!([]),
        Err(e) => json!(format!("not read: {}", cut(&e.to_string(), LINE_CHARS))),
    };
    out.insert(key.into(), value);
}

fn about(meta: &Value) -> Value {
    json!({
        "default_branch": meta["default_branch"],
        "private": meta["private"],
        "pushed_at": meta["pushed_at"],
        "description": meta["description"].as_str().map(|d| cut(d, LINE_CHARS)),
    })
}

fn word<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or("")
}

fn short(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

fn day(stamp: &str) -> &str {
    stamp.get(..10).unwrap_or(stamp)
}

fn cut(line: &str, max: usize) -> String {
    match line.char_indices().nth(max) {
        Some((at, _)) => format!("{}…", &line[..at]),
        None => line.to_string(),
    }
}

fn branch_line(b: &Value) -> String {
    format!("{} {}", word(b, "name"), short(word(&b["commit"], "sha")))
}

fn commit_line(c: &Value) -> String {
    let commit = &c["commit"];
    format!(
        "{} {} {}",
        short(word(c, "sha")),
        day(word(&commit["author"], "date")),
        word(commit, "message").lines().next().unwrap_or("")
    )
}

fn pull_line(p: &Value) -> String {
    let when = match word(p, "merged_at") {
        "" => word(p, "updated_at"),
        merged => merged,
    };
    format!(
        "#{} {} {} -> {}: {}",
        p["number"].as_u64().unwrap_or(0),
        day(when),
        word(&p["head"], "ref"),
        word(&p["base"], "ref"),
        word(p, "title")
    )
}

fn merged_only(closed: &Value) -> Value {
    closed
        .as_array()
        .map(|all| {
            all.iter()
                .filter(|p| p["merged_at"].is_string())
                .take(MAX_MERGED_PRS)
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default()
        .into()
}

fn entry_name(entry: &Value) -> String {
    match word(entry, "type") {
        "dir" => format!("{}/", word(entry, "name")),
        _ => word(entry, "name").to_string(),
    }
}

fn root_names(root: &Value) -> Vec<String> {
    root.as_array()
        .map(|all| {
            all.iter()
                .filter(|e| e["type"] == "file")
                .map(|e| word(e, "name").to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// The first of [`DOCS`] the repository has, under the names it spells them.
fn docs_in(names: &[String]) -> Vec<String> {
    DOCS.iter()
        .filter_map(|doc| names.iter().find(|n| n.eq_ignore_ascii_case(doc)))
        .take(MAX_DOCS)
        .cloned()
        .collect()
}

/// The start of a file as the contents API sends it: base64 broken into lines.
fn doc_text(file: &Value) -> Option<String> {
    let packed: String = file["content"].as_str()?.split_whitespace().collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(packed)
        .ok()?;
    let words = String::from_utf8_lossy(&bytes);
    Some(match words.char_indices().nth(DOC_CHARS) {
        Some((at, _)) => format!("{}\n[cut; read the rest with action file]", &words[..at]),
        None => words.into_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_say_what_somebody_resuming_needs() {
        let commit = json!({"sha": "0123456789abcdef", "commit": {
            "message": "Add the thing\n\nbody", "author": {"date": "2026-01-02T03:04:05Z"}}});
        assert_eq!(commit_line(&commit), "0123456 2026-01-02 Add the thing");
        let pull = json!({"number": 7, "title": "Do it", "merged_at": "2026-01-03T00:00:00Z",
            "head": {"ref": "feat/x"}, "base": {"ref": "main"}});
        assert_eq!(pull_line(&pull), "#7 2026-01-03 feat/x -> main: Do it");
        let closed = json!([pull, {"number": 8, "merged_at": null}]);
        assert_eq!(merged_only(&closed).as_array().unwrap().len(), 1);
    }

    #[test]
    fn the_two_most_telling_docs_are_read() {
        let names = ["readme.md", "a.txt", "AGENTS.md", "CLAUDE.md"].map(String::from);
        assert_eq!(docs_in(&names), ["CLAUDE.md", "AGENTS.md"]);
    }

    #[test]
    fn a_doc_is_decoded_and_cut() {
        let long = "é".repeat(DOC_CHARS + 10);
        let packed = base64::engine::general_purpose::STANDARD.encode(&long);
        let broken = format!("{}\n{}", &packed[..40], &packed[40..]);
        let got = doc_text(&json!({ "content": broken })).unwrap();
        assert!(got.starts_with("é") && got.ends_with("action file]"));
        assert!(got.chars().count() < DOC_CHARS + 50);
    }

    #[test]
    fn a_404_is_told_from_other_failures() {
        assert!(is_not_found(&anyhow::anyhow!(
            "GitHub returned 404 Not Found: {{}}"
        )));
        assert!(is_not_found(&anyhow::anyhow!(
            "gh failed: gh: Not Found (HTTP 404)"
        )));
        assert!(!is_not_found(&anyhow::anyhow!(
            "GitHub returned 403 Forbidden: 404 files"
        )));
    }
}
