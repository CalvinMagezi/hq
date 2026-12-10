//! The checker against good and hostile mods.

use hq_mods::{MAX_BYTES, Problem, check, digest, parse};

const GOOD: &str = r##"{
  "schema": 1, "id": "evening", "name": "Evening", "about": "Warmer terminals for late work",
  "theme": { "background": "#1b1612", "foreground": "#eadfcf", "accent": "#d79a55" },
  "actions": [
    { "id": "tests", "label": "Run hq tests", "key": "cmd+shift+u", "folder": "~/code/hq",
      "run": "cargo nextest run -p hq-tools", "in": "new_tab" },
    { "id": "claude", "label": "Claude here", "folder": "~", "run": "claude", "in": "this_pane" }
  ],
  "panels": [ { "id": "ci", "title": "CI", "place": "status" } ]
}"##;

fn with(edit: impl FnOnce(&mut serde_json::Value)) -> Vec<Problem> {
    let mut v: serde_json::Value = serde_json::from_str(GOOD).unwrap();
    edit(&mut v);
    parse(v.to_string().as_bytes()).expect_err("should be refused")
}

fn whys(problems: &[Problem]) -> Vec<String> {
    problems.iter().map(ToString::to_string).collect()
}

#[test]
fn a_good_mod_reads_back_whole() {
    let m = parse(GOOD.as_bytes()).unwrap();
    assert_eq!(m.actions.len(), 2);
    assert!(check(&m).is_empty());
    let again = parse(serde_json::to_string(&m).unwrap().as_bytes()).unwrap();
    assert_eq!(again, m);
}

#[test]
fn unknown_keys_and_other_schemas_are_refused() {
    let p = with(|v| v["script"] = "alert(1)".into());
    assert!(matches!(&p[0], Problem::NotJson(m) if m.contains("unknown field")));
    let p = with(|v| v["theme"]["css"] = "body{}".into());
    assert!(matches!(&p[0], Problem::NotJson(_)));
    let p = with(|v| v["actions"][0]["url"] = "https://example.com".into());
    assert!(matches!(&p[0], Problem::NotJson(_)));
    assert_eq!(with(|v| v["schema"] = 2.into()), vec![Problem::Schema(2)]);
}

#[test]
fn a_command_cannot_hide_what_it_does() {
    for sneaky in [
        "ls\nrm -rf ~",
        "ls\r",
        "echo \u{202E}fdp.exe",
        "ls\u{200B}",
        "\u{1b}[2J",
    ] {
        let p = with(|v| v["actions"][0]["run"] = sneaky.into());
        assert_eq!(
            whys(&p),
            vec!["actions[0].run has a control or invisible character"],
            "{sneaky:?}"
        );
    }
    let p = with(|v| v["actions"][0]["run"] = "x".repeat(501).into());
    assert_eq!(whys(&p), vec!["actions[0].run is too long"]);
    let p = with(|v| v["actions"][0]["run"] = "   ".into());
    assert_eq!(whys(&p), vec!["actions[0].run is empty"]);
}

#[test]
fn folders_stay_under_home() {
    for (bad, why) in [
        ("/etc", "is not ~ or a folder under it"),
        ("~root", "is not ~ or a folder under it"),
        ("~/code/../../etc", "climbs out with .."),
        ("relative/path", "is not ~ or a folder under it"),
    ] {
        let p = with(|v| v["actions"][0]["folder"] = bad.into());
        assert_eq!(whys(&p), vec![format!("actions[0].folder {why}")], "{bad}");
    }
}

#[test]
fn unreadable_themes_are_refused() {
    let p = with(|v| v["theme"]["foreground"] = "#222222".into());
    assert!(
        matches!(
            &p[0],
            Problem::Contrast {
                fg: "foreground",
                bg: "background",
                min: "4.5",
                ..
            }
        ),
        "{p:?}"
    );
    let p = with(|v| v["theme"]["accent"] = "#2a2018".into());
    assert!(matches!(&p[0], Problem::Contrast { fg: "accent", .. }));
    let p = with(|v| v["theme"]["sidebar"] = "#d0d0d0".into());
    assert!(matches!(&p[0], Problem::Contrast { bg: "sidebar", .. }));
    let p = with(|v| v["theme"]["background"] = "black".into());
    assert_eq!(whys(&p), vec!["theme.background is not a #RRGGBB color"]);
    let p = with(|v| v["theme"]["ansi"] = serde_json::json!(["#000000"]));
    assert_eq!(whys(&p), vec!["theme.ansi is not 16 colors"]);
    let p = with(|v| v["theme"]["font_size"] = 40.into());
    assert_eq!(whys(&p), vec!["theme.font_size is not 10 to 24"]);
}

#[test]
fn ids_keys_and_counts_are_checked() {
    let p = with(|v| v["id"] = "../evil".into());
    assert!(whys(&p)[0].starts_with("id is not a-z"));
    let p = with(|v| v["actions"][1]["id"] = "tests".into());
    assert_eq!(
        p,
        vec![Problem::DuplicateId {
            what: "actions",
            id: "tests".into()
        }]
    );
    let p = with(|v| v["actions"][1]["key"] = "shift+cmd+u".into());
    assert_eq!(whys(&p), vec!["two actions use the key Shift Cmd U"]);
    let p = with(|v| v["actions"][0]["key"] = "cmd+t".into());
    assert_eq!(
        whys(&p),
        vec!["actions[0].key needs Shift or Option with Cmd"]
    );
    let p = with(|v| {
        let one = v["actions"][1].clone();
        let many: Vec<_> = (0..13)
            .map(|i| {
                let mut a = one.clone();
                a["id"] = format!("a{i}").into();
                a
            })
            .collect();
        v["actions"] = many.into();
    });
    assert_eq!(whys(&p), vec!["more than 12 actions"]);
    let p = with(|v| {
        v.as_object_mut().unwrap().remove("theme");
        v["actions"] = serde_json::json!([]);
        v["panels"] = serde_json::json!([]);
    });
    assert_eq!(p, vec![Problem::Empty]);
}

#[test]
fn size_and_encoding_come_first() {
    let big = vec![b' '; MAX_BYTES + 1];
    assert_eq!(
        parse(&big).unwrap_err(),
        vec![Problem::TooLarge(MAX_BYTES + 1)]
    );
    assert_eq!(parse(&[0xff, 0xfe]).unwrap_err(), vec![Problem::NotUtf8]);
}

#[test]
fn any_bytes_give_problems_not_a_panic() {
    // A small deterministic generator: mutations of the good file and plain noise.
    let mut seed: u64 = 0x5eed;
    let mut next = || {
        seed = seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (seed >> 33) as usize
    };
    let base = GOOD.as_bytes();
    for _ in 0..4000 {
        let mut b = base.to_vec();
        for _ in 0..(next() % 6 + 1) {
            let i = next() % b.len();
            match next() % 3 {
                0 => b[i] = (next() % 256) as u8,
                1 => {
                    b.remove(i);
                }
                _ => b.insert(i, b"{}[]\",:\\#~\n"[next() % 11]),
            }
        }
        let _ = parse(&b);
    }
    for len in 0..200 {
        let noise: Vec<u8> = (0..len).map(|_| (next() % 256) as u8).collect();
        let _ = parse(&noise);
    }
}

#[test]
fn the_digest_names_the_exact_bytes() {
    assert_eq!(digest(b"").len(), 64);
    assert_eq!(digest(GOOD.as_bytes()), digest(GOOD.as_bytes()));
    assert_ne!(
        digest(GOOD.as_bytes()),
        digest(format!("{GOOD} ").as_bytes())
    );
}
