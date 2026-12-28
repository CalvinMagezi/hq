use super::*;
use crate::keys::{FileKey, NoKey};
use std::sync::atomic::{AtomicI64, Ordering};
use url::Url;

const VALUE: &str = "planted-fake-key-0123456789";

struct Rig {
    tmp: tempfile::TempDir,
    lockbox: Lockbox,
}

fn at(root: &Path) -> Lockbox {
    Lockbox::new(
        root.join("lockbox"),
        Arc::new(FileKey(root.join("elsewhere/key"))),
    )
}

fn rig() -> Rig {
    let tmp = tempfile::tempdir().unwrap();
    let lockbox = at(tmp.path());
    Rig { tmp, lockbox }
}

fn new_key(name: &str) -> NewItem {
    NewItem {
        name: name.into(),
        label: "Acme".into(),
        kind: Kind::ApiKey,
        origins: vec!["https://api.example.com".into()],
        send_as: SendAs::Bearer,
        on: true,
    }
}

fn value(v: &str) -> Secret {
    Secret::new().with(field::KEY, v.to_string()).unwrap()
}

fn agent() -> Who {
    Who::Agent("claude".into())
}

fn all_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if e.path().is_dir() {
            out.extend(all_files(&e.path()));
        } else {
            out.push(e.path());
        }
    }
    out
}

#[test]
fn a_value_comes_back_in_another_process_and_is_nowhere_on_disk() {
    let r = rig();
    r.lockbox
        .put(&new_key("acme"), &value(VALUE), false)
        .unwrap();
    let again = at(r.tmp.path());
    let got = again
        .open("acme", &Who::Hq, Access::Read, "GET api.example.com")
        .unwrap();
    assert_eq!(got.secret.get(field::KEY), Some(VALUE));
    assert!(!format!("{got:?}").contains(VALUE));
    let encoded = {
        use base64::Engine as _;
        base64::engine::general_purpose::STANDARD_NO_PAD.encode(VALUE)
    };
    for f in all_files(r.tmp.path()) {
        let text = String::from_utf8_lossy(&std::fs::read(&f).unwrap()).into_owned();
        assert!(!text.contains(VALUE) && !text.contains(&encoded), "{f:?}");
    }
}

#[cfg(unix)]
#[test]
fn only_the_owner_can_read_the_files() {
    use std::os::unix::fs::PermissionsExt;
    let r = rig();
    r.lockbox
        .put(&new_key("acme"), &value(VALUE), false)
        .unwrap();
    r.lockbox
        .allow(agent(), "acme", Access::Read, None)
        .unwrap();
    r.lockbox.freeze().unwrap();
    for f in all_files(r.tmp.path()) {
        let mode = std::fs::metadata(&f).unwrap().permissions().mode() & 0o077;
        let parent = f.parent().unwrap().metadata().unwrap().permissions().mode() & 0o077;
        assert!(mode == 0 || parent == 0, "{f:?} {mode:o} {parent:o}");
    }
}

/// Changing where an item may go, in its file, must break it and not redirect it.
#[test]
fn an_edited_or_swapped_file_does_not_open() {
    let r = rig();
    r.lockbox
        .put(&new_key("acme"), &value(VALUE), false)
        .unwrap();
    r.lockbox
        .put(&new_key("other"), &value("another-value-1"), false)
        .unwrap();
    let path = r.lockbox.item_path("acme").unwrap();
    let good = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, good.replace("api.example.com", "evil.example.net")).unwrap();
    let err = r
        .lockbox
        .open("acme", &Who::Hq, Access::Read, "x")
        .unwrap_err();
    assert!(matches!(err, LockboxError::Broken(_)), "{err}");
    std::fs::copy(r.lockbox.item_path("other").unwrap(), &path).unwrap();
    assert!(matches!(
        r.lockbox.open("acme", &Who::Hq, Access::Read, "x"),
        Err(LockboxError::Broken(_))
    ));
    std::fs::write(&path, good).unwrap();
    assert!(r.lockbox.open("acme", &Who::Hq, Access::Read, "x").is_ok());
}

#[test]
fn nobody_else_uses_an_item_without_a_permission_that_covers_it() {
    let r = rig();
    let b = &r.lockbox;
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    b.put(&new_key("other"), &value(VALUE), false).unwrap();
    let open = |who: &Who, item: &str, a| b.open(item, who, a, "x").is_ok();
    assert!(open(&Who::Hq, "acme", Access::Change));
    assert!(!open(&agent(), "acme", Access::Read));
    b.allow(agent(), "acme", Access::Read, None).unwrap();
    assert!(open(&agent(), "acme", Access::Read));
    assert!(!open(&agent(), "acme", Access::Change));
    assert!(!open(&agent(), "other", Access::Read));
    // A device that happens to have the agent's name is somebody else.
    assert!(!open(&Who::Device("claude".into()), "acme", Access::Read));
    assert!(b.disallow(&agent(), "acme").unwrap());
    assert!(!b.disallow(&agent(), "acme").unwrap());
    assert!(!open(&agent(), "acme", Access::Read));
}

#[test]
fn a_permission_ends_when_it_said_it_would() {
    static NOW: AtomicI64 = AtomicI64::new(1_000);
    let tmp = tempfile::tempdir().unwrap();
    let b = at(tmp.path()).with_clock(|| NOW.load(Ordering::SeqCst));
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    b.allow(agent(), "acme", Access::Read, Some(2_000)).unwrap();
    assert!(b.open("acme", &agent(), Access::Read, "x").is_ok());
    NOW.store(2_000, Ordering::SeqCst);
    assert!(b.open("acme", &agent(), Access::Read, "x").is_err());
    assert!(b.grants().unwrap().is_empty());
}

/// A level holds up to where the owner set it, and Off holds nothing.
#[test]
fn a_level_opens_as_far_as_it_goes_and_off_opens_nothing() {
    let r = rig();
    let b = &r.lockbox;
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    let all = [Access::Read, Access::Change, Access::Act];
    for (level, opens) in [
        (Access::Off, 0),
        (Access::Read, 1),
        (Access::Change, 2),
        (Access::Act, 3),
    ] {
        b.allow(agent(), "acme", level, None).unwrap();
        for (i, wanted) in all.into_iter().enumerate() {
            let ok = b.open("acme", &agent(), wanted, "x").is_ok();
            assert_eq!(ok, i < opens, "{level:?} {wanted:?}");
            assert_eq!(b.may(&agent(), "acme", wanted).unwrap(), ok);
        }
        assert_eq!(b.grants().unwrap().len(), 1, "a new level replaces the old");
    }
}

/// What is said of all helpers holds for each, until one kind has a line of its own.
#[test]
fn a_helper_goes_by_its_own_line_and_then_by_the_one_for_all_helpers() {
    let r = rig();
    let b = &r.lockbox;
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    let helper = Who::Helper("claude helpers on air".into());
    let open = |who: &Who| b.open("acme", who, Access::Read, "x").is_ok();
    assert!(!open(&helper));
    b.allow(Who::Helpers, "acme", Access::Read, None).unwrap();
    assert!(open(&helper));
    assert!(!open(&agent()), "an outside agent is no helper");
    b.allow(helper.clone(), "acme", Access::Off, None).unwrap();
    assert!(!open(&helper));
    assert!(open(&Who::Helper("codex helpers on air".into())));
    // Kept under the name a permission from a card always had, and taken back by it.
    let kept = Who::Agent("claude helpers on air".into());
    assert!(b.grants().unwrap().iter().any(|g| g.who == kept));
    assert!(b.disallow(&kept, "acme").unwrap());
    assert!(open(&helper));
}

/// Someone who can write files but has no key cannot give themselves a permission.
#[test]
fn a_forged_list_of_permissions_gives_nothing() {
    let r = rig();
    let b = &r.lockbox;
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    let forged = seal_file(
        GRANTS_FILE,
        &serde_json::to_vec(&vec![Grant {
            who: agent(),
            item: "acme".into(),
            access: Access::Change,
            at: 0,
            until: None,
        }])
        .unwrap(),
        &MasterKey::generate(),
    );
    std::fs::write(b.dir().join(GRANTS_FILE), forged).unwrap();
    assert!(b.open("acme", &agent(), Access::Read, "x").is_err());
    assert!(b.open("acme", &Who::Hq, Access::Read, "x").is_ok());
}

#[test]
fn shut_means_nobody_and_needs_no_key() {
    let r = rig();
    let b = &r.lockbox;
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    let keyless = Lockbox::new(b.dir().to_path_buf(), Arc::new(NoKey("no keystore")));
    assert_eq!(keyless.freeze().unwrap(), 1);
    assert!(matches!(
        b.open("acme", &Who::Hq, Access::Read, "x"),
        Err(LockboxError::Frozen)
    ));
    for (name, replace) in [("acme", true), ("other", false)] {
        let put = b.put(&new_key(name), &value(VALUE), replace);
        assert!(matches!(put, Err(LockboxError::Frozen)));
    }
    assert!(b.meta("other").is_err());
    b.unfreeze().unwrap();
    b.unfreeze().unwrap();
    assert!(b.open("acme", &Who::Hq, Access::Read, "x").is_ok());
}

#[test]
fn an_item_switched_off_stays_and_is_not_used() {
    let r = rig();
    let b = &r.lockbox;
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    assert!(!b.set_on("acme", false).unwrap().on);
    assert!(matches!(
        b.open("acme", &Who::Hq, Access::Read, "x"),
        Err(LockboxError::Off(_))
    ));
    b.set_on("acme", true).unwrap();
    assert!(b.open("acme", &Who::Hq, Access::Read, "x").is_ok());
}

/// A lost key must not be papered over with a new one: the old items could then never be opened,
/// even if the key came back.
#[test]
fn a_missing_key_is_said_and_never_replaced() {
    let r = rig();
    let b = &r.lockbox;
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    let key_file = r.tmp.path().join("elsewhere/key");
    let kept = std::fs::read(&key_file).unwrap();
    std::fs::remove_file(&key_file).unwrap();
    let after = at(r.tmp.path());
    assert!(matches!(
        after.put(&new_key("second"), &value(VALUE), false),
        Err(LockboxError::NoKey(_))
    ));
    assert!(after.trouble().is_some());
    assert!(!key_file.exists());
    std::fs::write(&key_file, kept).unwrap();
    assert!(
        at(r.tmp.path())
            .open("acme", &Who::Hq, Access::Read, "x")
            .is_ok()
    );
}

#[test]
fn putting_in_twice_needs_replace_and_keeps_permissions() {
    let r = rig();
    let b = &r.lockbox;
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    b.allow(agent(), "acme", Access::Read, None).unwrap();
    assert!(matches!(
        b.put(&new_key("acme"), &value("second-value-1"), false),
        Err(LockboxError::Exists(_))
    ));
    b.put(&new_key("acme"), &value("second-value-1"), true)
        .unwrap();
    let got = b.open("acme", &agent(), Access::Read, "x").unwrap();
    assert_eq!(got.secret.get(field::KEY), Some("second-value-1"));
    b.remove("acme").unwrap();
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    assert!(
        b.open("acme", &agent(), Access::Read, "x").is_err(),
        "a new item of an old name starts with no permissions"
    );
}

#[test]
fn every_use_and_refusal_is_written_down_by_name() {
    let r = rig();
    let b = &r.lockbox;
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    b.open("acme", &Who::Hq, Access::Read, "GET api.example.com")
        .unwrap();
    let _ = b.open("acme", &agent(), Access::Read, "GET api.example.com");
    let _ = b.open("no-such", &agent(), Access::Read, "x");
    let uses = b.uses(10);
    let lines: Vec<_> = uses
        .iter()
        .map(|u| (u.who.as_str(), u.what.as_str(), u.ok))
        .collect();
    assert_eq!(
        lines,
        [
            ("claude", "GET api.example.com", false),
            ("HQ", "GET api.example.com", true),
            ("the owner", "put in", true),
        ]
    );
}

#[test]
fn the_record_drops_its_older_half_when_it_is_long() {
    let r = rig();
    let b = &r.lockbox;
    let long = "é".repeat(2_000);
    for i in 0..400 {
        b.note(&Who::Hq, &format!("i{i}"), &long, true).unwrap();
    }
    assert!(
        std::fs::metadata(b.dir().join(USES_FILE)).unwrap().len() < 1_200_000,
        "it is cut"
    );
    assert_eq!(b.uses(1)[0].item, "i399");
}

#[test]
fn an_item_goes_only_to_its_own_sites() {
    let r = rig();
    let meta = r
        .lockbox
        .put(&new_key("acme"), &value(VALUE), false)
        .unwrap();
    let ok = |u: &str| meta.allows(&Url::parse(u).unwrap());
    assert!(ok("https://api.example.com/v1/things?x=1"));
    for bad in [
        "http://api.example.com/v1",
        "https://api.example.com:8443/v1",
        "https://api.example.com.evil.net/",
        "https://evil.net/api.example.com",
        "https://api.example.com@example.org/",
        "https://me:pw@api.example.com/",
        "https://sub.api.example.com/",
    ] {
        assert!(!ok(bad), "{bad}");
    }
}

#[test]
fn how_a_key_is_sent_follows_the_item() {
    let r = rig();
    let b = &r.lockbox;
    let mut item = new_key("acme");
    item.send_as = SendAs::Header("X-Api-Key".into());
    let meta = b.put(&item, &value(VALUE), false).unwrap();
    let (name, v) = value(VALUE).header(&meta).unwrap();
    assert_eq!((name.as_str(), v.as_str()), ("X-Api-Key", VALUE));

    item.name = "basic".into();
    item.send_as = SendAs::Basic;
    assert!(b.put(&item, &value(VALUE), false).is_err(), "no username");
    let pair = Secret::new()
        .with(field::USERNAME, "me".to_string())
        .unwrap()
        .with(field::PASSWORD, "secret-pw".to_string())
        .unwrap();
    let meta = b.put(&item, &pair, false).unwrap();
    assert_eq!(
        pair.header(&meta).unwrap().1.as_str(),
        "Basic bWU6c2VjcmV0LXB3"
    );

    for bad in ["Host", "content-length", "X Y", ""] {
        item.name = "bad".into();
        item.send_as = SendAs::Header(bad.into());
        assert!(b.put(&item, &value(VALUE), false).is_err(), "{bad}");
    }
}

#[test]
fn ways_to_send_are_read_from_words() {
    assert_eq!(SendAs::parse("").unwrap(), SendAs::Bearer);
    assert_eq!(SendAs::parse(" Basic ").unwrap(), SendAs::Basic);
    assert_eq!(
        SendAs::parse("header:X-Api-Key").unwrap(),
        SendAs::Header("X-Api-Key".into())
    );
    for bad in ["query", "header:", "header:Host", "header:a b"] {
        assert!(SendAs::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn a_reply_that_echoes_a_value_is_cleaned() {
    let secret = Secret::new()
        .with(field::USERNAME, "sam".to_string())
        .unwrap()
        .with(field::PASSWORD, "p\"w/with+odd chars".to_string())
        .unwrap();
    let json = serde_json::to_string("p\"w/with+odd chars").unwrap();
    let form: String = url::form_urlencoded::byte_serialize(b"p\"w/with+odd chars").collect();
    let text = format!(
        "sam p\"w/with+odd chars {json} {form} {} end",
        secret
            .header(&Meta {
                name: "a".into(),
                label: "a".into(),
                kind: Kind::ApiKey,
                origins: vec![],
                send_as: SendAs::Basic,
                on: true,
                created_at: 0,
                updated_at: 0
            })
            .unwrap()
            .1
            .as_str()
    );
    let clean = secret.scrub(&text);
    assert!(!clean.contains("odd"), "{clean}");
    assert!(clean.contains("sam") && clean.contains("end"));
    assert_eq!(clean.matches("[REDACTED]").count(), 4, "{clean}");
}

#[test]
fn a_value_that_could_split_a_header_is_refused() {
    for bad in ["", "a\nb", "a\r\nX: y", "a\0b"] {
        assert!(Secret::new().with(field::KEY, bad.to_string()).is_err());
    }
}

#[test]
fn a_sign_in_renews_in_place() {
    let r = rig();
    let b = &r.lockbox;
    let mut item = new_key("tool");
    item.kind = Kind::SignIn;
    let first = Secret::new()
        .with(field::REFRESH_TOKEN, "refresh-1".to_string())
        .unwrap();
    b.put(&item, &first, false).unwrap();
    b.renew("tool", |s| {
        s.set(field::ACCESS_TOKEN, "access-token-1".to_string())
    })
    .unwrap();
    let got = b.open("tool", &Who::Hq, Access::Read, "x").unwrap();
    assert_eq!(
        got.secret.header(&got.meta).unwrap().1.as_str(),
        "Bearer access-token-1"
    );
    assert_eq!(got.secret.get(field::REFRESH_TOKEN), Some("refresh-1"));
}

#[test]
fn names_cannot_leave_the_folder() {
    let r = rig();
    for bad in ["", "../x", "a/b", "A", ".hidden", "-x", &"a".repeat(49)] {
        assert!(r.lockbox.meta(bad).is_err(), "{bad}");
        assert!(r.lockbox.put(&new_key(bad), &value(VALUE), false).is_err());
    }
}

#[test]
fn an_export_comes_in_switched_off_and_again_only_as_what_changed() {
    let r = rig();
    let b = &r.lockbox;
    let read = |text: &str| crate::import::read_export(text).unwrap().logins;
    let first = read(
        "url,username,password\n\
         https://shop.example.com/,sam@example.com,planted-pass-1\n\
         https://shop.example.com/,kim@example.com,planted-pass-2\n\
         https://news.example.com/,sam@example.com,planted-pass-3\n",
    );
    let done = b.import(&first).unwrap();
    assert_eq!((done.added, done.changed, done.same), (3, 0, 0));
    let names: Vec<_> = b.list().into_iter().map(|m| m.name).collect();
    assert_eq!(names, ["news_example", "shop_example", "shop_example_2"]);
    assert!(b.list().iter().all(|m| !m.on));
    let open = |name: &str| b.open(name, &Who::Hq, Access::Change, "sign in");
    assert!(matches!(open("shop_example"), Err(LockboxError::Off(_))));

    // The owner sees whose each one is; nothing readable on disk says it.
    let whose = b.accounts_for_owner().unwrap();
    assert_eq!(whose["shop_example_2"], "kim@example.com");
    for f in all_files(r.tmp.path()) {
        let text = String::from_utf8_lossy(&std::fs::read(&f).unwrap()).to_string();
        assert!(
            !text.contains("planted-pass") && !text.contains("sam@"),
            "{f:?}"
        );
    }

    b.set_on("shop_example", true).unwrap();
    let again = read(
        "url,username,password\n\
         https://shop.example.com/,sam@example.com,planted-pass-9\n\
         https://shop.example.com/,kim@example.com,planted-pass-2\n",
    );
    let done = b.import(&again).unwrap();
    assert_eq!((done.added, done.changed, done.same), (0, 1, 1));
    let got = open("shop_example").unwrap();
    assert_eq!(got.secret.get(field::PASSWORD), Some("planted-pass-9"));
    assert_eq!(b.list().len(), 3);
}

#[test]
fn a_login_has_a_name_the_browser_tool_takes() {
    for (name, ok) in [
        ("shop", true),
        ("9gag", false),
        ("my-shop", false),
        ("a__b", false),
    ] {
        let mut item = new_key(name);
        (item.kind, item.send_as) = (Kind::WebsiteLogin, SendAs::Nowhere);
        assert_eq!(item.check(0).is_ok(), ok, "{name}");
    }
}

#[test]
fn an_item_says_whether_it_holds_a_value_and_only_while_the_lockbox_is_open() {
    let r = rig();
    let b = &r.lockbox;
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    assert!(b.holds("acme", &agent(), VALUE).unwrap());
    assert!(!b.holds("acme", &agent(), &VALUE[1..]).unwrap());
    assert!(!b.holds("acme", &agent(), "").unwrap());
    assert!(b.holds("none", &agent(), VALUE).is_err());
    // Each comparison is on the record, without the value.
    let uses = b.uses(10);
    assert!(
        uses.iter()
            .any(|u| u.what == "compared with a file" && u.ok)
    );
    assert!(uses.iter().all(|u| !u.what.contains(VALUE)));
    b.freeze().unwrap();
    assert!(matches!(
        b.holds("acme", &agent(), VALUE),
        Err(LockboxError::Frozen)
    ));
}

fn line(at: i64, what: &str) -> Use {
    Use {
        at,
        who: "chatgpt".into(),
        item: "acme".into(),
        what: what.into(),
        ok: true,
    }
}

#[test]
fn a_caller_that_keeps_trying_is_written_once_and_only_so_often() {
    let r = rig();
    r.lockbox
        .put(&new_key("acme"), &value(VALUE), false)
        .unwrap();
    let before = r.lockbox.uses(100).len();
    for _ in 0..3 {
        r.lockbox
            .refused("acme", &agent(), "Send an email (you said no)")
            .unwrap();
    }
    assert_eq!(r.lockbox.uses(100).len(), before + 1);
    assert!(!r.lockbox.uses(1)[0].ok);
    // Another thing each time still cannot push the older lines out.
    for n in 0..200 {
        r.lockbox
            .refused("acme", &agent(), &format!("Delete {n}"))
            .unwrap();
    }
    assert_eq!(r.lockbox.uses(1_000).len(), before + 20);
    assert!(r.lockbox.refused("nobody", &agent(), "Look").is_err());
}

#[test]
fn a_call_that_failed_and_a_look_made_over_and_over_are_one_line_each() {
    // Newest first, as the record is read.
    let uses = vec![
        line(5_000, "Send an email to a@example.com: ended in an error"),
        line(4_999, "Send an email to a@example.com, with your yes"),
        line(4_000, "Search emails"),
        line(3_990, "Search emails"),
        line(3_980, "Search emails"),
        line(100, "Search emails"),
    ];
    let shown: Vec<(i64, String)> = crate::folded(uses)
        .into_iter()
        .map(|u| (u.at, u.what))
        .collect();
    assert_eq!(
        shown,
        [
            (
                5_000,
                "Send an email to a@example.com, with your yes: ended in an error".to_string()
            ),
            (4_000, "Search emails (3 times)".to_string()),
            (100, "Search emails".to_string()),
        ]
    );
}

#[test]
fn an_error_is_not_pinned_on_another_call() {
    let uses = vec![
        line(5_000, "Send an email to a@example.com: ended in an error"),
        line(4_999, "Send an email to a@example.com.au"),
    ];
    assert_eq!(crate::folded(uses.clone()), uses);
}

#[test]
fn a_level_with_an_end_leaves_no_more_than_went_before_it() {
    static NOW: AtomicI64 = AtomicI64::new(1_000);
    let tmp = tempfile::tempdir().unwrap();
    let b = at(tmp.path()).with_clock(|| NOW.load(Ordering::SeqCst));
    b.put(&new_key("acme"), &value(VALUE), false).unwrap();
    let opens = |wanted| b.open("acme", &agent(), wanted, "x").is_ok();
    b.allow(agent(), "acme", Access::Read, None).unwrap();
    assert!(b.allow(agent(), "acme", Access::Off, Some(5_000)).is_err());
    b.allow(agent(), "acme", Access::Change, Some(9_000))
        .unwrap();
    // A second one with an end takes the place of the first, not of the lasting one below it.
    b.allow(agent(), "acme", Access::Act, Some(4_600)).unwrap();
    assert!(opens(Access::Act));
    assert_eq!(b.grants().unwrap().len(), 2);
    let said = b.uses(20);
    assert!(
        said.iter()
            .any(|u| u.what == "allowed by the owner for 1 hour")
    );
    NOW.store(4_600, Ordering::SeqCst);
    assert!(!opens(Access::Change) && opens(Access::Read));
    // "Look for an hour" over a lasting Look means an hour, not for good.
    b.allow(agent(), "acme", Access::Read, Some(8_200)).unwrap();
    NOW.store(8_200, Ordering::SeqCst);
    assert!(!opens(Access::Read));
    // One without an end takes the place of everything.
    b.allow(agent(), "acme", Access::Act, Some(9_900)).unwrap();
    b.allow(agent(), "acme", Access::Off, None).unwrap();
    assert!(!opens(Access::Read));
    assert_eq!(b.grants().unwrap().len(), 1);
}

#[test]
fn lengths_of_time_read_plainly() {
    let said = |s| crate::store::span(s);
    assert_eq!(
        [
            said(90),
            said(3_600),
            said(5 * 3_600 + 60),
            said(7 * 86_400)
        ],
        ["2 minutes", "1 hour", "6 hours", "7 days"]
    );
}
