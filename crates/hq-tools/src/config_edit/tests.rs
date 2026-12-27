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
    // The one repository list of `github_write` is the single exception (owner-asked, 2026-12-20):
    // a refusal "that repository is not allowed" has to have a way through from the phone, and the
    // owner's card names the repository. Nothing else of `github_write` may be listed.
    for k in KEYS.iter().filter(|k| k.path != "github_write.repos") {
        for banned in [
            "github_write",
            "governance",
            "skills",
            "token",
            "key",
            "secret",
            "password",
            "origins",
            "mcp_connector",
            "edge_apps",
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
            Ty::List(_) => assert!(at.is_array(), "{}", k.path),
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
        "github_write.token",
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

/// `readable` and `agent_readable` can lift credential hiding, `writable` and `loopback_ports`
/// widen a strict helper: none of them, nor any other host setting, may join the list.
#[test]
fn the_only_host_settings_the_chat_may_change_are_the_listed_ones() {
    let host: Vec<&str> = KEYS
        .iter()
        .map(|k| k.path)
        .filter(|p| p.starts_with("agent_host"))
        .collect();
    assert_eq!(
        host,
        [
            "agent_host.sandbox.mode",
            "agent_host.sandbox.profile",
            "agent_host.sandbox.hide_credentials",
            "agent_host.sandbox.strict_paths",
            "agent_host.sandbox.allow_domains",
            "agent_host.unsandboxed.trusted_hosts",
            "agent_host.open_hosts",
            "agent_host.publish.merge.on_green",
            "agent_host.publish.repos",
        ]
    );
}

#[test]
fn trusting_a_computer_says_what_it_allows() {
    let (_dir, path) = file_with("theme: dark\n");
    let key = "agent_host.unsandboxed.trusted_hosts";
    let card =
        describe_config(&json!({"action": "set", "key": key, "value": ["termux-box"]})).unwrap();
    assert!(card.contains("UNSANDBOXED HELPERS WITH NO CARD"), "{card}");
    set(&path, key, json!(["termux-box"])).unwrap();
    let config = HqConfig::load_from_path(&path).unwrap();
    assert!(config.agent_host.unsandboxed.trusts("termux-box"));
    // Stop everything empties the list, and writes nothing when it is empty already.
    assert_eq!(forget_trusted_hosts_in(&path).unwrap(), 1);
    let config = HqConfig::load_from_path(&path).unwrap();
    assert!(!config.agent_host.unsandboxed.trusts("termux-box"));
    assert_eq!(forget_trusted_hosts_in(&path).unwrap(), 0);
}

#[test]
fn opening_a_computer_says_what_stops_asking_and_it_can_be_taken_back() {
    let (_dir, path) = file_with("theme: dark\n");
    let key = "agent_host.open_hosts";
    let card = describe_config(&json!({"action": "set", "key": key, "value": ["box"]})).unwrap();
    assert!(card.contains("THIS STOPS MOST CARDS"), "{card}");
    set(&path, key, json!(["box"])).unwrap();
    set(
        &path,
        "agent_host.unsandboxed.trusted_hosts",
        json!(["box"]),
    )
    .unwrap();
    let config = HqConfig::load_from_path(&path).unwrap();
    assert!(config.agent_host.is_open("box"));
    assert_eq!(forget_trusted_hosts_in(&path).unwrap(), 2);
    let config = HqConfig::load_from_path(&path).unwrap();
    assert!(!config.agent_host.is_open("box"));
}

#[test]
fn merge_on_green_is_a_list_of_repositories_and_its_card_says_what_it_allows() {
    let (_dir, path) = file_with("theme: dark\n");
    // Not a repository name: refused, nothing written.
    for bad in [
        json!("acme/app"),
        json!(["acme"]),
        json!(["https://x.example/a/b/c"]),
        json!([" "]),
    ] {
        assert!(set(&path, "agent_host.publish.merge.on_green", bad).is_err());
    }
    let out = set(
        &path,
        "agent_host.publish.merge.on_green",
        json!(["Acme/App"]),
    )
    .unwrap();
    assert_eq!(out["now"], json!(["Acme/App"]));
    let config = HqConfig::load_from_path(&path).unwrap();
    assert!(config.agent_host.publish.merges_on_green("acme/app"));
    assert!(!config.agent_host.publish.merges_on_green("acme/other"));
    // Default off: the shipped config merges nothing on its own.
    assert!(
        !HqConfig::default()
            .agent_host
            .publish
            .merges_on_green("acme/app")
    );
    let card = describe_config(&json!({
        "action": "set",
        "key": "agent_host.publish.merge.on_green",
        "value": ["acme/app"],
    }))
    .unwrap();
    assert!(card.contains("NO CARD"), "{card}");
    let off = describe_config(&json!({
        "action": "set",
        "key": "agent_host.publish.merge.on_green",
        "value": [],
    }))
    .unwrap();
    assert!(
        !off.contains("NO CARD"),
        "turning it off is not a warning: {off}"
    );
}

/// A refusal that says "that repository is not allowed" has a way through from the phone: the owner
/// allows one named repository on a card that says what it lets HQ do. Nothing else about publishing
/// or writing can be set this way.
#[test]
fn a_repository_can_be_allowed_for_writing_and_publishing_on_a_card() {
    let (_dir, path) = file_with("theme: dark\n");
    for key in ["github_write.repos", "agent_host.publish.repos"] {
        assert!(set(&path, key, json!(["not a repo"])).is_err(), "{key}");
        set(&path, key, json!(["Acme/App"])).unwrap();
        let card =
            describe_config(&json!({"action": "set", "key": key, "value": ["acme/app"]})).unwrap();
        assert!(card.contains("lets HQ"), "{key}: {card}");
    }
    let config = HqConfig::load_from_path(&path).unwrap();
    assert_eq!(config.github_write.repos, ["Acme/App"]);
    assert_eq!(config.agent_host.publish.repos, ["Acme/App"]);
    // Nothing that turns publishing or merging on or off, or lifts a size or day limit.
    for key in [
        "agent_host.publish.enabled",
        "agent_host.publish.merge.enabled",
        "agent_host.publish.max_files",
        "agent_host.publish.ask_first",
        "agent_host.publish.never_merge",
    ] {
        assert!(set(&path, key, json!(true)).is_err(), "{key}");
    }
}

#[test]
fn get_shows_the_sandbox_settings_with_their_values() {
    let (_dir, path) = file_with(
        "agent_host:\n  sandbox:\n    profile: strict\n    allow_domains:\n      - pub.dev\n",
    );
    let out = run_config(&path, &json!({"action": "get"})).unwrap();
    let list = out["settings"].as_array().unwrap();
    let value = |key: &str| {
        list.iter()
            .find(|s| s["key"] == key)
            .unwrap_or_else(|| panic!("{key} missing"))
            .clone()
    };
    assert_eq!(
        value("agent_host.sandbox.profile")["value"],
        json!("strict")
    );
    assert_eq!(
        value("agent_host.sandbox.hide_credentials")["value"],
        json!(true)
    );
    assert_eq!(value("agent_host.sandbox.strict_paths")["value"], json!([]));
    assert_eq!(
        value("agent_host.sandbox.allow_domains")["value"],
        json!(["pub.dev"])
    );
    assert!(
        value("agent_host.sandbox.mode")["what"]
            .as_str()
            .unwrap()
            .contains("strongly recommended")
    );
}

#[test]
fn the_profile_changes_with_the_owners_yes_and_the_reply_says_when_it_applies() {
    let before =
        "# mine\nagent_host:\n  default_host: native\n  sandbox:\n    profile: strict # tight\n";
    let (_dir, path) = file_with(before);
    let out = set(&path, "agent_host.sandbox.profile", json!("open")).unwrap();
    assert_eq!(
        (out["was"].clone(), out["now"].clone()),
        (json!("strict"), json!("open"))
    );
    assert!(out["note"].as_str().unwrap().contains("no restart"));
    let backup = out["backup"].as_str().unwrap();
    assert_eq!(std::fs::read_to_string(backup).unwrap(), before);
    let cfg = HqConfig::load_from_path(&path).unwrap();
    assert_eq!(
        cfg.agent_host.sandbox.profile,
        hq_core::config::SandboxProfile::Open
    );
    assert!(
        std::fs::read_to_string(&path)
            .unwrap()
            .starts_with("# mine\n")
    );
}

#[test]
fn a_bad_sandbox_value_is_refused_before_anything_is_written() {
    let before = "agent_host:\n  sandbox:\n    profile: strict\n";
    let (_dir, path) = file_with(before);
    for (key, value) in [
        ("agent_host.sandbox.profile", json!("wide")),
        ("agent_host.sandbox.mode", json!("container")),
        ("agent_host.sandbox.hide_credentials", json!("no")),
        ("agent_host.sandbox.allow_domains", json!("pub.dev")),
        (
            "agent_host.sandbox.allow_domains",
            json!(["https://pub.dev"]),
        ),
        ("agent_host.sandbox.allow_domains", json!(["pub.dev/x"])),
        ("agent_host.sandbox.allow_domains", json!(["pub.dev:0"])),
        ("agent_host.sandbox.allow_domains", json!([7])),
        ("agent_host.sandbox.strict_paths", json!(["clients"])),
        ("agent_host.sandbox.strict_paths", json!(["~/a\nb"])),
        (
            "agent_host.sandbox.strict_paths",
            json!(vec!["/x"; LIST_MAX_ITEMS + 1]),
        ),
    ] {
        assert!(set(&path, key, value.clone()).is_err(), "{key} = {value}");
    }
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    assert!(backups(&path).is_empty());
}

#[test]
fn a_list_replaces_block_and_flow_lists_and_fills_a_missing_section() {
    let cases = [
        (
            "agent_host:\n  sandbox:\n    allow_domains:\n      - a.dev\n      # old\n      - b.dev\n    profile: strict\n",
            true,
        ),
        (
            "agent_host:\n  sandbox:\n    allow_domains:\n    - a.dev\n    - b.dev\n    profile: strict\n",
            true,
        ),
        (
            "agent_host:\n  sandbox:\n    allow_domains: [a.dev]\n    profile: strict\n",
            true,
        ),
        (
            "agent_host:\n  sandbox:\n    allow_domains:\n    profile: strict\n",
            true,
        ),
        ("agent_host:\n  sandbox:\n    profile: strict\n", true),
        ("agent_host:\n  default_host: native\n", false),
        ("", false),
    ];
    for (before, strict) in cases {
        let (_dir, path) = file_with(before);
        set(
            &path,
            "agent_host.sandbox.allow_domains",
            json!(["pub.dev", "*.example.com:8443", "pub.dev"]),
        )
        .unwrap_or_else(|e| panic!("{before:?}: {e}"));
        let cfg = HqConfig::load_from_path(&path).unwrap().agent_host.sandbox;
        assert_eq!(
            cfg.allow_domains,
            ["pub.dev", "*.example.com:8443"],
            "{before:?}"
        );
        assert_eq!(
            cfg.profile == hq_core::config::SandboxProfile::Strict,
            strict,
            "{before:?}"
        );
        set(
            &path,
            "agent_host.sandbox.strict_paths",
            json!(["~/clients/*", "/srv/a b#c"]),
        )
        .unwrap();
        let cfg = HqConfig::load_from_path(&path).unwrap().agent_host.sandbox;
        assert_eq!(cfg.strict_paths, ["~/clients/*", "/srv/a b#c"]);
        set(&path, "agent_host.sandbox.allow_domains", json!([])).unwrap();
        let cfg = HqConfig::load_from_path(&path).unwrap().agent_host.sandbox;
        assert!(cfg.allow_domains.is_empty());
    }
}

#[test]
fn a_config_that_fails_to_reload_after_the_swap_is_put_back_as_it_was() {
    let before = "# keep me\nagent_host:\n  sandbox:\n    profile: strict\n";
    let (_dir, path) = file_with(before);
    let live = path.clone();
    let err = commit_with(&path, "agent_host:\n  sandbox:\n    profile: open\n", |p| {
        if p == live {
            anyhow::bail!("simulated reload failure")
        }
        Ok(())
    })
    .unwrap_err()
    .to_string();
    assert!(err.contains("the old one is back"), "{err}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

#[test]
fn the_card_warns_about_every_change_that_loosens_the_sandbox() {
    let card = |key: &str, value: Value| {
        describe_config(&json!({"action": "set", "key": key, "value": value})).unwrap()
    };
    let none = card("agent_host.sandbox.mode", json!("none"));
    assert!(
        none.contains("WARNING") && none.contains("to none"),
        "{none}"
    );
    assert!(card("agent_host.sandbox.profile", json!("open")).contains("loosens"));
    assert!(card("agent_host.sandbox.hide_credentials", json!(false)).contains("ssh keys"));
    let domains = card("agent_host.sandbox.allow_domains", json!(["pub.dev"]));
    assert!(
        domains.contains("[\"pub.dev\"]") && domains.contains("reach"),
        "{domains}"
    );
    for (key, value) in [
        ("agent_host.sandbox.mode", json!("process")),
        ("agent_host.sandbox.profile", json!("strict")),
        ("agent_host.sandbox.hide_credentials", json!(true)),
    ] {
        let text = card(key, value);
        assert!(
            !text.contains("loosens") && !text.contains("WARNING"),
            "{text}"
        );
    }
}

#[cfg(unix)]
fn mode_of(path: &Path) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

/// A config that was left world-readable (an older install, a hand edit, a copied file) must not
/// pass that mode on to its backups, nor keep it after HQ rewrites it.
#[cfg(unix)]
#[test]
fn the_config_and_its_backup_are_owner_only_even_when_the_old_file_was_not() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, path) = file_with("daemon:\n  reminders: true\n");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    set(&path, "daemon.reminders", json!(false)).unwrap();
    assert_eq!(mode_of(&path), 0o600);
    let kept = backups(&path);
    assert_eq!(kept.len(), 1);
    assert_eq!(
        mode_of(&kept[0].1),
        0o600,
        "the backup holds the same secrets"
    );
}

#[cfg(unix)]
#[test]
fn a_config_put_back_after_a_failed_reload_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let (_dir, path) = file_with("daemon:\n  reminders: true\n");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    let calls = std::cell::Cell::new(0);
    // The check of the staged text passes; the reload of the swapped file fails.
    let result = commit_with(&path, "daemon:\n  reminders: false\n", |_| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            Ok(())
        } else {
            bail!("boom")
        }
    });
    assert!(result.is_err());
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "daemon:\n  reminders: true\n"
    );
    assert_eq!(mode_of(&path), 0o600);
}

#[tokio::test]
async fn a_setting_that_cannot_be_written_is_refused_before_the_owner_is_asked() {
    let ok = |args: Value| async move { ConfigEditTool.validate(&args).await.is_ok() };
    let set = |key: &str, value: Value| json!({"action": "set", "key": key, "value": value});
    assert!(ok(json!({"action": "get"})).await);
    assert!(ok(set("github_write.repos", json!(["acme/app"]))).await);
    assert!(!ok(set("github_write.repos", json!("acme/app"))).await);
    assert!(!ok(set("no.such.key", json!(true))).await);
    assert!(!ok(json!({"action": "set", "key": "github_write.repos"})).await);
}

#[test]
fn a_server_that_cannot_be_added_or_removed_is_found_without_writing() {
    let (_dir, path) =
        file_with("remote_mcp:\n  - name: notes\n    url: https://example.com/mcp\n");
    let before = std::fs::read_to_string(&path).unwrap();
    let server = |name: &str, url: &str| json!({"name": name, "url": url});
    assert!(added(&before, &server("other", "https://example.com/other")).is_ok());
    assert!(added(&before, &server("other", "http://example.com/other")).is_err());
    assert!(added(&before, &server("notes", "https://example.com/other")).is_err());
    assert!(removed(&before, &json!({"name": "notes"})).is_ok());
    assert!(removed(&before, &json!({"name": "gone"})).is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
}

fn signed_in<'a>(name: &'a str, url: &'a str, on_its_own: bool) -> SignedInServer<'a> {
    SignedInServer {
        name,
        url,
        item: Some(name),
        on_its_own,
    }
}

#[test]
fn a_tool_the_owner_signed_in_to_is_put_in_renewed_and_taken_out() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("config.yaml");
    std::fs::write(&file, "# mine\ndefault_model: relay\n").unwrap();
    let url = "https://mcp.example.com/mcp";
    put_signed_in(&file, &signed_in("notes", url, true)).unwrap();
    // Signing in again replaces the entry, and says what the owner chose this time.
    put_signed_in(&file, &signed_in("notes", url, false)).unwrap();
    let servers = HqConfig::load_from_path(&file).unwrap().remote_mcp;
    assert_eq!(servers.len(), 1);
    assert_eq!(servers[0].api_key.as_deref(), Some("lockbox:notes"));
    assert!(servers[0].live_user_turn_only);
    // The same name for another place is another tool.
    let other = signed_in("notes", "https://other.example.com/mcp", true);
    assert!(check_signed_in(&file, &other).is_err());
    drop_signed_in(&file, "something").unwrap();
    assert_eq!(HqConfig::load_from_path(&file).unwrap().remote_mcp.len(), 1);
    drop_signed_in(&file, "notes").unwrap();
    assert!(
        HqConfig::load_from_path(&file)
            .unwrap()
            .remote_mcp
            .is_empty()
    );
    assert!(
        std::fs::read_to_string(&file)
            .unwrap()
            .starts_with("# mine\n")
    );
}

#[test]
fn a_tool_with_a_key_the_owner_wrote_is_left_alone() {
    let url = "https://mcp.example.com/mcp";
    let mine = format!("remote_mcp:\n  - name: notes\n    url: {url}\n    api_key: planted\n");
    assert!(with_signed_in(&mine, &signed_in("notes", url, true)).is_err());
    for name in ["lockbox", "hq", "Notes", ""] {
        assert!(
            with_signed_in("", &signed_in(name, url, true)).is_err(),
            "{name}"
        );
    }
}
