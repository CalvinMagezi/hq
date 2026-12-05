use super::*;
use crate::owner_attestation::{APPROVED_ARG, attestation};

fn approved(mut args: Value) -> Value {
    args[APPROVED_ARG] = json!(attestation());
    args
}

fn file_with(text: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.yaml");
    std::fs::write(&path, text).unwrap();
    (dir, path)
}

fn set(path: &Path, key: &str, value: Value) -> Result<Value> {
    run_config(
        path,
        &approved(json!({"action": "set", "key": key, "value": value})),
    )
}

#[test]
fn the_list_holds_nothing_that_widens_what_hq_may_do_or_reveals_a_secret() {
    for k in KEYS {
        for banned in [
            "governance",
            "github_write",
            "skills",
            "token",
            "key",
            "secret",
            "password",
            "origins",
            "mcp_connector",
            "remote_mcp",
            "memory_extraction",
            "memory_consolidation",
            "link_capture",
            "backends",
        ] {
            assert!(!k.path.contains(banned), "{} contains {banned}", k.path);
        }
    }
}

#[test]
fn every_listed_key_is_a_real_setting_of_the_type_it_says() {
    let config = serde_json::to_value(HqConfig::default()).unwrap();
    for k in KEYS {
        let mut at = &config;
        for part in k.path.split('.') {
            at = at
                .get(part)
                .unwrap_or_else(|| panic!("{} is not a config key", k.path));
        }
        match k.ty {
            Ty::Bool => assert!(at.is_boolean(), "{}", k.path),
            Ty::Choice(options) => {
                assert!(options.contains(&at.as_str().unwrap()), "{}", k.path)
            }
            Ty::Int(..) => assert!(at.is_i64() || at.is_u64(), "{}", k.path),
        }
    }
}

#[test]
fn a_change_keeps_comments_and_the_rest_and_leaves_a_backup() {
    let before = "# mine\ntheme: dark\ndaemon:\n  # weekly\n  collection_tip: true # on\n  reminders: true\nweb_token: abc\n";
    let (_dir, path) = file_with(before);
    let out = set(&path, "daemon.collection_tip", json!(false)).unwrap();
    assert_eq!(out["was"], json!(true));
    assert_eq!(out["now"], json!(false));
    let after = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        after,
        "# mine\ntheme: dark\ndaemon:\n  # weekly\n  collection_tip: false\n  reminders: true\nweb_token: abc\n"
    );
    let backup = out["backup"].as_str().unwrap();
    assert_eq!(std::fs::read_to_string(backup).unwrap(), before);
}

#[test]
fn a_key_that_is_not_listed_is_refused_and_nothing_changes() {
    let before = "governance:\n  ask_owner: true\n";
    let (_dir, path) = file_with(before);
    for key in [
        "governance.ask_owner",
        "web_token",
        "github_write.repos",
        "web_allowed_origins",
        "skills.builtin.off",
    ] {
        let err = set(&path, key, json!(false)).unwrap_err().to_string();
        assert!(err.contains("not a setting this tool may change"), "{err}");
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn nothing_is_written_without_the_owners_approval() {
    let (_dir, path) = file_with("daemon:\n  reminders: true\n");
    let err = run_config(
        &path,
        &json!({"action": "set", "key": "daemon.reminders", "value": false}),
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("approves it in chat"), "{err}");
    let forged =
        json!({"action": "set", "key": "daemon.reminders", "value": false, APPROVED_ARG: "guess"});
    assert!(run_config(&path, &forged).is_err());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "daemon:\n  reminders: true\n"
    );
}

#[test]
fn a_value_of_the_wrong_type_or_outside_the_choices_is_refused() {
    let (_dir, path) = file_with("");
    assert!(set(&path, "daemon.reminders", json!("yes")).is_err());
    assert!(set(&path, "daemon.memory_recall", json!("everything")).is_err());
    assert!(!path.exists() || std::fs::read_to_string(&path).unwrap().is_empty());
    let ok = set(&path, "daemon.memory_recall", json!("query")).unwrap();
    assert_eq!(ok["now"], json!("query"));
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "daemon:\n  memory_recall: query\n"
    );
}

#[test]
fn only_the_five_newest_backups_are_kept() {
    let (_dir, path) = file_with("daemon:\n  reminders: true\n");
    for i in 0..8 {
        set(&path, "daemon.reminders", json!(i % 2 == 1)).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
    assert_eq!(backups(&path).len(), BACKUPS_KEPT);
}

#[test]
fn text_that_does_not_load_as_a_config_replaces_nothing() {
    let before = "daemon:\n  reminders: true\n";
    let (_dir, path) = file_with(before);
    for bad in ["daemon: [unclosed\n", "daemon:\n  memory_recall: bogus\n"] {
        let err = commit(&path, bad).unwrap_err().to_string();
        assert!(err.contains("nothing was written"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    }
    assert!(backups(&path).is_empty(), "no backup for a refused change");
}

#[test]
fn get_lists_every_key_with_its_current_value_and_nothing_else() {
    let (_dir, path) = file_with("daemon:\n  collection_tip: false\nweb_token: sekrit\n");
    let out = run_config(&path, &json!({"action": "get"})).unwrap();
    let text = out.to_string();
    assert!(!text.contains("sekrit"));
    let list = out["settings"].as_array().unwrap();
    assert_eq!(list.len(), KEYS.len());
    let tip = list
        .iter()
        .find(|s| s["key"] == "daemon.collection_tip")
        .unwrap();
    assert_eq!(tip["value"], json!(false));
}

#[test]
fn the_card_says_what_changes_from_and_to() {
    let args = json!({"action": "set", "key": "daemon.memory_recall", "value": "query"});
    let text = describe_config(&args).unwrap();
    assert!(
        text.contains("`daemon.memory_recall`") && text.contains("to query"),
        "{text}"
    );
    assert!(describe_config(&json!({"action": "set", "key": "web_token", "value": "x"})).is_none());
}

fn add(path: &Path, name: &str, url: &str) -> Result<Value> {
    run_add(path, &approved(json!({"name": name, "url": url})))
}

fn servers(path: &Path) -> Vec<hq_core::config::RemoteMcpServer> {
    HqConfig::load_from_path(path).unwrap().remote_mcp
}

#[test]
fn a_server_is_added_without_a_key_and_off_for_turns_nobody_typed() {
    let (_dir, path) = file_with("# mine\ntheme: dark\n");
    add(&path, "diagrams", "https://example.com/mcp").unwrap();
    let s = servers(&path);
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].name, "diagrams");
    assert!(s[0].api_key.is_none() && s[0].live_user_turn_only);
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .starts_with("# mine\ntheme: dark\n")
    );
}

#[test]
fn a_server_joins_an_existing_list_and_an_empty_one() {
    let (_dir, path) = file_with(
        "remote_mcp:\n  - name: one\n    url: https://one.example.com/mcp\n    api_key: k1\ntheme: dark\n",
    );
    add(&path, "two", "https://two.example.com/mcp").unwrap();
    let s = servers(&path);
    assert_eq!(
        s.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
        ["one", "two"]
    );
    assert_eq!(s[0].api_key.as_deref(), Some("k1"));
    assert_eq!(HqConfig::load_from_path(&path).unwrap().remote_mcp.len(), 2);

    let (_d2, p2) = file_with("remote_mcp: []\nx: 1\n");
    add(&p2, "solo", "https://solo.example.com/mcp").unwrap();
    assert_eq!(servers(&p2).len(), 1);
}

#[test]
fn a_duplicate_a_bad_name_or_a_url_with_a_credential_is_refused() {
    let (_dir, path) = file_with("");
    add(&path, "one", "https://one.example.com/mcp").unwrap();
    let before = std::fs::read_to_string(&path).unwrap();
    for (name, url) in [
        ("one", "https://other.example.com/mcp"),
        ("Bad Name", "https://x.example.com/mcp"),
        ("x", "http://x.example.com/mcp"),
        ("x", "https://user:pw@x.example.com/mcp"),
        ("x", "https://x.example.com/mcp?api_key=abc"),
        ("x", "ftp://x.example.com/mcp"),
        ("x", "not a url"),
    ] {
        assert!(add(&path, name, url).is_err(), "{name} {url}");
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    assert!(add(&path, "local", "http://localhost:8080/mcp").is_ok());
}

#[test]
fn a_server_is_removed_with_the_rest_kept() {
    let (_dir, path) = file_with(
        "# top\nremote_mcp:\n  # first\n  - name: one\n    url: https://one.example.com/mcp\n    api_key: k1\n  - name: two\n    url: https://two.example.com/mcp\ntheme: dark\n",
    );
    let out = run_remove(&path, &approved(json!({"name": "one"}))).unwrap();
    assert!(out["backup"].is_string());
    let s = servers(&path);
    assert_eq!(s.len(), 1);
    assert_eq!(s[0].name, "two");
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.starts_with("# top\nremote_mcp:") && text.ends_with("theme: dark\n"));
    run_remove(&path, &approved(json!({"name": "two"}))).unwrap();
    assert!(servers(&path).is_empty());
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .contains("remote_mcp: []")
    );
    assert!(run_remove(&path, &approved(json!({"name": "two"}))).is_err());
}

#[test]
fn adding_or_removing_a_server_needs_the_owners_approval() {
    let (_dir, path) = file_with("");
    let plain = json!({"name": "x", "url": "https://x.example.com/mcp"});
    assert!(run_add(&path, &plain).is_err());
    assert!(run_remove(&path, &json!({"name": "x"})).is_err());
    assert!(!path.exists() || std::fs::read_to_string(&path).unwrap().is_empty());
}

#[test]
fn the_server_card_names_the_exact_server() {
    let text = describe_mcp(
        MCP_ADD_TOOL,
        &json!({"name": "diagrams", "url": "https://example.com/mcp"}),
    )
    .unwrap();
    assert!(
        text.contains("`diagrams`") && text.contains("https://example.com/mcp"),
        "{text}"
    );
    assert!(
        describe_mcp(MCP_REMOVE_TOOL, &json!({"name": "diagrams"}))
            .unwrap()
            .contains("`diagrams`")
    );
}

#[test]
fn the_owner_can_switch_on_the_stable_prompt_from_the_chat() {
    let (_dir, path) = file_with("theme: dark\n");
    let out = set(&path, "context_fold.stable_prompt", json!(true)).unwrap();
    assert_eq!(out["now"], json!(true));
    let config = HqConfig::load_from_path(&path).unwrap();
    assert!(config.context_fold.stable_prompt);
}
