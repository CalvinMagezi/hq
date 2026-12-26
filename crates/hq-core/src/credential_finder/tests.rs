use super::*;
use rand::{Rng, RngCore, SeedableRng, rngs::StdRng};
use std::time::{Duration, Instant};

const ALICE: &str = "alice@example.com";
const KEY: LookKey = [7; 32];

fn look(text: &str) -> Vec<Finding> {
    super::look(text, &KEY)
}

fn take<'a>(text: &'a str, id: &str) -> Option<Taken<'a>> {
    super::take(text, id, &KEY)
}

fn take_out(text: &str, id: &str, marker: &str) -> Option<TakenOut> {
    super::take_out(text, id, marker, &KEY).ok()
}

fn planted(parts: &[&str]) -> String {
    parts.concat()
}

fn assert_hidden(findings: &[Finding], values: &[&str]) {
    let json = serde_json::to_string(findings).unwrap();
    let debug = format!("{findings:#?}");
    for value in values {
        assert!(!json.contains(value), "value leaked into JSON");
        assert!(!debug.contains(value), "value leaked into Debug");
    }
}

fn assert_take(text: &str, finding: &Finding, expected: &str) {
    let taken = take(text, &finding.id).unwrap();
    assert!(taken.value == expected, "wrong credential");
    assert!(text[taken.span.clone()] == *expected, "wrong byte span");
    let debug = format!("{taken:?}");
    assert!(!debug.is_empty());
    assert!(!debug.contains(expected), "value leaked into Taken Debug");
}

#[test]
fn finds_label_variants_and_exact_values() {
    let values = [
        (planted(&["ac", "me"]), "Password: ", "", ""),
        (planted(&["alice", " acme!?"]), "pass = ", "'", "'"),
        (
            planted(&["alice", " acme🦀"]),
            "**Password**: ",
            "\x60",
            "\x60 trailing prose",
        ),
        (
            planted(&["alice", ":acme="]),
            "- **Password**: ",
            "\"",
            "\"",
        ),
        (planted(&["é", "界", "☃", "🦀"]), "Password: ", "", ""),
    ];
    for (value, label, open, close) in values {
        let text = format!("é\r\n## acme\r\n{label}{open}{value}{close}\r\n");
        let findings = look(&text);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, Kind::Password);
        assert_eq!(findings[0].line, 3);
        assert!(findings[0].section.as_ref().unwrap().starts_with("#"));
        assert!(findings[0].accounts.is_empty());
        assert_take(&text, &findings[0], &value);
        assert_hidden(&findings, &[&value]);
    }
}

#[test]
fn recognizes_redactor_provider_shapes() {
    let body = planted(&["a1B2c3D4"]).repeat(10);
    let hex = ["01234567", "89abcdef"].concat().repeat(4);
    let cases = [
        ("sk-", &body[..24], Kind::ApiKey),
        ("ghp_", &body[..36], Kind::Token),
        ("gho_", &body[..36], Kind::Token),
        ("AKIA", "ABCD0123EFGH4567", Kind::ApiKey),
        ("github_pat_", &body[..32], Kind::Token),
        ("hqw_", hex.as_str(), Kind::Token),
        ("sk_live_", &body[..24], Kind::ApiKey),
        ("AIza", &body[..35], Kind::ApiKey),
        ("xoxb-", &body[..20], Kind::Token),
        ("123456789:", &body[..35], Kind::Token),
        ("glpat-", &body[..20], Kind::Token),
        ("hf_", &body[..30], Kind::Token),
        ("npm_", &body[..36], Kind::Token),
        ("ya29.", &body[..20], Kind::Token),
        ("GOCSPX-", &body[..24], Kind::ApiKey),
        ("gsk_", &body[..40], Kind::ApiKey),
        ("xai-", &body[..40], Kind::ApiKey),
        ("pplx-", &body[..40], Kind::ApiKey),
        ("tskey-auth-", &body[..12], Kind::ApiKey),
        ("sbp_", &hex[..40], Kind::Token),
        ("sb_secret_", &body[..24], Kind::ApiKey),
        ("whsec_", &body[..24], Kind::ApiKey),
    ];
    for (prefix, body, kind) in cases {
        let value = planted(&[prefix, body]);
        let text = format!("use {value} now");
        let findings = look(&text);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, kind);
        assert_take(&text, &findings[0], &value);
        assert_hidden(&findings, &[&value]);
    }
}

#[test]
fn recognizes_other_redactor_shapes() {
    let body = ["a1B2", "c3D4"].concat().repeat(4);
    let bot = format!("{}.{:.6}.{}", &body[..24], body, &body[..28]);
    let pem = format!("-----BEGIN RSA PRIVATE KEY-----\n{body}\n-----END RSA PRIVATE KEY-----");
    let url_password = planted(&["ac", "me"]);
    let assignment = planted(&["acme", "0123", "alice"]);
    let cases = [
        (format!("use {bot} now"), bot.as_str(), Kind::Token),
        (
            format!("Authorization: Bearer {body}"),
            body.as_str(),
            Kind::Token,
        ),
        (format!("PRIVATE_KEY={pem}"), pem.as_str(), Kind::PrivateKey),
        (
            format!("https://alice:{url_password}@example.com"),
            url_password.as_str(),
            Kind::UrlPassword,
        ),
        (
            format!("use ACME_TOKEN={assignment} now"),
            assignment.as_str(),
            Kind::Token,
        ),
    ];
    for (text, value, kind) in cases {
        let findings = look(&text);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].kind, kind);
        assert_take(&text, &findings[0], value);
        assert_hidden(&findings, &[value]);
    }
}

#[test]
fn pairs_only_clear_note_blocks_under_the_same_heading() {
    let value = planted(&["acme", " alice"]);
    for label in ["Email", "Username", "User", "Login"] {
        let text = format!("# acme\n{label}: {ALICE}\nPassword: {value}\n");
        let findings = look(&text);
        assert_eq!(findings[0].accounts[0].name, ALICE);
        assert_eq!(findings[0].accounts[0].line, 2);
        assert!(!findings[0].shared);
    }
    for between in ["## acme\n", "acme\n====\n", "User: alice\n"] {
        let text = format!("Email: {ALICE}\n{between}Password: {value}");
        assert!(look(&text)[0].accounts.is_empty());
    }
}

#[test]
fn shared_lists_are_ordered_deduplicated_and_section_scoped() {
    let value = planted(&["acme", " alice"]);
    let text = format!(
        "# acme\n- alice@example.com\nShared password: {value}\n- alice+acme@example.com (acme)\n1. {ALICE}\n- {ALICE}\n## acme\n- acme@example.com"
    );
    let findings = look(&text);
    assert_eq!(findings.len(), 1);
    assert!(findings[0].shared);
    assert_eq!(findings[0].accounts.len(), 2);
    assert_eq!(findings[0].accounts[0].line, 4);
    assert_eq!(findings[0].accounts[1].name, ALICE);
    assert_eq!(findings[0].accounts[1].line, 5);
    assert_hidden(&findings, &[&value]);
    let ambiguous = format!(
        "Shared password: {value}\n- {ALICE}\nShared password: {value}\n- acme@example.com"
    );
    assert!(look(&ambiguous).iter().all(|hit| hit.accounts.is_empty()));
}

#[test]
fn tables_pair_by_header_and_row() {
    let first = planted(&["acme", "|alice"]);
    let second = planted(&["alice", " acme"]);
    let text = format!(
        "# acme\n| Password | acme | Email |\n| :--- | --- | ---: |\n| \x60{first}\x60 | acme | {ALICE} |\n| {second} | acme | acme@example.com |\n## acme | alice\n| acme | acme | {ALICE} |"
    );
    let findings = look(&text);
    assert_eq!(findings.len(), 2);
    assert_eq!(findings[0].accounts[0].name, ALICE);
    assert_eq!(findings[0].accounts[0].line, 4);
    assert_eq!(findings[1].accounts[0].name, "acme@example.com");
    assert_take(&text, &findings[0], &first);
    assert_take(&text, &findings[1], &second);
    assert_hidden(&findings, &[&first, &second]);
    let no_edge_pipes = format!("User | Password\n--- | ---\nalice | {second}");
    assert_eq!(look(&no_edge_pipes)[0].accounts[0].name, "alice");
}

#[test]
fn json_pairs_objects_and_env_pairs_lines() {
    let first = planted(&["acme", " alice"]);
    let second = planted(&["acme", "+alice"]);
    let third = planted(&["alice", "-acme"]);
    let text = format!(
        "# acme\n{{\n\"user\":\"alice\", \"acme\":{{\"password\":\"{second}\"}},\n\"password\":\"{first}\"\n}}\n\nLOGIN=alice\nexport PASSWORD='{third}'\nACME_API_KEY='{}'\n",
        planted(&["acme", "🦀 alice"])
    );
    let findings = look(&text);
    assert_eq!(findings.len(), 4);
    assert!(findings[0].accounts.is_empty());
    assert_eq!(findings[1].accounts[0].line, 3);
    assert_eq!(findings[2].accounts[0].line, 7);
    assert_eq!(findings[3].kind, Kind::ApiKey);
    for (hit, value) in findings.iter().zip([second.as_str(), &first, &third]) {
        assert_take(&text, hit, value);
    }
    assert_hidden(&findings, &[&first, &second, &third]);
}

#[test]
fn reused_values_cannot_escape_their_original_span() {
    let email = planted(&["alice", "@example.com"]);
    let host = planted(&["example", ".com"]);
    let url = format!("https://{host}/acme");
    let label = planted(&["pass", "word"]);
    let mask = planted(&["[RE", "DACTED]"]);
    for value in [&email, &host, &url, &label, &mask] {
        let other = planted(&["alice", " acme"]);
        let text = format!(
            "# {value}\nPassword: \x60{value}\x60\n# acme {email} {value}\nUser: {email}\nPassword: \x60{other}\x60 prose {value} {url}"
        );
        let findings = look(&text);
        assert_eq!(findings.len(), 2);
        assert_take(&text, &findings[0], value);
        assert_hidden(&findings, &[value, &other]);
    }
}

#[test]
fn allowlist_exposes_only_safe_context() {
    let value = planted(&["alice", " acme"]);
    let text = format!(
        "# acme {ALICE} https://example.com/acme\nPassword: \x60{value}\x60 https://example.com/acme?alice=acme"
    );
    let findings = look(&text);
    assert_eq!(findings[0].context, "Password : [REDACTED] example.com");
    assert_eq!(
        findings[0].section.as_deref(),
        Some("# [REDACTED] alice@example.com example.com")
    );
    assert_hidden(&findings, &[&value, "/acme", "?alice"]);
}

#[test]
fn escaped_literals_return_source_bytes_and_suppress_decoded_reuse() {
    let value = planted(&["alice", "\\u0040", "example.com"]);
    let other = planted(&["acme", " alice"]);
    let text = format!("# {ALICE}\n{{\"password\":\"{value}\"}}\nUser: {ALICE}\nPassword: {other}");
    let findings = look(&text);
    assert_eq!(findings.len(), 2);
    assert_take(&text, &findings[0], &value);
    assert_hidden(&findings, &[&value, ALICE, &other]);
}

#[test]
fn ids_are_stable_unique_and_change_with_any_edit() {
    let value = planted(&["ab", "12", "cd"]);
    let text = format!("Password: {value}\nPassword: {value}");
    let first = look(&text);
    let again = look(&text);
    let edited = format!("{text}\nacme");
    let changed = look(&edited);
    assert_eq!(first[0].id, again[0].id);
    assert_ne!(first[0].id, first[1].id);
    assert_ne!(first[0].id, changed[0].id);
    assert!(take(&edited, &first[0].id).is_none());
    assert!(take(&text, "acme").is_none());
    assert_take(&text, &first[0], &value);
    assert_hidden(&first, &[&value]);
}

#[test]
fn randomized_files_never_redisplay_planted_values() {
    let mut rng = StdRng::seed_from_u64(94);
    for _ in 0..160 {
        let mut text = String::new();
        let mut values = Vec::new();
        for _ in 0..rng.gen_range(2..10) {
            let suffix: u64 = rng.next_u64();
            let value = match rng.gen_range(0..5) {
                0 => format!("alice+{suffix:x}@example.com"),
                1 => format!("https://{suffix:x}.example.com/acme"),
                2 => format!("alice {suffix:x} acme !🦀"),
                3 => format!("{suffix:016x}"),
                _ => format!("acme-{suffix:x}"),
            };
            text.push_str(&format!(
                "# {value}\nUser: {ALICE}\nPassword: \x60{value}\x60 {value}\n"
            ));
            values.push(value);
        }
        let findings = look(&text);
        assert_eq!(findings.len(), values.len());
        for (finding, value) in findings.iter().zip(&values) {
            assert_take(&text, finding, value);
        }
        assert_hidden(
            &findings,
            &values.iter().map(String::as_str).collect::<Vec<_>>(),
        );
    }
}

#[test]
fn empty_and_unremarkable_text_have_no_findings() {
    assert!(look("").is_empty());
    assert!(take("", "acme").is_none());
    assert!(
        look("# acme\nEmail: alice@example.com\nhttps://example.com\nmax_tokens: 4096").is_empty()
    );
}

#[test]
fn scans_a_megabyte_in_reasonable_time() {
    const MEBIBYTE: usize = 1024 * 1024;
    let value = planted(&["acme", "🦀alice"]);
    let line = "acme https://example.com/acme alice@example.com\n";
    let text = format!("{}Password: {value}\n", line.repeat(MEBIBYTE / line.len()));
    let start = Instant::now();
    let findings = look(&text);
    assert_eq!(findings.len(), 1);
    assert_take(&text, &findings[0], &value);
    assert!(start.elapsed() < Duration::from_secs(15));
}

#[test]
fn masks_protocol_fields_that_coincide_with_a_value() {
    for parts in [
        ["Pass", "word"],
        ["con", "text"],
        ["na", "me"],
        ["n", "ull"],
    ] {
        let value = planted(&parts);
        let text = format!("User: alice\nPassword: {value}");
        let findings = look(&text);
        assert_take(&text, &findings[0], &value);
        assert_hidden(&findings, &[&value]);
    }
}

#[test]
fn matches_the_width_of_markdown_code_delimiters() {
    let value = planted(&["alice", "\x60\x60\x60", "acme"]);
    let text = format!("Password: \x60\x60{value}\x60\x60 after");
    let findings = look(&text);
    assert_eq!(findings.len(), 1);
    assert_take(&text, &findings[0], &value);
    assert_hidden(&findings, &[&value]);
}

#[test]
fn malformed_json_does_not_hide_following_notes() {
    const MEBIBYTE: usize = 1024 * 1024;
    let value = planted(&["acme", "🦀alice"]);
    let text = format!("{}Password: {value}\n", "[\n".repeat(MEBIBYTE / 2));
    let start = Instant::now();
    let findings = look(&text);
    assert_eq!(findings.len(), 1);
    assert_take(&text, &findings[0], &value);
    assert!(start.elapsed() < Duration::from_secs(15));
}

#[test]
fn a_shared_password_is_paired_however_the_note_is_written() {
    let value = planted(&["acme", "-0123"]);
    for (label, quote) in [
        ("Shared password: ", ""),
        ("**Shared password**: ", "\x60"),
        ("**Shared password:** ", "\x60"),
        ("- **Shared password:** ", ""),
        ("Password (all accounts): ", ""),
        ("**Password** (same for all): ", "\x60"),
        ("Shared password for staging: ", ""),
    ] {
        for item in [
            "- alice@example.com",
            "- \x60alice@example.com\x60",
            "- Learner: alice@example.com",
            "- **Learner**: \x60alice@example.com\x60 (staging)",
            "1. **Learner:** alice@example.com",
        ] {
            let text = format!("# acme\n{label}{quote}{value}{quote}\n\n{item}\n");
            let findings = look(&text);
            assert_eq!(findings.len(), 1, "{label} {item}");
            assert_take(&text, &findings[0], &value);
            assert_eq!(findings[0].accounts.len(), 1, "{label} {item}");
            assert_eq!(findings[0].accounts[0].name, ALICE);
            assert!(!findings[0].doubtful);
            assert_hidden(&findings, &[&value]);
        }
    }
}

#[test]
fn a_value_that_may_hold_more_than_the_password_is_marked() {
    let value = planted(&["acme", "0123"]);
    for (text, doubtful) in [
        (format!("Password: {value} (staging)"), true),
        (format!("Password: {value}\\n"), true),
        (format!("Password: \x60{value}\x60 (staging)"), false),
        (format!("Password: {value}"), false),
    ] {
        assert_eq!(look(&text)[0].doubtful, doubtful);
    }
}

#[test]
fn every_address_beside_a_credential_is_listed_and_none_without_one() {
    let value = planted(&["acme", "@example.com"]);
    let text = format!(
        "# acme\nPassword: {value}\n## People\n| Role | Email |\n|---|---|\n| Learner | {ALICE} |\nand bob@example.com, {ALICE}\n"
    );
    let found: Vec<_> = accounts(&text)
        .into_iter()
        .map(|a| (a.name, a.line))
        .collect();
    assert_eq!(found, [(ALICE.into(), 6), ("bob@example.com".into(), 7)]);
    assert!(accounts(&format!("write to {ALICE}")).is_empty());
}

#[test]
fn an_address_that_may_be_part_of_a_password_is_not_shown() {
    let value = planted(&["acme", "-0123"]);
    for line in [
        "alice:sunshine@example.com",
        "proxy alice:sunshine@example.com:8080",
        "the old one was moon!sunshine@example.com",
        "Password: \"moon\"sunshine@example.com",
        "pw: sunshine@example.com",
        "pwd = sunshine@example.com",
        "Passcode: sunshine@example.com",
        "Database password: sunshine@example.com",
        "Wifi password is sunshine@example.com",
        "# Password: sunshine@example.com",
        "## Our password is sunshine@example.com",
        "Password: sunshine@example.com\n---",
        "sunshine@example.com is the password",
        "sunshine@example.com is the password, api_key: abcdefgh",
        "Authorization: Bearer sunshine@example.com",
        "adminpassword is sunshine@example.com",
        "Password:\nsunshine@example.com",
        "Password (all accounts)\nsunshine@example.com",
        "**Password for work**\n\n- sunshine@example.com",
        "<b>Password:</b>\nsunshine@example.com",
        "### Password\n\n\x60\x60\x60\nsunshine@example.com\n\x60\x60\x60",
        "| User | Old password | New password |\n|---|---|---|\n| alice | sunshine@example.com | moon |",
        "| User | Password |\n|---|---|\n| alice | sunshine@example.com | moon |",
    ] {
        let text = format!("# acme\nPassword: {value}\n\n{line}\n");
        let shown = format!("{:?} {:?}", look(&text), accounts(&text));
        assert!(!shown.contains("sunshine"), "{line}: {shown}");
    }
}

#[test]
fn a_quote_inside_a_password_is_marked_as_doubtful() {
    assert!(look("Password: 'moon's light'")[0].doubtful);
    assert!(look("Password: \"moon\"light\"")[0].doubtful);
    assert!(!look("Password: \"moonlight\", ask alice")[0].doubtful);
}

#[test]
fn a_label_word_that_is_the_password_is_not_shown() {
    for text in [
        "# Password: secret\nAPI key: abcdefgh",
        "Door password is secret, API key: abcdefgh",
    ] {
        assert!(!format!("{:?}", look(text)).contains("secret"), "{text}");
    }
}

#[test]
fn a_value_that_may_not_be_exact_is_marked() {
    for text in [
        "Password: \"moonlight",
        "Password: \x60moonlight",
        "Password: moonlight\"",
        "https://alice:p%40ss@example.com",
        "https://alice:moon@light@example.com",
        "https://alice:moon@li/ght#1@example.com",
        r#"{"private_key":"-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----"}"#,
    ] {
        assert!(look(text)[0].doubtful, "{text}");
    }
    assert!(!look("https://alice:moonlight@example.com/a?b#c")[0].doubtful);
}

#[test]
fn a_shared_password_goes_only_with_the_list_under_it() {
    let names = |text: &str| -> Vec<String> {
        let mut found = look(text);
        found
            .remove(0)
            .accounts
            .into_iter()
            .map(|a| a.name)
            .collect()
    };
    let start = "# acme\nShared password: moonlight\n";
    let list = "- alice@example.com\n  a note\n- bob@example.com\n";
    let other = "- carol@example.com\n";
    let both = ["alice@example.com", "bob@example.com"];
    assert_eq!(names(&format!("{start}\nThe accounts:\n\n{list}")), both);
    assert_eq!(names(&format!("{start}{list}\nContacts:\n{other}")), both);
    assert!(names(&format!("{start}\nContacts:\n{other}")).is_empty());
    for own in ["Password: starlight", "User: dave@example.com"] {
        assert_eq!(names(&format!("{start}{list}\n{own}\n{other}")), both);
    }
    assert!(names(&format!("{start}{{\"a\": 1}}\n{other}")).is_empty());
}

#[test]
fn a_password_in_a_heading_is_not_under_the_heading_before() {
    let found = look("# Old\n# Password: moonlight\nAPI key: abcdefgh");
    assert_eq!(found[0].section, None);
    assert!(
        found[1]
            .section
            .as_ref()
            .is_some_and(|s| !s.contains("moonlight"))
    );
}

#[test]
fn a_value_is_taken_out_wherever_it_stands_as_a_credential() {
    let value = planted(&["ac", "me-", "0123"]);
    let other = planted(&["hun", "ter2"]);
    let text = format!(
        "# acme\r\nPassword: `{value}`\r\n\r\nwe said {value} aloud\r\n\r\n\
         | user | password |\r\n|---|---|\r\n| {ALICE} | {value} |\r\n\r\nPassword: {other}\r\n"
    );
    let findings = look(&text);
    let mark = marker("acme-staging").unwrap();
    let out = take_out(&text, &findings[0].id, &mark).unwrap();
    assert_eq!(out.lines, [2, 8]);
    assert_eq!(out.left, 1);
    let expected = format!(
        "# acme\r\nPassword: `{mark}`\r\n\r\nwe said {value} aloud\r\n\r\n\
         | user | password |\r\n|---|---|\r\n| {ALICE} | {mark} |\r\n\r\nPassword: {other}\r\n"
    );
    assert!(out.text == expected);
    // What is left to find is the other one, and an old id finds nothing.
    let after = look(&out.text);
    assert_eq!(after.len(), 1);
    assert_take(&out.text, &after[0], &other);
    assert!(take_out(&out.text, &findings[0].id, &mark).is_none());
}

#[test]
fn a_marker_is_no_credential_and_words_beside_it_still_are() {
    let mark = marker("acme_api-1").unwrap();
    for text in [
        format!("Password: {mark}"),
        format!("ACME_API_KEY={mark}"),
        format!("https://alice:{mark}@example.com/x"),
        format!("- **Shared password:** `{mark}`\n- {ALICE}"),
    ] {
        assert!(look(&text).is_empty(), "{text}");
    }
    let value = planted(&["ac", "me-", "0123"]);
    let beside = format!("Password: {mark} {value}");
    assert_eq!(look(&beside).len(), 1);
    assert_hidden(&look(&beside), &[&value]);
    for name in ["", "a b", "x]", "A", &"a".repeat(49)] {
        assert!(marker(name).is_none(), "{name}");
    }
}

#[test]
fn a_manual_or_a_template_is_not_likely_to_hold_a_password() {
    let real = planted(&["ac", "me-", "0123"]);
    let text = format!(
        "password: required\npassword: changeme123\nAPI_KEY=${{API_KEY_1}}\ntoken: process.env.TOKEN2\n\
         password: <your password 1>\npassword: a5\npassword: see the vault at 9\nPassword: {real}\n"
    );
    let likely: Vec<_> = spots(&text)
        .into_iter()
        .filter(|s| s.likely)
        .map(|s| s.line)
        .collect();
    assert_eq!(likely, [8]);
    let key = planted(&[
        "-----BEGIN ",
        "PRIVATE KEY-----\nabc\n-----END ",
        "PRIVATE KEY-----",
    ]);
    assert!(spots(&key).iter().all(|s| s.likely && s.line == 1));
    assert!(!format!("{:?}", spots(&text)).contains(&real));
}

#[test]
fn a_value_with_marks_around_it_or_cut_short_is_marked() {
    let pem = planted(&["-----BEGIN ", "PRIVATE KEY-----"]);
    let tail = "a1B2c3D4".repeat(5);
    let marked = [
        "Password: **hunter22**".to_string(),
        "Password: _hunter22_".into(),
        "Password: ==hunter22==".into(),
        "**Password: hunter22**".into(),
        "Password: <hunter22>".into(),
        "Password: hunter22<br>".into(),
        "Password: \u{201c}hunter22\u{201d}".into(),
        "Password: \u{2018}hunter22\u{2019}".into(),
        "Password: \u{2022}hunter22".into(),
        "Password: hunter22\u{2026}".into(),
        "Password: hunter22\u{200b}".into(),
        "Password: hunter22,".into(),
        "Password: hunter22.".into(),
        "(password: hunter22)".into(),
        "Password: hunter&amp;22".into(),
        format!("key whsec_{tail}/zzTAIL99+x="),
        format!("key sk-{tail}/more"),
        format!("key sk-{tail}.more"),
        format!("key {}EFGH4567ABCD", "AKIAABCD0123"),
        format!("Authorization: Bearer {tail}%2Fmore"),
        format!("{pem}\nAAAA\n"),
    ];
    for text in &marked {
        let found = look(text);
        assert!(!found.is_empty(), "{text}");
        for finding in &found {
            assert!(finding.doubtful, "{text}");
            let out = super::take_out(text, &finding.id, "[in-hq-lockbox:acme]", &KEY);
            assert_eq!(out.err(), Some(NotTakenOut::Doubtful), "{text}");
        }
    }
    let whole = [
        "Password: hunter22".to_string(),
        "Password: hunter22!".into(),
        "**Password:** hunter22".into(),
        "Password: \x60**hunter22**\x60".into(),
        "Password: aHVudGVyMjI=".into(),
        "| User | Password |\n|---|---|\n| alice | hunter22 |\n".into(),
        r#"{"password":"hunter22","user":"alice"}"#.into(),
        format!("key sk-{tail}, then more"),
        format!("the key is sk-{tail}."),
        format!("OPENAI_API_KEY=sk-{tail}\n"),
        format!("Authorization: Bearer {tail}"),
        "https://alice:hunter22@example.com".into(),
        format!("{pem}\nAAAA\n-----END PRIVATE KEY-----"),
    ];
    for text in &whole {
        let found = look(text);
        assert!(!found.is_empty(), "{text}");
        assert!(found.iter().all(|f| !f.doubtful), "{text}");
    }
}

#[test]
fn another_password_that_begins_the_same_stays_whole() {
    let value = planted(&["hunter", "22"]);
    let text = format!("Password: '{value}'\nOther password: '{value}'s end'\n");
    let found = look(&text);
    let out = take_out(&text, &found[0].id, "[in-hq-lockbox:acme]").unwrap();
    assert_eq!(out.lines, [1]);
    assert_eq!(out.left, 1);
    assert!(
        out.text
            .ends_with(&format!("Other password: '{value}'s end'\n"))
    );
}

#[test]
fn an_id_and_a_fingerprint_say_nothing_to_whoever_has_no_key() {
    let text = "Password: hunter22\n";
    let other: LookKey = [8; 32];
    assert_eq!(
        super::fingerprint(text, &KEY),
        super::fingerprint(text, &KEY)
    );
    assert_ne!(
        super::fingerprint(text, &KEY),
        super::fingerprint(text, &other)
    );
    assert_ne!(
        super::fingerprint(text, &KEY),
        hex::encode(Sha256::digest(text))
    );
    assert_ne!(look(text)[0].id, super::look(text, &other)[0].id);
}

/// Every way of writing it down, with every password: what is called exact is exact.
#[test]
fn no_value_is_called_exact_when_it_is_not() {
    let body = "a1B2c3D4".repeat(5);
    let mut passwords: Vec<String> = [
        "hunter22",
        "Hunt3r!22",
        "p@ssw0rd#1",
        "aHVudGVyMjI=",
        "22*hunter",
        "hunter22*",
        "_lead22",
        "a;b2c3d4",
        "a,b2c3d4",
        "tick\x60 22ab",
        "q'uote22",
        "q\"uote22",
        "back\\22ab",
        "amp&22ab",
        "a<b22cdef",
        "par(22)ab",
        "100%sure22",
        "new:pass22",
        "slash/22/ab",
        "dot.22.ab",
        "é22界☃ab",
        "two words22",
    ]
    .map(String::from)
    .to_vec();
    passwords.extend(["sk-", "ghp_", "whsec_"].map(|start| format!("{start}{body}")));
    // {} is the password.
    let written = [
        "Password: {}",
        "Password: \x60{}\x60",
        "Password: \"{}\"",
        "Password: '{}'",
        "**Password:** {}",
        "**Password: {}**",
        "Password: **{}**",
        "Password: *{}*",
        "Password: __{}__",
        "Password: ~~{}~~",
        "Password: =={}==",
        "Password: {}, ask alice",
        "Password: {}.",
        "Password: {} (staging)",
        "Password: {}; Pin: 12",
        "Password: <code>{}</code>",
        "| User | Password |\n|---|---|\n| al | {} |",
        "| User | Password |\n|---|---|\n| al | **{}** |",
        "{\"password\":\"{}\"}",
        "password: {}",
        "export DB_PASSWORD='{}'",
        "login alice / password {}",
        "Password:\n\n\x60\x60\x60\n{}\n\x60\x60\x60",
        "postgres://al:{}@db.example.com/x",
        "Authorization: Bearer {}",
        "username,password\nal,{}\n",
        "Password: [{}](x)",
        "Password: \u{201c}{}\u{201d}",
        "Password: \u{2018}{}\u{2019}",
        "Password: \u{ab}{}\u{bb}",
        "Password: \u{2022}{}",
        "Password: {}\u{200b}",
        "Password: {}\u{2026}",
        "Password: ({})",
        "Password: {}\\",
    ];
    let mut exact = 0;
    for way in written {
        for password in &passwords {
            let text = way.replace("{}", password);
            for finding in look(&text).iter().filter(|f| !f.doubtful) {
                let value = take(&text, &finding.id).unwrap().value;
                assert_eq!(value, password, "{way}");
                exact += 1;
            }
        }
    }
    assert!(exact > 150, "{exact}");
}
