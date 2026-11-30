mod common;

use common::{dir_with, manifest, problems, write_manifest};
use hq_pack::{
    DEFAULT_KEYS, MAX_MANIFEST_BYTES, Problem, is_denied_default, load_dir, validate_bytes,
    validate_text,
};

fn has(ps: &[Problem], want: &Problem) -> bool {
    ps.contains(want)
}

fn yaml_mentions(ps: &[Problem], needle: &str) -> bool {
    ps.iter()
        .any(|p| matches!(p, Problem::Yaml(m) if m.contains(needle)))
}

// ---- the directory ----

#[test]
fn refuses_an_extra_file() {
    let dir = dir_with(manifest("").as_bytes());
    std::fs::write(dir.path().join("run.sh"), "echo hi").unwrap();
    assert_eq!(
        load_dir(dir.path()).unwrap_err(),
        [Problem::ExtraEntry("run.sh".into())]
    );
}

#[test]
fn refuses_a_hidden_file() {
    let dir = dir_with(manifest("").as_bytes());
    std::fs::write(dir.path().join(".DS_Store"), "x").unwrap();
    assert_eq!(
        load_dir(dir.path()).unwrap_err(),
        [Problem::ExtraEntry(".DS_Store".into())]
    );
}

#[test]
fn refuses_a_subdirectory() {
    let dir = dir_with(manifest("").as_bytes());
    std::fs::create_dir(dir.path().join("assets")).unwrap();
    assert_eq!(
        load_dir(dir.path()).unwrap_err(),
        [Problem::ExtraEntry("assets".into())]
    );
}

#[test]
fn refuses_a_directory_named_like_the_manifest() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("pack.yaml")).unwrap();
    let ps = load_dir(dir.path()).unwrap_err();
    assert!(has(&ps, &Problem::ExtraEntry("pack.yaml".into())), "{ps:?}");
}

#[test]
fn refuses_a_missing_manifest_and_a_missing_directory() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(
        load_dir(dir.path()).unwrap_err(),
        [Problem::MissingManifest]
    );
    assert_eq!(
        load_dir(&dir.path().join("nope")).unwrap_err(),
        [Problem::NotADirectory]
    );
    let file = dir.path().join("f");
    std::fs::write(&file, "x").unwrap();
    assert_eq!(load_dir(&file).unwrap_err(), [Problem::NotADirectory]);
}

#[cfg(unix)]
#[test]
fn refuses_a_symlinked_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    write_manifest(other.path(), manifest("").as_bytes());
    std::os::unix::fs::symlink(other.path().join("pack.yaml"), dir.path().join("pack.yaml"))
        .unwrap();
    assert_eq!(
        load_dir(dir.path()).unwrap_err(),
        [Problem::Symlink("pack.yaml".into())]
    );
}

#[cfg(unix)]
#[test]
fn refuses_a_symlinked_pack_dir() {
    let real = dir_with(manifest("").as_bytes());
    let holder = tempfile::tempdir().unwrap();
    let link = holder.path().join("link");
    std::os::unix::fs::symlink(real.path(), &link).unwrap();
    assert_eq!(
        load_dir(&link).unwrap_err(),
        [Problem::Symlink("the pack directory".into())]
    );
    // A trailing slash or dot makes lstat follow the link, so the path itself is refused.
    for tail in ["/", "/."] {
        let path = format!("{}{tail}", link.display());
        assert_eq!(
            load_dir(std::path::Path::new(&path)).unwrap_err(),
            [Problem::NotADirectory],
            "{path}"
        );
    }
    let real_slash = format!("{}/", real.path().display());
    assert_eq!(
        load_dir(std::path::Path::new(&real_slash)).unwrap_err(),
        [Problem::NotADirectory]
    );
}

#[cfg(unix)]
#[test]
fn refuses_a_world_writable_manifest() {
    use std::os::unix::fs::PermissionsExt;
    let dir = dir_with(manifest("").as_bytes());
    let path = dir.path().join("pack.yaml");
    for mode in [0o666, 0o664, 0o646] {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(
            load_dir(dir.path()).unwrap_err(),
            [Problem::GroupOrWorldWritable("pack.yaml".into())],
            "{mode:o}"
        );
    }
}

#[cfg(unix)]
#[test]
fn refuses_a_group_or_world_writable_pack_dir() {
    use std::os::unix::fs::PermissionsExt;
    let dir = dir_with(manifest("").as_bytes());
    for mode in [0o777, 0o770 | 0o020, 0o702] {
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        assert_eq!(
            load_dir(dir.path()).unwrap_err(),
            [Problem::GroupOrWorldWritable("the pack directory".into())],
            "{mode:o}"
        );
    }
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(load_dir(dir.path()).is_ok());
}

#[cfg(unix)]
#[test]
fn refuses_a_hard_linked_manifest() {
    let dir = dir_with(manifest("").as_bytes());
    let other = tempfile::tempdir().unwrap();
    std::fs::hard_link(dir.path().join("pack.yaml"), other.path().join("copy")).unwrap();
    assert_eq!(load_dir(dir.path()).unwrap_err(), [Problem::HardLinked]);
}

#[test]
fn refuses_a_manifest_over_256_kib() {
    let mut text = manifest("");
    text.push_str(&"#".repeat(MAX_MANIFEST_BYTES as usize));
    let over = text.len() as u64;
    let dir = dir_with(text.as_bytes());
    assert_eq!(load_dir(dir.path()).unwrap_err(), [Problem::TooLarge(over)]);
    assert_eq!(validate_text(&text).unwrap_err(), [Problem::TooLarge(over)]);
    assert_eq!(
        validate_bytes(text.as_bytes()).unwrap_err(),
        [Problem::TooLarge(over)]
    );
}

#[test]
fn a_manifest_of_exactly_the_limit_is_read() {
    let mut text = manifest("");
    let pad = MAX_MANIFEST_BYTES as usize - text.len() - 1;
    text.push('#');
    text.push_str(&"#".repeat(pad));
    assert_eq!(text.len() as u64, MAX_MANIFEST_BYTES);
    assert!(load_dir(dir_with(text.as_bytes()).path()).is_ok());
}

#[test]
fn refuses_non_utf8() {
    let mut bytes = manifest("").into_bytes();
    bytes.extend_from_slice(&[0xff, 0xfe, 0x80]);
    let dir = dir_with(&bytes);
    assert_eq!(load_dir(dir.path()).unwrap_err(), [Problem::NotUtf8]);
    assert_eq!(validate_bytes(&bytes).unwrap_err(), [Problem::NotUtf8]);
}

// ---- the YAML ----

#[test]
fn refuses_unknown_top_level_key() {
    let ps = problems("script: rm -rf /");
    assert!(yaml_mentions(&ps, "unknown field `script`"), "{ps:?}");
}

#[test]
fn refuses_unknown_nested_key() {
    let ps = problems("brand:\n  tokens:\n    sparkle: \"#000000\"");
    assert!(yaml_mentions(&ps, "unknown field `sparkle`"), "{ps:?}");
    let ps = problems("brand:\n  logo: x.png");
    assert!(yaml_mentions(&ps, "unknown field `logo`"), "{ps:?}");
}

#[test]
fn refuses_a_yaml_tag() {
    // serde_yaml keeps `!custom` as a tag but drops `!!binary` and the other `!!` ones, so the text
    // scan is what refuses them all.
    for tagged in [
        "brand:\n  app_name: !!binary Zm9v",
        "brand:\n  app_name: !custom value",
        "brand:\n  app_name: !!python/object:os.system x",
        "brand:\n  app_name: !!str abc",
        "brand:\n  app_name: ! abc",
        "tools:\n  categories: [!custom a]",
        "tools:\n  categories:\n    - !!str a",
        "brand: !!map {}",
        "brand:\n  app_name: Rock 'n Roll\ntools:\n  categories: [!!str tasks]",
        "tools:\n  categories: [!!str tasks]\nbrand:\n  app_name: Rock 'n Roll",
        "brand: !!map\n  mode: dark",
        "tools:\n  categories: !!seq [a]",
        "brand:\n  app_name: >-\n    text\ntools:\n  categories: [!!str a]",
    ] {
        let ps = validate_text(&manifest(tagged)).unwrap_err();
        assert_eq!(ps, [Problem::YamlTag], "{tagged}");
    }
}

#[test]
fn refuses_a_tag_after_a_byte_order_mark_and_a_tag_directive() {
    let body = "schema: 1\nname: n\nversion: \"1\"\n";
    for text in [
        format!("\u{FEFF}!!map\n{body}"),
        format!("%TAG !e! tag:example.com,2000:\n---\n{body}"),
        format!("%TAG ! tag:example.com,2000:\n--- !x\n{body}"),
    ] {
        assert_eq!(
            validate_text(&text).unwrap_err(),
            [Problem::YamlTag],
            "{text:?}"
        );
    }
}

#[test]
fn a_bang_inside_quotes_a_comment_or_a_word_is_not_a_tag() {
    for fine in [
        "brand:\n  app_name: \"Hello !\"",
        "brand:\n  app_name: 'Hello !x'",
        "brand:\n  app_name: 'It''s !x'",
        "brand:\n  app_name: Wow!",
        "brand:\n  app_name: it's fine",
        "# a comment with !tag in it\nbrand: {}",
        "brand:\n  app_name: Fine # trailing !comment",
        "strings:\n  state_connected: \"Connected \\\" !x\"",
        "brand:\n  app_name: Rock 'n Roll\nstrings:\n  state_connected: 'Connected !'",
        "brand:\n  app_name: >-\n    Hello !x",
    ] {
        assert!(validate_text(&manifest(fine)).is_ok(), "{fine}");
    }
}

#[test]
fn refuses_an_alias_bomb() {
    let mut text = String::from(
        "schema: 1\nname: n\nversion: \"1\"\nx0: &a0 [\"lol\",\"lol\",\"lol\",\"lol\",\"lol\",\"lol\",\"lol\",\"lol\",\"lol\"]\n",
    );
    for i in 1..9 {
        let prev = format!("*a{}", i - 1);
        let items = vec![prev; 9].join(",");
        text.push_str(&format!("x{i}: &a{i} [{items}]\n"));
    }
    assert!(text.len() < 2000);
    let started = std::time::Instant::now();
    let ps = validate_text(&text).unwrap_err();
    assert!(
        started.elapsed().as_secs() < 30,
        "took {:?}",
        started.elapsed()
    );
    assert!(yaml_mentions(&ps, "repetition limit"), "{ps:?}");
}

#[test]
fn refuses_wrong_schema() {
    assert_eq!(
        validate_text("schema: 2\nname: n\nversion: \"1\"\nfuture: yes\n").unwrap_err(),
        [Problem::Schema(2)]
    );
    assert_eq!(
        validate_text("schema: 0\nname: n\nversion: \"1\"\n").unwrap_err(),
        [Problem::Schema(0)]
    );
    assert_eq!(
        validate_text("schema: -1\nname: n\nversion: \"1\"\n").unwrap_err(),
        [Problem::Schema(u32::MAX)]
    );
    assert!(yaml_mentions(
        &validate_text("name: n\nversion: \"1\"\n").unwrap_err(),
        "schema"
    ));
    assert!(matches!(
        validate_text("schema: one\nname: n\nversion: \"1\"\n").unwrap_err()[0],
        Problem::Yaml(_)
    ));
}

#[test]
fn refuses_a_manifest_that_is_not_a_mapping() {
    for text in ["", "- a\n- b", "just text", "null", "[1, 2]"] {
        assert!(
            matches!(validate_text(text).unwrap_err()[0], Problem::Yaml(_)),
            "{text:?}"
        );
    }
}

#[test]
fn refuses_a_bad_name_and_version() {
    for name in [
        "",
        "Upper",
        "has space",
        "under_score",
        &"a".repeat(41),
        "é",
    ] {
        let text = format!("schema: 1\nname: {name:?}\nversion: \"1\"\n");
        assert_eq!(
            validate_text(&text).unwrap_err(),
            [Problem::BadName],
            "{name:?}"
        );
    }
    for version in ["", "1 0", &"1".repeat(21), "v1;x"] {
        let text = format!("schema: 1\nname: n\nversion: {version:?}\n");
        assert_eq!(
            validate_text(&text).unwrap_err(),
            [Problem::BadVersion],
            "{version:?}"
        );
    }
}

#[test]
fn refuses_a_bad_app_name() {
    for name in [
        "",
        "   ",
        "a\\nb",
        "see http://x",
        "//x",
        "100%",
        "\\u200B",
        "\\u202E \\u2060",
        "a\\u202Eb",
        &"n".repeat(41),
    ] {
        let ps = problems(&format!("brand:\n  app_name: \"{name}\""));
        assert!(
            matches!(&ps[0], Problem::BadText { field, .. } if field == "brand.app_name"),
            "{name:?}: {ps:?}"
        );
    }
}

// ---- colors ----

#[test]
fn refuses_a_non_hex_color() {
    for bad in [
        "red",
        "#fff",
        "url(x)",
        "#000000; background:url(x)",
        "var(--x)",
    ] {
        let ps = problems(&format!("brand:\n  tokens:\n    accent: {bad:?}"));
        assert!(
            ps.iter()
                .any(|p| matches!(p, Problem::BadColor { token: "accent", value } if value == bad)),
            "{bad}: {ps:?}"
        );
    }
}

#[test]
fn a_non_string_color_is_refused() {
    let ps = problems("brand:\n  tokens:\n    accent: 123456");
    assert!(matches!(ps[0], Problem::Yaml(_)), "{ps:?}");
}

#[test]
fn refuses_low_contrast() {
    let low = |ps: &[Problem], fg: &str, bg: &str| {
        ps.iter()
            .any(|p| matches!(p, Problem::LowContrast { fg: f, bg: b, .. } if *f == fg && *b == bg))
    };
    let ps = problems("brand:\n  mode: light\n  tokens:\n    ink: \"#777777\"");
    assert!(
        low(&ps, "ink", "surface_000") && low(&ps, "ink", "surface_100"),
        "{ps:?}"
    );
    let ps = problems("brand:\n  tokens:\n    accent: \"#222222\"");
    assert!(low(&ps, "on_accent", "accent"), "{ps:?}");
    let ps = problems("brand:\n  tokens:\n    line: \"#222222\"");
    assert!(low(&ps, "line", "surface_000"), "{ps:?}");
    for (tokens, fg, bg) in [
        (
            "danger: \"#FFFFFF\"\n    on_danger: \"#FFFFFF\"",
            "on_danger",
            "danger",
        ),
        ("surface_200: \"#FFFFFF\"", "ink", "surface_200"),
        ("ink_muted: \"#000000\"", "ink_muted", "surface_000"),
        ("ink_muted: \"#231F20\"", "ink_muted", "surface_100"),
        ("link: \"#000000\"", "link", "surface_000"),
        (
            "danger: \"#000000\"\n    on_danger: \"#FFFFFF\"",
            "danger",
            "surface_000",
        ),
        ("warn: \"#000000\"", "warn", "surface_000"),
    ] {
        let ps = problems(&format!("brand:\n  tokens:\n    {tokens}"));
        assert!(low(&ps, fg, bg), "{fg} on {bg}: {ps:?}");
    }
}

#[test]
fn a_line_just_over_three_to_one_passes_and_just_under_fails() {
    assert!(
        validate_text(&manifest(
            "brand:\n  mode: light\n  tokens:\n    line: \"#8A8A8A\""
        ))
        .is_ok()
    );
    let ps = problems("brand:\n  mode: light\n  tokens:\n    line: \"#9A9A9A\"");
    assert!(
        matches!(
            &ps[0],
            Problem::LowContrast {
                fg: "line",
                bg: "surface_000",
                ..
            }
        ),
        "{ps:?}"
    );
}

#[test]
fn a_bad_color_does_not_also_report_contrast() {
    let ps = problems("brand:\n  tokens:\n    ink: \"red\"");
    assert_eq!(ps.len(), 1, "{ps:?}");
}

// ---- strings ----

#[test]
fn refuses_an_unknown_string_key() {
    assert_eq!(
        problems("strings:\n  not_a_real_key: \"Hi\""),
        [Problem::UnknownString("not_a_real_key".into())]
    );
}

#[test]
fn refuses_a_placeholder_mismatch() {
    for text in ["No place here", "{place} and {extra}", "{other}"] {
        let ps = problems(&format!("strings:\n  document_title: {text:?}"));
        assert!(
            matches!(&ps[0], Problem::PlaceholderMismatch { key, expected, .. } if key == "document_title" && expected == &["place"]),
            "{text}: {ps:?}"
        );
    }
    let ps = problems("strings:\n  moved_notes:\n    other: \"many notes\"");
    assert!(
        matches!(&ps[0], Problem::PlaceholderMismatch { .. }),
        "{ps:?}"
    );
}

#[test]
fn refuses_a_plural_where_a_sentence_is_expected() {
    let ps = problems("strings:\n  state_connected:\n    one: a\n    other: b");
    assert_eq!(ps, [Problem::ShapeMismatch("state_connected".into())]);
}

#[test]
fn refuses_a_sentence_where_a_plural_is_expected() {
    let ps = problems("strings:\n  moved_notes: \"{n} notes\"");
    assert_eq!(ps, [Problem::ShapeMismatch("moved_notes".into())]);
}

#[test]
fn refuses_a_bad_plural_form() {
    let ps = problems("strings:\n  moved_notes:\n    one: \"{n} note\"");
    assert!(
        matches!(
            &ps[0],
            Problem::BadText {
                reason: "needs an other form",
                ..
            }
        ),
        "{ps:?}"
    );
    let ps = problems("strings:\n  moved_notes:\n    lots: \"{n}\"\n    other: \"{n}\"");
    assert!(
        ps.iter().any(|p| matches!(
            p,
            Problem::BadText {
                reason: "is not a plural form",
                ..
            }
        )),
        "{ps:?}"
    );
}

#[test]
fn refuses_control_characters() {
    for text in [
        "a\\nb",
        "a\\tb",
        "a\\u0007b",
        "a\\u0000b",
        "Example\\u202Edleif",
        "a\\u2066b\\u2069",
        "a\\u200Eb",
        "a\\u200Bb",
        "a\\u00ADb",
        "a\\uFEFFb",
        "a\\u2028b",
        "a\\u2029b",
        "a\\u180Eb",
    ] {
        let ps = problems(&format!("strings:\n  state_connected: \"{text}\""));
        assert!(
            matches!(
                &ps[0],
                Problem::BadText {
                    reason: "has a control character",
                    ..
                }
            ),
            "{text}: {ps:?}"
        );
    }
}

#[test]
fn refuses_a_link_in_a_string() {
    for text in [
        "Go to https://example.com",
        "https\\uFF1A//example.com",
        "https:\\uFF0F\\uFF0Fexample.com",
        "//example.com",
        "see //example.com/login",
    ] {
        let ps = problems(&format!("strings:\n  state_connected: \"{text}\""));
        assert!(
            matches!(
                &ps[0],
                Problem::BadText {
                    reason: "has a link",
                    ..
                }
            ),
            "{text}: {ps:?}"
        );
    }
}

#[test]
fn a_string_of_only_invisible_characters_is_empty() {
    for text in ["\\u200B", "\\u200B \\u2060\\uFEFF", "\\u202E"] {
        let ps = problems(&format!("strings:\n  state_connected: \"{text}\""));
        assert!(
            matches!(
                &ps[0],
                Problem::BadText {
                    reason: "is empty",
                    ..
                }
            ),
            "{text}: {ps:?}"
        );
    }
}

#[test]
fn refuses_a_percent_sign_in_a_string() {
    let ps = problems("strings:\n  state_connected: \"100% %s\"");
    assert!(
        matches!(
            &ps[0],
            Problem::BadText {
                reason: "has a percent sign",
                ..
            }
        ),
        "{ps:?}"
    );
}

#[test]
fn refuses_an_overlong_string() {
    let ps = problems(&format!(
        "strings:\n  state_connected: \"{}\"",
        "a".repeat(501)
    ));
    assert!(
        matches!(
            &ps[0],
            Problem::BadText {
                reason: "is over 500 characters",
                ..
            }
        ),
        "{ps:?}"
    );
    assert!(
        validate_text(&manifest(&format!(
            "strings:\n  state_connected: \"{}\"",
            "a".repeat(500)
        )))
        .is_ok()
    );
}

#[test]
fn refuses_an_empty_string() {
    let ps = problems("strings:\n  state_connected: \"  \"");
    assert!(
        matches!(
            &ps[0],
            Problem::BadText {
                reason: "is empty",
                ..
            }
        ),
        "{ps:?}"
    );
}

// ---- lists, defaults, first run ----

#[test]
fn refuses_bad_tool_and_skill_lists() {
    for extra in [
        "tools:\n  categories: []",
        "tools:\n  categories: [Tasks]",
        "tools:\n  categories: [a, a]",
        "skills:\n  builtin: [\"../etc\"]",
    ] {
        let ps = problems(extra);
        assert!(matches!(&ps[0], Problem::BadText { .. }), "{extra}: {ps:?}");
    }
}

#[test]
fn refuses_every_forbidden_default() {
    let forbidden = [
        "api_key",
        "openrouter_api_key",
        "web_token",
        "web_port",
        "web_allowed_origins",
        "profile",
        "lite",
        "vault_path",
        "pack",
        "governance.bash.sandbox",
        "governance.bash.env_passthrough",
        "governance.bash.network",
        "governance.ask_owner",
        "governance.remote_mcp_ask",
        "governance.other",
        "providers.x.base_url",
        "backends",
        "remote_mcp",
        "github_write",
        "skills",
        "self_update",
        "backup",
        "relay",
        "mcp_connector",
        "bridge",
        "agent_host",
        "companies",
        "http_referer",
        "searxng_url",
        "web_search_peer",
        "task_peer",
        "url",
        "local_only",
        "Token",
        "x.secret",
        "x.password",
        "x.key_file",
        "mobile.api_key",
    ];
    for key in forbidden {
        assert!(is_denied_default(key), "{key}");
        let ps = problems(&format!("defaults:\n  {key:?}: true"));
        assert_eq!(ps, [Problem::ForbiddenDefault(key.into())], "{key}");
    }
}

#[test]
fn refuses_a_default_not_on_the_allowlist() {
    for key in [
        "log_level",
        "mobile.other",
        "default_modell",
        "",
        "mobile..data_saver",
        "mobile",
    ] {
        let ps = problems(&format!("defaults:\n  {key:?}: true"));
        assert_eq!(ps, [Problem::UnknownDefault(key.into())], "{key:?}");
    }
    assert!(!DEFAULT_KEYS.is_empty());
}

#[test]
fn refuses_a_default_value_that_is_not_a_scalar() {
    for value in [
        "[1, 2]",
        "{a: 1}",
        "null",
        ".inf",
        ".nan",
        &format!("\"{}\"", "x".repeat(201)),
        "\"a\\nb\"",
    ] {
        let ps = problems(&format!("defaults:\n  default_model: {value}"));
        assert_eq!(
            ps,
            [Problem::BadDefaultValue("default_model".into())],
            "{value}"
        );
    }
}

#[test]
fn refuses_an_empty_first_run() {
    assert_eq!(
        problems("first_run: []"),
        [Problem::BadText {
            field: "first_run".into(),
            reason: "is empty"
        }]
    );
}

#[test]
fn refuses_an_unknown_first_run_step() {
    assert_eq!(
        problems("first_run: [chat, bogus]"),
        [Problem::UnknownFirstRun("bogus".into())]
    );
    assert_eq!(
        problems("first_run: [chat, chat]"),
        [Problem::DuplicateFirstRun("chat".into())]
    );
}

#[test]
fn reports_every_problem_in_one_pass() {
    let ps = problems(
        "brand:\n  tokens:\n    accent: red\nstrings:\n  nope: x\nfirst_run: [bogus]\ndefaults:\n  token: x",
    );
    assert_eq!(ps.len(), 4, "{ps:?}");
}

#[test]
fn problem_messages_stay_short() {
    // Under libyaml's 1,024-character simple-key limit, so this reaches the pack's own check.
    let long = "x".repeat(1000);
    let ps = problems(&format!("strings:\n  {long}: a"));
    assert!(matches!(&ps[0], Problem::UnknownString(_)), "{ps:?}");
    assert!(ps.iter().all(|p| p.to_string().len() < 500), "{ps:?}");

    // An explicit key has no such limit; a plural form name must still be cut.
    let plural = hq_pack::catalogue()
        .iter()
        .find_map(|(k, e)| matches!(e, hq_pack::BaseEntry::Plural { .. }).then_some(k.clone()))
        .expect("a plural key");
    let long = "y".repeat(5000);
    let ps = problems(&format!(
        "strings:\n  {plural}:\n    ? {long}\n    : a\n    other: a"
    ));
    assert!(
        !ps.is_empty() && ps.iter().all(|p| p.to_string().len() < 500),
        "{ps:?}"
    );
}
