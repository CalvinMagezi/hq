//! The files a sealed lane is handed, how a snapshot is read back, and how a run ends. The whole
//! path with the real engine is `crates/hq-cli/tests/page_check.rs`.

use super::site::{Site, folder};
use super::steps::{Page, verb};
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
