use super::*;
use axum::http::StatusCode;
use hq_db::note_index::meta::preview_text;

/// The list `GET /api/pinned` carries.
fn pinned_notes(vault: &Path, lite: bool, db: &hq_db::Database) -> Vec<Value> {
    pinned_response(vault, lite, db)["notes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn vault() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("Notebooks/Inbox")).unwrap();
    dir
}

#[tokio::test]
async fn web_note_writes_are_searchable() {
    let v = vault();
    let state = Arc::new(WsState::new(v.path().to_path_buf(), None));
    let body = json!({"folder": "Notebooks/Inbox", "title": "Plan", "content": "zebra"});
    assert_eq!(
        note_create_handler(State(state.clone()), Json(body))
            .await
            .status(),
        StatusCode::OK
    );
    let edit = json!({"path": "Notebooks/Inbox/Plan.md", "content": "quokka"});
    assert_eq!(
        note_update_handler(State(state.clone()), Json(edit))
            .await
            .status(),
        StatusCode::OK
    );
    let hits = |q: &'static str| {
        state
            .db
            .with_conn(move |c| hq_db::search::keyword_search(c, q, 5))
            .unwrap()
    };
    assert_eq!(hits("quokka")[0].note_path, "Notebooks/Inbox/Plan.md");
    assert!(hits("zebra").is_empty());
}

#[tokio::test]
async fn the_owner_reads_a_notes_versions_and_reviews_the_current_one() {
    let v = vault();
    let state = Arc::new(WsState::new(v.path().to_path_buf(), None));
    let body = json!({"folder": "Notebooks/Inbox", "title": "Plan", "content": "zebra"});
    note_create_handler(State(state.clone()), Json(body)).await;
    let path = "Notebooks/Inbox/Plan.md";
    let q = std::collections::HashMap::from([("path".to_string(), path.to_string())]);
    let res = note_versions_handler(State(state.clone()), axum::extract::Query(q)).await;
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let listed: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(listed.to_string().contains("content_hash"), "{listed}");

    let no_reason = json!({"path": path, "verdict": "disputed"});
    let res = note_review_handler(State(state.clone()), Json(no_reason)).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let odd = json!({"path": path, "verdict": "superseded", "reason": "x"});
    let res = note_review_handler(State(state.clone()), Json(odd)).await;
    assert_eq!(res.status(), StatusCode::BAD_REQUEST);
    let wrong = json!({"path": path, "verdict": "disputed", "reason": "the date is wrong"});
    let res = note_review_handler(State(state.clone()), Json(wrong)).await;
    assert_eq!(res.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let reviewed: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(reviewed["review_state"], "disputed");
}

#[tokio::test]
async fn a_note_moves_with_its_links_and_a_taken_path_is_refused() {
    let v = vault();
    let state = Arc::new(WsState::new(v.path().to_path_buf(), None));
    let root = v.path().join("Notebooks/Inbox");
    std::fs::write(root.join("Idea.md"), "# Idea\n").unwrap();
    std::fs::write(root.join("Other.md"), "See [[Idea]] later.\n").unwrap();
    let ask = |from: &str, to: &str, dry: bool| json!({ "from": from, "to": to, "dry_run": dry });

    let dry = note_move_handler(
        State(state.clone()),
        Json(ask(
            "Notebooks/Inbox/Idea.md",
            "Notebooks/Projects/Plan.md",
            true,
        )),
    )
    .await;
    assert_eq!(dry.status(), StatusCode::OK);
    assert!(root.join("Idea.md").exists(), "a dry run moves nothing");

    let moved = note_move_handler(
        State(state.clone()),
        Json(ask(
            "Notebooks/Inbox/Idea.md",
            "Notebooks/Projects/Plan.md",
            false,
        )),
    )
    .await;
    assert_eq!(moved.status(), StatusCode::OK);
    assert!(!root.join("Idea.md").exists());
    assert!(v.path().join("Notebooks/Projects/Plan.md").exists());
    let other = std::fs::read_to_string(root.join("Other.md")).unwrap();
    assert!(
        other.contains("[[Plan]]"),
        "the link follows the note: {other}"
    );

    // Moving it back undoes it; a path that is taken is refused.
    let taken = note_move_handler(
        State(state.clone()),
        Json(ask(
            "Notebooks/Projects/Plan.md",
            "Notebooks/Inbox/Other.md",
            false,
        )),
    )
    .await;
    assert_eq!(taken.status(), StatusCode::BAD_REQUEST);
    let empty = note_move_handler(State(state.clone()), Json(json!({ "from": "x" }))).await;
    assert_eq!(empty.status(), StatusCode::BAD_REQUEST);
    let back = note_move_handler(
        State(state),
        Json(ask(
            "Notebooks/Projects/Plan.md",
            "Notebooks/Inbox/Idea.md",
            false,
        )),
    )
    .await;
    assert_eq!(back.status(), StatusCode::OK);
    assert!(root.join("Idea.md").exists());
}

#[tokio::test]
async fn a_folder_moves_with_its_notes_and_never_into_itself() {
    let v = vault();
    let state = Arc::new(WsState::new(v.path().to_path_buf(), None));
    let nb = v.path().join("Notebooks");
    std::fs::create_dir_all(nb.join("Inbox/Old/Deep")).unwrap();
    std::fs::write(nb.join("Inbox/Old/A.md"), "# A\n").unwrap();
    std::fs::write(nb.join("Inbox/Old/Deep/B.md"), "See [[A]].\n").unwrap();
    let ask = |from: &str, to: &str, dry: bool| json!({ "from": from, "to": to, "dry_run": dry });
    let call = |b: Value| {
        let state = state.clone();
        async move { folder_move_handler(State(state), Json(b)).await }
    };

    let dry = call(ask("Notebooks/Inbox/Old", "Notebooks/Projects/Old", true)).await;
    assert_eq!(dry.status(), StatusCode::OK);
    let bytes = axum::body::to_bytes(dry.into_body(), usize::MAX)
        .await
        .unwrap();
    let report: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(report["notes"].as_array().unwrap().len(), 2);
    assert!(
        nb.join("Inbox/Old/A.md").exists(),
        "a dry run moves nothing"
    );

    let moved = call(ask("Notebooks/Inbox/Old", "Notebooks/Projects/Old", false)).await;
    assert_eq!(moved.status(), StatusCode::OK);
    assert!(nb.join("Projects/Old/Deep/B.md").exists());
    assert!(!nb.join("Inbox/Old").exists());

    let into_self = call(ask(
        "Notebooks/Projects/Old",
        "Notebooks/Projects/Old/Deep/Old",
        false,
    ))
    .await;
    assert_eq!(into_self.status(), StatusCode::BAD_REQUEST);
    let outside = call(ask("Notebooks/Projects/Old", "Elsewhere/Old", false)).await;
    assert_eq!(outside.status(), StatusCode::BAD_REQUEST);
    std::fs::create_dir_all(nb.join("Inbox/Taken")).unwrap();
    let taken = call(ask(
        "Notebooks/Projects/Old",
        "Notebooks/Inbox/Taken",
        false,
    ))
    .await;
    assert_eq!(taken.status(), StatusCode::BAD_REQUEST);
    let back = call(ask("Notebooks/Projects/Old", "Notebooks/Inbox/Old", false)).await;
    assert_eq!(back.status(), StatusCode::OK);
    assert!(nb.join("Inbox/Old/A.md").exists());
}

#[tokio::test]
async fn a_save_from_an_older_version_is_refused_and_writes_nothing() {
    let v = vault();
    let state = Arc::new(WsState::new(v.path().to_path_buf(), None));
    let path = v.path().join("Notebooks/Inbox/Plan.md");
    std::fs::write(&path, "first").unwrap();
    let opened = hq_db::search::content_hash("first");
    std::fs::write(&path, "changed on the phone").unwrap();
    let stale = json!({"path": "Notebooks/Inbox/Plan.md", "content": "mine", "base": opened});
    let res = note_update_handler(State(state.clone()), Json(stale)).await;
    assert_eq!(res.status(), StatusCode::CONFLICT);
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(body["changed"], true);
    assert_eq!(
        body["theirs_hash"],
        hq_db::search::content_hash("changed on the phone")
    );
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "changed on the phone"
    );

    let fresh = hq_db::search::content_hash("changed on the phone");
    let ok = json!({"path": "Notebooks/Inbox/Plan.md", "content": "mine", "base": fresh});
    let res = note_update_handler(State(state.clone()), Json(ok)).await;
    assert_eq!(res.status(), StatusCode::OK);
    // The answer names the version just written, so a second save straight after is not a conflict.
    let bytes = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(
        body["hash"],
        hq_db::search::content_hash(&std::fs::read_to_string(&path).unwrap())
    );
    let next =
        json!({"path": "Notebooks/Inbox/Plan.md", "content": "mine too", "base": body["hash"]});
    let res = note_update_handler(State(state.clone()), Json(next)).await;
    assert_eq!(res.status(), StatusCode::OK);
}

#[tokio::test]
async fn web_note_writes_are_recorded_as_the_owners() {
    let v = vault();
    let state = Arc::new(WsState::new(v.path().to_path_buf(), None));
    let body = json!({"folder": "Notebooks/Inbox", "title": "Plan", "content": "zebra"});
    note_create_handler(State(state.clone()), Json(body)).await;
    let edit = json!({"path": "Notebooks/Inbox/Plan.md", "content": "quokka"});
    note_update_handler(State(state.clone()), Json(edit)).await;

    let rel = "Notebooks/Inbox/Plan.md";
    let history = state
        .db
        .with_conn(|c| hq_db::provenance::history(c, rel, 10))
        .unwrap();
    assert_eq!(history.len(), 2, "the create and the edit are two versions");
    assert!(history.iter().all(|p| p.actor_id == "owner"));
    // The latest record is for what is on disk now.
    let raw = std::fs::read_to_string(v.path().join(rel)).unwrap();
    let hash = hq_db::search::content_hash(&raw);
    assert_eq!(history[0].content_hash, hash);
}

/// A note the index has not seen, found by a partial word through the walk.
#[tokio::test]
async fn search_falls_back_to_a_substring_walk() {
    let v = vault();
    std::fs::write(
        v.path().join("Notebooks/Inbox/Trip.md"),
        "packing for london",
    )
    .unwrap();
    let state = Arc::new(WsState::new(v.path().to_path_buf(), None));
    let params = std::collections::HashMap::from([("q".to_string(), "lond".to_string())]);
    let res = crate::api::search_handler(State(state), axum::extract::Query(params)).await;
    let body = axum::body::to_bytes(res.into_body(), usize::MAX)
        .await
        .unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["results"][0]["note_path"], "Notebooks/Inbox/Trip.md");
}

#[test]
fn resolve_rejects_traversal_and_absolute_paths() {
    let v = vault();
    assert!(resolve_in_vault(v.path(), "../etc/passwd").is_none());
    assert!(resolve_in_vault(v.path(), "Notebooks/../../x").is_none());
    assert!(resolve_in_vault(v.path(), "/etc/passwd").is_none());
    assert!(resolve_in_vault(v.path(), "Notebooks/New/Deep.md").is_some());
}

#[test]
fn resolve_note_path_handles_exact_extensionless_and_notebooks() {
    let v = vault();
    let plan_path = v.path().join("Notebooks/Inbox/Plan.md");
    std::fs::write(&plan_path, "Plan body").unwrap();
    let root_note = v.path().join("Readme.md");
    std::fs::write(&root_note, "Readme body").unwrap();

    // 1. Exact path
    let (abs, rel) = resolve_note_path(v.path(), "Notebooks/Inbox/Plan.md").expect("exact path");
    assert_eq!(rel, "Notebooks/Inbox/Plan.md");
    assert_eq!(abs, plan_path);

    // 2. Extensionless path
    let (abs, rel) =
        resolve_note_path(v.path(), "Notebooks/Inbox/Plan").expect("extensionless path");
    assert_eq!(rel, "Notebooks/Inbox/Plan.md");
    assert_eq!(abs, plan_path);

    // 3. Root note extensionless
    let (abs, rel) = resolve_note_path(v.path(), "Readme").expect("root extensionless");
    assert_eq!(rel, "Readme.md");
    assert_eq!(abs, root_note);

    // 4. Bare note name in Notebooks subfolder
    let (abs, rel) = resolve_note_path(v.path(), "Plan").expect("bare note in Notebooks");
    assert_eq!(rel, "Notebooks/Inbox/Plan.md");
    assert_eq!(abs, plan_path);

    // 5. Traversal and absolute paths rejected
    assert!(resolve_note_path(v.path(), "../etc/passwd").is_none());
    assert!(resolve_note_path(v.path(), "/etc/passwd").is_none());

    // 6. Missing note returns None
    assert!(resolve_note_path(v.path(), "Nonexistent").is_none());
}

#[test]
fn resolve_note_path_reads_a_link_the_way_a_link_is_written() {
    let v = vault();
    std::fs::create_dir_all(v.path().join("Notebooks/Projects/Alpha")).unwrap();
    std::fs::write(v.path().join("Notebooks/Projects/Alpha/Plan.md"), "alpha").unwrap();
    for name in [
        "Alpha/Plan",
        "Projects/Alpha/Plan",
        "plan#Goals",
        "Plan|the plan",
        "ALPHA/PLAN.md",
        "Notebooks/Projects/Alpha/Plan#Part",
    ] {
        let (_, rel) = resolve_note_path(v.path(), name)
            .unwrap_or_else(|| panic!("{name:?} should open the note"));
        assert_eq!(rel, "Notebooks/Projects/Alpha/Plan.md", "{name:?}");
    }
    assert!(resolve_note_path(v.path(), "Beta/Plan").is_none());
    assert!(resolve_note_path(v.path(), "Pla").is_none());
}

#[test]
fn a_name_two_notes_share_opens_the_same_one_every_time() {
    let v = vault();
    std::fs::create_dir_all(v.path().join("Notebooks/Deep/Er")).unwrap();
    std::fs::write(v.path().join("Notebooks/Deep/Er/Twin.md"), "deep").unwrap();
    std::fs::write(v.path().join("Notebooks/Inbox/Twin.md"), "shallow").unwrap();
    for _ in 0..5 {
        let (_, rel) = resolve_note_path(v.path(), "Twin").expect("opens one of them");
        assert_eq!(
            rel, "Notebooks/Inbox/Twin.md",
            "the one nearest the top wins"
        );
    }
    // A path says which one is meant.
    let (_, rel) = resolve_note_path(v.path(), "Er/Twin").unwrap();
    assert_eq!(rel, "Notebooks/Deep/Er/Twin.md");
}

#[test]
fn a_folder_resolves_for_its_listing_but_never_the_root_or_outside() {
    let v = vault();
    std::fs::write(v.path().join("Notebooks/Inbox/Plan.md"), "Plan").unwrap();
    let (abs, rel) = resolve_folder(v.path(), "Notebooks/Inbox/").expect("a folder");
    assert_eq!(rel, "Notebooks/Inbox");
    assert_eq!(abs, v.path().join("Notebooks/Inbox"));
    assert!(
        resolve_folder(v.path(), "Notebooks/Inbox/Plan.md").is_none(),
        "a file"
    );
    assert!(resolve_folder(v.path(), "").is_none(), "the root");
    assert!(resolve_folder(v.path(), "Notebooks/../..").is_none());
    assert!(resolve_folder(v.path(), "Notebooks/Missing").is_none());
}

/// FR-057: a symlink planted inside `Notebooks/` that points outside the
/// vault must not let the bare-name search escape it. Before the fix,
/// `find_note_by_stem` followed `path.is_dir()` through the symlink and
/// returned the outside file directly, bypassing `resolve_in_vault`'s
/// canonicalize-and-check entirely.
#[cfg(unix)]
#[test]
fn resolve_note_path_bare_name_does_not_follow_symlink_out_of_vault() {
    let v = vault();
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("secret.md"), "top secret").unwrap();
    std::os::unix::fs::symlink(outside.path(), v.path().join("Notebooks/escape")).unwrap();

    assert!(resolve_note_path(v.path(), "secret").is_none());
}

/// FR-057: `note_read_handler` distinguishes a malformed/malicious
/// reference (400) from a well-formed one that just doesn't resolve to a
/// note (404) using this predicate — it must reject exactly the inputs
/// `resolve_note_path` itself refuses, and nothing else.
#[test]
fn is_rejected_note_ref_flags_traversal_not_missing_notes() {
    assert!(is_rejected_note_ref("../etc/passwd"));
    assert!(is_rejected_note_ref("/etc/passwd"));
    assert!(is_rejected_note_ref("Notebooks/../../x"));
    assert!(is_rejected_note_ref(""));
    assert!(!is_rejected_note_ref("Nonexistent"));
    assert!(!is_rejected_note_ref("Notebooks/Inbox/Plan.md"));
}

#[test]
fn create_unique_dedupes_and_never_overwrites() {
    let v = vault();
    let dir = v.path().join("Notebooks/Inbox");
    let a = create_unique(&dir, "My: Note!", "one").unwrap();
    let b = create_unique(&dir, "My: Note!", "two").unwrap();
    assert_eq!(a.file_name().unwrap(), "My Note.md");
    assert_eq!(b.file_name().unwrap(), "My Note 1.md");
    assert_eq!(std::fs::read_to_string(a).unwrap(), "one");
    assert_eq!(
        create_unique(&dir, "???", "").unwrap().file_name().unwrap(),
        "Untitled.md"
    );
}

#[test]
fn update_keeps_frontmatter_and_stamps_modified() {
    let existing = "---\ntitle: Plan\nmodified: old\ntags: [a]\n---\nold body\n";
    let out = update_preserving_frontmatter(existing, "new body\n", "2026-09-24T00:00:00Z");
    assert!(out.starts_with(
        "---\ntitle: Plan\ntags: [a]\nmodified: '2026-09-24T00:00:00Z'\n---\nnew body"
    ));
    assert!(!out.contains("old body"));
    let bare = update_preserving_frontmatter("no fm", "body", "t");
    assert_eq!(bare, "---\nmodified: 't'\n---\nbody");
}

#[test]
fn update_with_a_body_that_carries_its_own_frontmatter_keeps_one_block() {
    let existing = "---\ntitle: Deck\nsuite_kind: slides\n---\nold\n";
    // What a viewer holding the whole note sends back: its frontmatter, then the edited text.
    let whole = "---\ntitle: Deck\nsuite_kind: slides\n---\n# Deck\n\n## One\n";
    let out = update_preserving_frontmatter(existing, whole, "t");
    assert_eq!(out.matches("suite_kind: slides").count(), 1, "{out}");
    assert_eq!(out.matches("---\n").count(), 2, "{out}");
    assert!(out.ends_with("---\n# Deck\n\n## One\n"), "{out}");
    // A body that only starts with a horizontal rule (no closing fence) is left as written.
    let rule = update_preserving_frontmatter(existing, "---\nnot frontmatter", "t");
    assert!(rule.ends_with("---\nnot frontmatter"), "{rule}");
}

#[test]
fn split_frontmatter_handles_missing_and_present() {
    assert_eq!(
        split_frontmatter("---\na: 1\n---\nbody"),
        (Some("a: 1\n"), "body")
    );
    assert_eq!(split_frontmatter("plain"), (None, "plain"));
    assert_eq!(
        split_frontmatter("---\nunterminated"),
        (None, "---\nunterminated")
    );
}

#[test]
fn set_pinned_round_trips_without_blank_lines() {
    let note = "---\ntitle: A\n---\nbody\n";
    let pinned = set_pinned(note, true);
    assert_eq!(pinned, "---\ntitle: A\npinned: true\n---\nbody\n");
    assert_eq!(set_pinned(&pinned, false), note);
    assert_eq!(set_pinned("plain", true), "---\npinned: true\n---\nplain");
    assert_eq!(
        set_pinned("---\n\ntitle: A\npinned: true\n---\nb", false),
        "---\ntitle: A\n---\nb"
    );
}

#[test]
fn preview_drops_headings_code_and_wikilinks() {
    let body = "# Title\nSee [[Other Note]] now.\n```\ncode\n```\nEnd.";
    assert_eq!(preview_text(body), "See  now.\nEnd.");
    assert_eq!(
        preview_text("a [[slip and the rest"),
        "a [[slip and the rest"
    );
}

#[test]
fn signals_classify_work_review_and_done_from_the_walk_and_from_the_index() {
    let v = vault();
    let nb = v.path().join("Notebooks");
    std::fs::write(nb.join("task.md"), "---\ntype: task\nstatus: open\n---\nx").unwrap();
    std::fs::write(nb.join("done.md"), "---\ntype: task\nstatus: Done\n---\nx").unwrap();
    std::fs::write(nb.join("rev.md"), "---\ntype: task\nstatus: review\n---\nx").unwrap();
    std::fs::write(nb.join("dec.md"), "---\ndecision_needed: true\n---\nx").unwrap();
    std::fs::write(
        nb.join("act.md"),
        "---\ntype: task\nstatus: review\nvisibility: activity\n---\nx",
    )
    .unwrap();
    std::fs::create_dir_all(nb.join("_archive")).unwrap();
    std::fs::write(nb.join("_archive/old.md"), "old").unwrap();
    std::fs::create_dir_all(v.path().join("_logs")).unwrap();
    std::fs::write(v.path().join("_logs/log.md"), "entry").unwrap();
    let state = WsState::new(v.path().to_path_buf(), None);

    let paths = |s: &Value, k: &str| -> Vec<String> {
        let mut p: Vec<String> = s[k]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n["path"].as_str().unwrap().to_string())
            .collect();
        p.sort();
        p
    };
    // Before the index has had a full pass, the lists come from the walk.
    let walked = vault_signals(v.path(), false, &state.db);
    assert_eq!(paths(&walked, "work"), vec!["Notebooks/task.md"]);
    assert_eq!(
        paths(&walked, "review"),
        vec!["Notebooks/dec.md", "Notebooks/rev.md"],
        "an activity note never asks for review"
    );
    assert_eq!(paths(&walked, "recent").len(), 5);
    assert_eq!(paths(&walked, "activity"), vec!["_logs/log.md"]);

    // After it, the same lists come from the index.
    state
        .db
        .with_conn(|c| hq_db::search::sync_index(c, &nb))
        .unwrap();
    let indexed = vault_signals(v.path(), false, &state.db);
    for bucket in ["work", "review", "recent", "activity"] {
        assert_eq!(
            paths(&indexed, bucket),
            paths(&walked, bucket),
            "{bucket} differs between the index and the walk"
        );
    }
    assert_eq!(
        indexed["total"], 5,
        "HQ's own _archive folder is not counted"
    );
    assert_eq!(walked["total"], 5);
}

#[test]
fn pinned_reads_only_the_frontmatter() {
    let v = vault();
    let nb = v.path().join("Notebooks");
    std::fs::write(
        nb.join("yes.md"),
        "---\r\ntitle: Kept\r\npinned: true\r\ntags:\r\n  - a\r\n---\r\nbody",
    )
    .unwrap();
    std::fs::write(
        nb.join("hr.md"),
        "---\ntitle: No\n---\ntext\n---\npinned: true\n",
    )
    .unwrap();
    std::fs::write(
        nb.join("dash.md"),
        "---\ntitle: a---b\npinned: true\n---\nx",
    )
    .unwrap();
    let db = hq_db::Database::open_memory().unwrap();
    // An agent wrote the current version of dash.md, so its pin is only a suggestion.
    let raw = std::fs::read_to_string(nb.join("dash.md")).unwrap();
    db.with_conn(|c| {
        hq_db::provenance::record(
            c,
            "Notebooks/dash.md",
            &hq_db::search::content_hash(&raw),
            &hq_db::provenance::Attribution {
                actor_id: Some("hs-claude-1"),
                source_kind: Some(hq_db::provenance::SourceKind::Agent),
                ..Default::default()
            },
        )
    })
    .unwrap();
    let pinned = pinned_notes(v.path(), false, &db);
    let mut titles: Vec<&str> = pinned
        .iter()
        .map(|n| n["title"].as_str().unwrap())
        .collect();
    titles.sort();
    assert_eq!(titles, vec!["Kept", "a---b"]);
    let kept = pinned.iter().find(|n| n["title"] == "Kept").unwrap();
    assert_eq!(kept["tags"], json!(["a"]));
    assert!(
        kept["suggestedBy"].is_null(),
        "nobody recorded an agent writing it"
    );
    let suggested = pinned.iter().find(|n| n["title"] == "a---b").unwrap();
    assert_eq!(suggested["suggestedBy"], "hs-claude-1");
}

#[test]
fn tree_nests_dirs_first_and_skips_dotfiles() {
    let v = vault();
    let nb = v.path().join("Notebooks");
    std::fs::write(nb.join("a.md"), "").unwrap();
    std::fs::write(nb.join(".hidden.md"), "").unwrap();
    std::fs::write(nb.join("Inbox/b.md"), "").unwrap();
    let tree = build_tree(v.path(), &nb, "Notebooks".into(), false);
    let kids = tree["children"].as_array().unwrap();
    assert_eq!(kids.len(), 2);
    assert_eq!(kids[0]["name"], "Inbox");
    assert_eq!(kids[0]["children"][0]["path"], "Notebooks/Inbox/b.md");
    assert_eq!(kids[1]["type"], "file");
    // A note says when it changed, so the phone can sort a folder newest first.
    assert!(kids[1]["mtime"].as_str().is_some_and(|t| t.contains('T')));
}

#[test]
fn hqs_own_readable_notes_are_pinned_on_the_full_profile_only() {
    let v = tempfile::tempdir().unwrap();
    let db = hq_db::Database::open_memory().unwrap();
    let system = v.path().join("_system");
    std::fs::create_dir_all(&system).unwrap();
    std::fs::write(
        system.join("SOUL.md"),
        "---\ntitle: Soul\npinned: true\n---\nvalues",
    )
    .unwrap();
    std::fs::write(
        system.join("IDENTITY.md"),
        "---\ntitle: Who HQ is\npinned: true\n---\nwho",
    )
    .unwrap();
    // Unpinned (the pin removed in the app): not listed.
    std::fs::write(system.join("MEMORY.md"), "---\ntitle: Memory\n---\nx").unwrap();

    let mut full: Vec<String> = pinned_notes(v.path(), false, &db)
        .iter()
        .map(|n| n["path"].as_str().unwrap().to_string())
        .collect();
    full.sort();
    assert_eq!(full, vec!["_system/IDENTITY.md", "_system/SOUL.md"]);
    // HQ Lite never lists anything from `_system`.
    assert!(pinned_notes(v.path(), true, &db).is_empty());
}

fn write_pin(root: &Path, rel: &str, title: &str) {
    let path = root.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(
        path,
        format!("---\ntitle: {title}\npinned: true\n---\nbody"),
    )
    .unwrap();
}

/// What the context builder loads, run the way `builder/prompt.rs` runs it.
fn prompt_pins(v: &Path, db: &hq_db::Database) -> Vec<String> {
    let owner_pin = |p: &str, raw: &str| hq_db::provenance::pin_is_trusted(Some(db), p, raw);
    let indexed = db.with_conn(hq_db::note_index::pinned_paths).unwrap();
    hq_vault::system::get_system_context_keeping(v, &owner_pin, indexed.as_deref())
        .unwrap()
        .pinned_notes
        .into_iter()
        .map(|n| n.path)
        .collect()
}

#[test]
fn hq_reads_marks_match_the_prompts_pinned_notes() {
    let v = vault();
    let db = hq_db::Database::open_memory().unwrap();
    // More pins than the prompt's cap, spread over folders, plus pins HQ reads from outside
    // Notebooks: which ones make the cut depends on the walk, so only the shared walk can say.
    for i in 0..7 {
        write_pin(
            v.path(),
            &format!("Notebooks/Projects/a/p{i}.md"),
            "In project",
        );
    }
    for i in 0..7 {
        write_pin(v.path(), &format!("Notebooks/Inbox/i{i}.md"), "In inbox");
    }
    write_pin(v.path(), "_plans/plan.md", "A plan");
    write_pin(v.path(), "_moc/map.md", "A map");
    // An agent's pin is only a suggestion: listed, never read.
    write_pin(v.path(), "Notebooks/Inbox/agent.md", "Agent pin");
    let raw = std::fs::read_to_string(v.path().join("Notebooks/Inbox/agent.md")).unwrap();
    db.with_conn(|c| {
        hq_db::provenance::record(
            c,
            "Notebooks/Inbox/agent.md",
            &hq_db::search::content_hash(&raw),
            &hq_db::provenance::Attribution {
                actor_id: Some("hs-claude-1"),
                source_kind: Some(hq_db::provenance::SourceKind::Agent),
                ..Default::default()
            },
        )
    })
    .unwrap();

    let expected = prompt_pins(v.path(), &db);
    assert_eq!(expected.len(), hq_vault::system::PINNED_CAP);
    assert!(!expected.contains(&"Notebooks/Inbox/agent.md".to_string()));
    let reads: Vec<String> = hq_reads(v.path(), false, &db)
        .into_iter()
        .map(|(p, _)| p)
        .collect();
    assert_eq!(reads, expected, "same set, same order as the prompt");

    let body = pinned_response(v.path(), false, &db);
    assert_eq!(body["hqReadsCap"], 10);
    let flagged: HashSet<String> = body["notes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n["hqReads"] == true)
        .map(|n| n["path"].as_str().unwrap().to_string())
        .collect();
    let listed_reads: HashSet<String> = expected
        .iter()
        .filter(|p| p.starts_with("Notebooks/"))
        .cloned()
        .collect();
    assert_eq!(
        flagged, listed_reads,
        "marks on listed pins are the prompt's"
    );
    let agent = body["notes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["path"] == "Notebooks/Inbox/agent.md")
        .unwrap();
    assert_eq!(agent["hqReads"], false);
    assert_eq!(agent["suggestedBy"], "hs-claude-1");
    let out: Vec<&str> = body["hqReads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["path"].as_str().unwrap())
        .collect();
    assert_eq!(out, expected.iter().map(String::as_str).collect::<Vec<_>>());
}

#[test]
fn hq_reads_includes_pins_outside_notebooks_that_the_list_lacks() {
    let v = vault();
    let db = hq_db::Database::open_memory().unwrap();
    write_pin(v.path(), "Notebooks/Inbox/a.md", "In notebooks");
    write_pin(v.path(), "_plans/plan.md", "A plan");
    write_pin(v.path(), "_system/SOUL.md", "Soul");

    let body = pinned_response(v.path(), false, &db);
    let reads = body["hqReads"].as_array().unwrap();
    let find = |p: &str| {
        reads
            .iter()
            .find(|r| r["path"] == p)
            .unwrap_or_else(|| panic!("{p} missing"))
    };
    assert_eq!(find("Notebooks/Inbox/a.md")["listed"], true);
    assert_eq!(find("_system/SOUL.md")["listed"], true);
    let plan = find("_plans/plan.md");
    assert_eq!(
        plan["listed"], false,
        "HQ reads it, the list does not carry it"
    );
    assert_eq!(plan["title"], "A plan");
    assert_eq!(body["notes"].as_array().unwrap().len(), 2);

    // Lite never shows anything outside Notebooks, so it never reports it either.
    let lite = pinned_response(v.path(), true, &db);
    let lite_reads: Vec<&str> = lite["hqReads"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["path"].as_str().unwrap())
        .collect();
    assert_eq!(lite_reads, vec!["Notebooks/Inbox/a.md"]);
}

#[test]
fn recent_notes_come_from_the_whole_vault_not_the_first_files_walked() {
    let v = vault();
    let nb = v.path().join("Notebooks");
    // Alphabetically last, so a walk that stops at the cap never reaches them.
    for (name, age_secs) in [("a.md", 400), ("b.md", 300), ("y.md", 10), ("z.md", 5)] {
        let path = nb.join(name);
        std::fs::write(&path, "x").unwrap();
        let t = SystemTime::now() - Duration::from_secs(age_secs);
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(t)
            .unwrap();
    }
    let got: Vec<String> = collect_notes(v.path(), PROJECT_ROOTS, 2, false)
        .iter()
        .map(|n| n.value["path"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(got, vec!["Notebooks/z.md", "Notebooks/y.md"]);
}

#[test]
fn pins_read_from_the_index_match_the_walk_and_follow_an_unpin() {
    let v = vault();
    let nb = v.path().join("Notebooks");
    std::fs::write(nb.join("a.md"), "---\npinned: true\n---\n# A").unwrap();
    std::fs::write(nb.join("b.md"), "---\npinned: true\ntitle: Bee\n---\n# B").unwrap();
    std::fs::write(nb.join("c.md"), "# C").unwrap();
    let state = WsState::new(v.path().to_path_buf(), None);
    let titles = |notes: &[Value]| -> Vec<String> {
        let mut t: Vec<String> = notes
            .iter()
            .map(|n| n["title"].as_str().unwrap().to_string())
            .collect();
        t.sort();
        t
    };
    let walked = pinned_notes(v.path(), false, &state.db);
    assert_eq!(titles(&walked), ["Bee", "a"]);

    state
        .db
        .with_conn(|c| hq_db::search::sync_index(c, &nb))
        .unwrap();
    let indexed = pinned_notes(v.path(), false, &state.db);
    assert_eq!(titles(&indexed), titles(&walked));
    assert!(
        indexed.iter().all(|n| n["written_by"] == "you"),
        "marks are still added"
    );

    std::fs::write(nb.join("a.md"), "---\npinned: false\n---\n# A").unwrap();
    state
        .db
        .with_conn(|c| hq_db::search::reconcile_path(c, v.path(), "Notebooks/a.md"))
        .unwrap();
    assert_eq!(titles(&pinned_notes(v.path(), false, &state.db)), ["Bee"]);
}

#[tokio::test]
async fn moving_a_note_or_a_folder_keeps_its_place_in_a_topic() {
    use hq_db::topics::{actions::Ctx, note_actions, notes};
    let v = vault();
    let state = Arc::new(WsState::new(v.path().to_path_buf(), None));
    let nb = v.path().join("Notebooks");
    std::fs::create_dir_all(nb.join("Inbox/Old")).unwrap();
    std::fs::write(nb.join("Inbox/Old/A.md"), "# A\n").unwrap();
    std::fs::write(nb.join("Inbox/Idea.md"), "# Idea\n").unwrap();
    let topic = state
        .db
        .with_conn(|c| {
            let t = note_actions::create_topic(c, "Site", Ctx::owner(None))
                .unwrap()
                .topics[0]
                .id
                .clone();
            note_actions::bind_folder(c, &t, "Notebooks/Inbox/Old", Ctx::owner(None)).unwrap();
            note_actions::add_note(c, &t, "Notebooks/Inbox/Idea.md", Ctx::owner(None)).unwrap();
            Ok(t)
        })
        .unwrap();
    let ask = |from: &str, to: &str| json!({ "from": from, "to": to });
    let moved_folder = folder_move_handler(
        State(state.clone()),
        Json(ask("Notebooks/Inbox/Old", "Notebooks/Projects/Old")),
    )
    .await;
    assert_eq!(moved_folder.status(), StatusCode::OK);
    let moved_note = note_move_handler(
        State(state.clone()),
        Json(ask("Notebooks/Inbox/Idea.md", "Notebooks/Projects/Idea.md")),
    )
    .await;
    assert_eq!(moved_note.status(), StatusCode::OK);
    state
        .db
        .with_conn(|c| {
            assert_eq!(
                notes::folders(c, &topic).unwrap(),
                ["Notebooks/Projects/Old"]
            );
            let of = notes::topics_of_note(c, "Notebooks/Projects/Idea.md").unwrap();
            assert_eq!(of.len(), 1, "the owner's note follows its move");
            let of = notes::topics_of_note(c, "Notebooks/Projects/Old/A.md").unwrap();
            assert_eq!(of.len(), 1, "a note in the bound folder follows the folder");
            Ok(())
        })
        .unwrap();
}

#[tokio::test]
async fn a_new_web_note_is_in_recent_at_once() {
    let v = vault();
    let state = Arc::new(WsState::new(v.path().to_path_buf(), None));
    state
        .db
        .with_conn(hq_db::note_index::mark_complete)
        .unwrap();
    let recent = || async {
        let response = signals_handler(State(state.clone())).await;
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        serde_json::from_slice::<Value>(&bytes).unwrap()["recent"].clone()
    };
    // Fills the signals cache, as the Vault home has when the person presses Save.
    assert_eq!(recent().await, json!([]));
    let body = json!({"folder": "Notebooks/Inbox", "title": "Standup", "content": "x"});
    note_create_handler(State(state.clone()), Json(body)).await;
    assert_eq!(recent().await[0]["path"], "Notebooks/Inbox/Standup.md");
}

#[test]
fn a_note_that_could_not_be_written_is_not_left_behind() {
    let dir = vault();
    let path = dir.path().join("Notebooks/Inbox/Half.md");
    let mut file = std::fs::File::create_new(&path).unwrap();
    let full = || std::io::Error::other("no space left on device");
    let refused = fill_new_note(&path, &mut file, b"one", |_| Err(full()));
    assert!(refused.is_err());
    assert!(!path.exists(), "a failed save leaves no blank note");

    let mut file = std::fs::File::create_new(&path).unwrap();
    let mut asked = false;
    fill_new_note(&path, &mut file, b"one", |f| {
        asked = true;
        f.sync_all()
    })
    .unwrap();
    assert!(asked, "the note is flushed before the save is reported");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one");
}
