//! The files a sealed lane is handed, how a snapshot is read back, and how a run ends. The whole
//! path with the real engine is `crates/hq-cli/tests/page_check.rs`.

use super::site::{Site, folder};
use super::steps::{Page, read, verb};
use super::*;
use std::sync::Mutex;

fn write(root: &Path, path: &str, bytes: &[u8]) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, bytes).unwrap();
}

fn lines(site: &Site) -> Vec<Value> {
    site.tape()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

fn line<'a>(all: &'a [Value], url: &str) -> Option<&'a Value> {
    all.iter().find(|l| l["url"] == url)
}

#[test]
fn a_site_is_the_folders_pages_and_nothing_hidden_or_linked() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    write(out.path(), "private.json", b"{}");
    write(dir.path(), "index.html", b"<title>a</title>");
    write(dir.path(), "a b/index.html", b"b");
    write(dir.path(), "logo.png", &[0x89, 0xff, 0x00]);
    write(dir.path(), ".env.json", b"{}");
    write(dir.path(), ".github/x.js", b"x");
    write(dir.path(), "node_modules/x/x.js", b"x");
    write(dir.path(), "main.rs", b"fn main() {}");
    write(dir.path(), "big.js", &vec![b'a'; 3 * 1024 * 1024]);
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(out.path().join("private.json"), dir.path().join("l.json"))
            .unwrap();
        std::os::unix::fs::symlink(out.path(), dir.path().join("linked")).unwrap();
    }
    let site = Site::read(dir.path()).unwrap();
    assert_eq!(site.count(), 3);
    assert_eq!(site.left_out, ["big.js"]);
    let all = lines(&site);
    let at = |path: &str| line(&all, &format!("{ORIGIN}{path}"));
    assert_eq!(at("/").unwrap()["text"], "<title>a</title>");
    assert_eq!(at("/a%20b/").unwrap()["text"], "b");
    assert_eq!(at("/a%20b").unwrap()["status"], 301);
    assert_eq!(at("/logo.png").unwrap()["bytes"], json!([137, 255, 0]));
    let tape = site.tape();
    for no in [
        ".env",
        ".github",
        "node_modules",
        "main.rs",
        "private",
        "l.json",
    ] {
        assert!(!tape.contains(no), "{no} is in the tape");
    }
}

#[test]
fn a_query_the_files_write_out_answers_as_its_file() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "index.html",
        b"<script src=\"js/app.js?v=3&amp;m=1\"></script>",
    );
    write(dir.path(), "js/app.js", b"fetch('data.json?v=2')");
    write(dir.path(), "data.json", b"{}");
    let mut site = Site::read(dir.path()).unwrap();
    site.alias_written_queries(&format!("{ORIGIN}/index.html"));
    let all = lines(&site);
    for url in ["/js/app.js?v=3&m=1", "/data.json?v=2"] {
        assert!(line(&all, &format!("{ORIGIN}{url}")).is_some(), "{url}");
    }
}

#[test]
fn the_root_stays_inside_the_checkout() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    write(dir.path(), "site/index.html", b"a");
    assert!(folder(dir.path(), "").is_ok());
    assert!(folder(dir.path(), "/site/").is_ok());
    for no in ["..", "site/../..", "nope"] {
        assert!(folder(dir.path(), no).is_err(), "{no}");
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(out.path(), dir.path().join("away")).unwrap();
        assert!(folder(dir.path(), "away").is_err());
    }
    assert!(address("//evil.example.com/x").is_err());
    assert!(address("https://evil.example.com/").is_err());
    assert_eq!(address("../../a.html").unwrap(), format!("{ORIGIN}/a.html"));
}

#[test]
fn a_step_is_one_verb_with_what_it_needs() {
    let thing = json!({ "role": "button", "name": "Add" });
    assert_eq!(verb(&json!({ "click": thing })), Ok("click"));
    assert_eq!(verb(&json!({ "back": true })), Ok("back"));
    for bad in [
        json!("click"),
        json!({}),
        json!({ "click": thing, "fill": thing }),
        json!({ "fill": thing }),
        json!({ "set": thing, "checked": "yes" }),
        json!({ "click": {} }),
        json!({ "open": "https://example.com/" }),
        json!({ "expect_text": "" }),
        json!({ "sign_in": "test" }),
    ] {
        assert!(verb(&bad).is_err(), "{bad}");
    }
}

#[test]
fn words_written_inside_the_thing_are_moved_beside_it() {
    let steps = json!([
        { "fill": { "name": "Eggs", "text": "2" } },
        { "select": { "name": "Size", "option": "L" } },
        { "set": { "name": "Gift", "checked": true } },
        { "expect": { "name": "Total", "value": "800" } },
        { "fill": { "name": "Milk", "text": "9" }, "text": "1" },
    ]);
    let read = read(Some(&steps)).unwrap();
    assert_eq!(
        read[0].1,
        json!({ "fill": { "name": "Eggs" }, "text": "2" })
    );
    assert_eq!(read[1].1["option"], "L");
    assert_eq!(read[2].1["checked"], true);
    // Left inside, the value would not be looked at and the step would pass whatever it was.
    assert_eq!(read[3].1["value"], "800");
    assert_eq!(read[4].1["text"], "1", "what is already beside it wins");
    let other = json!([{ "fill": { "label": "Eggs", "value": "2" } }]);
    assert_eq!(
        read_one(&other),
        json!({ "fill": { "name": "Eggs" }, "text": "2" })
    );
}

fn read_one(steps: &Value) -> Value {
    read(Some(steps)).unwrap().remove(0).1
}

const SEEN: &str = r#"page "Cart" https://checkout.invalid/ [epoch 1]
visibility: styled: what stylesheets hide is marked hidden
- heading "Say \"hi\"" level=1
- navigation "Top" hidden
  - link "Secret" -> https://checkout.invalid/s [e1-000000]
- list "Fruit"
  - listitem
    - button "Add [e1-ffffff]" [e1-111111]
- list "Veg"
  - listitem
    - button "Add" disabled [e1-222222]
- link "About [e9-999999]" -> https://checkout.invalid/a [e1-333333]
- checkbox "Agree" checked [e1-444444]
- textbox "Name" value="Ada" [e1-555555]
"#;

#[test]
fn a_snapshot_is_read_back_without_what_is_hidden() {
    let page = Page::read(SEEN);
    let one = |thing: Value| page.one(&thing).map(|n| n.reference.clone().unwrap());
    assert!(one(json!({ "name": "Secret" })).is_err());
    assert!(
        one(json!({ "name_has": "Add" }))
            .unwrap_err()
            .starts_with("2 things")
    );
    assert_eq!(
        one(json!({ "name_has": "Add", "nth": 2 })).unwrap(),
        "e1-222222"
    );
    assert_eq!(
        one(json!({ "role": "button", "within": { "role": "list", "name": "Veg" } })).unwrap(),
        "e1-222222"
    );
    // What a page writes in a name never passes for a reference.
    assert_eq!(one(json!({ "name_has": "About" })).unwrap(), "e1-333333");
    let holds = |verb: &str, step: Value| page.expect(verb, &step).is_ok();
    assert!(holds("expect_text", json!({ "expect_text": "Say \"hi\"" })));
    assert!(holds(
        "expect_no_text",
        json!({ "expect_no_text": "Secret" })
    ));
    assert!(holds(
        "expect_url",
        json!({ "expect_url": "checkout.invalid/" })
    ));
    assert!(holds(
        "expect_gone",
        json!({ "expect_gone": { "name": "Secret" } })
    ));
    let name = json!({ "role": "textbox", "name": "Name" });
    assert!(holds("expect", json!({ "expect": name, "value": "Ada" })));
    assert!(!holds("expect", json!({ "expect": name, "value": "Bob" })));
    let agree = json!({ "name": "Agree" });
    assert!(holds("expect", json!({ "expect": agree, "checked": true })));
    assert!(holds(
        "expect",
        json!({ "expect": { "role": "button" }, "count": 2 })
    ));
    assert!(!shortened(SEEN).contains("[e1-222222]"));
}

/// Lanes that answer from a script and keep what they were asked.
fn scripted(calls: Arc<Mutex<Vec<String>>>) -> LaneCalls {
    Arc::new(move |method: &str, params: &Value| {
        let op = params["request"]["op"].as_str().unwrap_or("");
        calls.lock().unwrap().push(format!("{method} {op}"));
        Ok(match (method, op) {
            ("e2e.open", _) => json!({ "lane": "l1" }),
            ("e2e.call", "snapshot") => json!({ "ok": true, "result": { "text": SEEN } }),
            ("e2e.call", "problems") => json!({ "ok": true, "result": {} }),
            ("e2e.call", "wait") => {
                json!({ "ok": true, "result": { "changed": false, "waited_ms": 0 } })
            }
            _ => json!({ "ok": true, "result": {} }),
        })
    })
}

#[tokio::test]
async fn a_failed_step_is_said_and_the_lane_is_closed() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "index.html", b"a");
    let calls = Arc::new(Mutex::new(Vec::new()));
    let tool = WebCheckTool::new(dir.path().to_path_buf(), scripted(calls.clone()));
    let reply = tool
        .execute(json!({ "steps": [
            { "expect_text": "Ada" },
            { "click": { "name": "Buy" } },
            { "click": { "name": "Agree" } }
        ]}))
        .await
        .unwrap();
    assert_eq!(reply["failed_step"]["step"], 2, "{reply:#}");
    let seen = calls.lock().unwrap().clone();
    assert!(!seen.iter().any(|c| c == "e2e.call act"), "{seen:?}");
    assert_eq!(seen.last().unwrap(), "e2e.close ");
}

#[tokio::test]
async fn a_bad_call_starts_no_lane() {
    let dir = tempfile::tempdir().unwrap();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let tool = WebCheckTool::new(dir.path().to_path_buf(), scripted(calls.clone()));
    for args in [
        json!({ "steps": [{ "sign_in": "test" }] }),
        json!({ "page": "https://example.com/" }),
        json!({ "root": "../" }),
        json!({}),
    ] {
        assert!(tool.execute(args.clone()).await.is_err(), "{args}");
    }
    assert!(calls.lock().unwrap().is_empty());
}

#[test]
fn a_page_file_brings_only_what_it_names() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(elsewhere.path(), "out.js", b"x");
    write(
        root,
        "order.html",
        br#"<link rel=stylesheet href=css/a.css><script src="/my app.js?v=2"></script>
<a href="more/">More</a><script>fetch('prices.json');fetch("credentials.json");
fetch(".env.json");fetch("_data/db.json");fetch("../out.js")</script>"#,
    );
    write(root, "css/a.css", b"body { background: url(../img/b.png) }");
    write(root, "img/b.png", &[0x89, 0]);
    write(root, "my app.js", b"import './js/c.mjs'");
    write(root, "js/c.mjs", b"");
    write(root, "more/index.html", b"more");
    write(root, "prices.json", b"{}");
    write(root, "credentials.json", b"{}");
    write(root, ".env.json", b"{}");
    write(root, "_data/db.json", b"{}");
    write(root, "diary.txt", b"not named by anything");
    write(root, "other.html", b"neither");

    let may = |file: &Path| !file.ends_with("credentials.json");
    let site = Site::named(root, "order.html", &may).unwrap();
    let all = lines(&site);
    for named in [
        "/order.html",
        "/css/a.css",
        "/img/b.png",
        "/my%20app.js",
        "/js/c.mjs",
        "/more/index.html",
        "/more/",
        "/prices.json",
    ] {
        assert!(line(&all, &format!("{ORIGIN}{named}")).is_some(), "{named}");
    }
    let taken: Vec<&str> = all.iter().filter_map(|l| l["url"].as_str()).collect();
    for kept in [
        "credentials",
        ".env",
        "db.json",
        "diary",
        "other.html",
        "out.js",
    ] {
        assert!(!taken.iter().any(|u| u.contains(kept)), "{kept}: {taken:?}");
    }
    assert!(Site::named(root, "gone.html", &may).is_err());
    assert!(Site::named(root, "credentials.json", &may).is_err());
}

#[test]
fn a_page_file_is_tried_only_from_hqs_own_chat() {
    use crate::e2e::refusal;
    let chat = json!({ "action": "page", "path": "/tmp/a.html", "_hq_native_session": "s1" });
    assert_eq!(refusal(&chat), None);
    let mut none = chat.clone();
    none.as_object_mut().unwrap().remove("_hq_native_session");
    assert!(refusal(&none).unwrap().contains("own chat"));
    let mut helper = chat.clone();
    helper["_hq_connector"] = json!("Claude");
    assert!(refusal(&helper).is_some());
    for (key, value) in [
        ("host", "laptop"),
        ("path", ""),
        ("path", "~/a.html"),
        ("path", "file:///tmp/a.html"),
        ("path", " /tmp/a.html"),
    ] {
        let mut bad = chat.clone();
        bad[key] = json!(value);
        assert!(refusal(&bad).is_some(), "{key}={value}");
    }
    // A step that could not run is refused here, before the card, and says the right shape.
    let mut steps = chat.clone();
    steps["steps"] = json!([{ "fill": { "name": "Eggs", "text": "2" } }]);
    assert_eq!(refusal(&steps), None);
    steps["steps"] = json!([{ "expect_text": "800" }, { "fill": { "name": "Eggs" } }]);
    let why = refusal(&steps).unwrap();
    assert!(
        why.starts_with("step 2: fill needs `text`, like {"),
        "{why}"
    );
    steps["steps"] = json!("fill Eggs");
    assert_eq!(refusal(&steps).as_deref(), Some("steps is a list"));
    // A start pointed at a file is told what to use instead.
    let start = json!({ "action": "start", "target": "/tmp/a.html", "title": "t" });
    assert!(refusal(&start).unwrap().contains("`page`"));
    assert!(crate::e2e::changes_computer(&chat), "each test asks");
    let card = crate::e2e::describe(&chat).unwrap();
    assert!(
        card.contains("/tmp/a.html") && card.contains("this one test"),
        "{card}"
    );
}

#[tokio::test]
async fn a_page_file_is_not_opened_without_the_owners_yes() {
    use hq_tool_api::registry::HqTool;
    let args = json!({ "action": "page", "path": "/tmp/a.html", "_hq_native_session": "s1" });
    let refused = crate::e2e::E2eTool::new().execute(args).await.unwrap_err();
    assert_eq!(refused.to_string(), crate::owner_attestation::REFUSED);
}
