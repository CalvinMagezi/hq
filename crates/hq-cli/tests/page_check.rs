//! `web_check` end to end: the coder's tool over `hq_host::Lanes` and the real `hq e2e-worker`,
//! against a made-up static site in a temporary checkout.
#![cfg(unix)]

use hq_host::Lanes;
use hq_tool_api::registry::HqTool;
use hq_tools::e2e::checkout::{LaneCalls, WebCheckTool};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

fn write(root: &Path, path: &str, text: &str) {
    let file = root.join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

fn site(checkout: &Path) {
    write(
        checkout,
        "site/index.html",
        r#"<!doctype html><html lang="en"><head><title>Shopping</title>
<link rel="stylesheet" href="/style.css"></head><body><h1>Loading</h1>
<label>New item <input id="item"></label><button id="add">Add</button>
<ul id="list" aria-label="Items"></ul><p id="count">0 left</p>
<a href="/about/">About</a><script src="app.js?v=3"></script></body></html>"#,
    );
    write(
        checkout,
        "site/app.js",
        r#"const list = document.getElementById("list");
document.getElementById("add").addEventListener("click", () => {
  const row = document.createElement("li");
  row.textContent = document.getElementById("item").value;
  list.appendChild(row);
  document.getElementById("count").textContent = list.children.length + " left";
});
fetch("data.json?v=2").then(r => r.json()).then(d => {
  document.querySelector("h1").textContent = d.title;
});"#,
    );
    write(checkout, "site/style.css", "h1 { color: green }");
    write(checkout, "site/data.json", r#"{"title":"Groceries"}"#);
    write(
        checkout,
        "site/about/index.html",
        "<title>About</title><h1>About us</h1><a href=\"../\">Home</a>",
    );
    write(
        checkout,
        "site/broken.html",
        r#"<title>Broken</title><h1>Order</h1>
<form action="/order" method="post"><input aria-label="Name" name="n"><button>Order</button></form>
<script src="/gone.js"></script><script src="https://cdn.example.com/x.js"></script>
<script>fetch("data.json?at=" + Date.now()).catch(() => {});
missingThing();</script>"#,
    );
}

fn lanes(dir: &Path) -> (Arc<Lanes>, LaneCalls) {
    let lanes = Arc::new(Lanes::new(
        dir.join("lanes"),
        dir.join("browser"),
        vec![
            env!("CARGO_BIN_EXE_hq").into(),
            "e2e-worker".into(),
            "--max-cpu-secs".into(),
            "60".into(),
        ],
    ));
    let inner = lanes.clone();
    let calls: LaneCalls = Arc::new(move |method: &str, params: &Value| match method {
        "e2e.open" => inner.open(params),
        "e2e.call" => inner.call(params),
        "e2e.close" => inner.close(params),
        other => panic!("unexpected {other}"),
    });
    (lanes, calls)
}

#[tokio::test(flavor = "multi_thread")]
async fn the_coder_tries_a_page_from_its_checkout_with_no_server() {
    let dir = tempfile::tempdir().unwrap();
    let checkout = dir.path().join("checkout");
    site(&checkout);
    let (lanes, calls) = lanes(dir.path());
    let tool = WebCheckTool::new(checkout, calls);

    let reply = tool
        .execute(json!({ "root": "site", "steps": [
            { "expect_text": "Groceries" },
            { "fill": { "role": "textbox", "name": "New item" }, "text": "milk" },
            { "click": { "role": "button", "name": "Add" } },
            { "expect_text": "1 left" },
            { "expect": { "role": "textbox", "name": "New item" }, "value": "milk" },
            { "expect": { "role": "listitem", "within": { "role": "list", "name": "Items" } }, "count": 1 },
            { "expect_no_problems": true },
            { "click": { "role": "link", "name": "About" } },
            { "expect_url": "/about/" },
            { "expect_text": "About us" },
            { "back": true },
            { "expect_text": "Groceries" }
        ]}))
        .await
        .unwrap();
    assert_eq!(reply["steps_passed"], 12, "{reply:#}");
    assert_eq!(reply["failed_step"], Value::Null, "{reply:#}");
    assert_eq!(reply["problems"], json!({}), "{reply:#}");

    let reply = tool
        .execute(json!({ "root": "site", "page": "broken.html", "steps": [
            { "fill": { "name": "Name" }, "text": "a" },
            { "click": { "role": "button", "name": "Order" } },
            { "expect_no_problems": true }
        ]}))
        .await
        .unwrap();
    let said = reply.to_string();
    assert_eq!(reply["steps_passed"], Value::Null, "{reply:#}");
    for part in [
        "missingThing",
        "/gone.js",
        "not among the page's files",
        "cdn.example.com",
        "made up while running",
    ] {
        assert!(said.contains(part), "no {part} in {reply:#}");
    }

    let reply = tool
        .execute(json!({ "root": "site", "steps": [{ "click": { "name": "Buy" } }] }))
        .await
        .unwrap();
    assert_eq!(reply["failed_step"]["step"], 1, "{reply:#}");

    // Every lane was closed, and none left its answers on disk.
    assert_eq!(lanes.list(&json!({}))["lanes"], json!([]));
    let runs = dir.path().join("browser/runs");
    for run in std::fs::read_dir(runs).unwrap().flatten() {
        assert!(!run.path().join("sealed.jsonl").exists());
    }
}

#[test]
fn a_sealed_lane_takes_no_login_and_is_only_hqs_own() {
    let dir = tempfile::tempdir().unwrap();
    let (lanes, _) = lanes(dir.path());
    let ask = json!({ "target": "https://checkout.invalid", "title": "t", "sealed": "" });
    let mut with_login = ask.clone();
    with_login["profiles"] = json!(["shop"]);
    let mut theirs = ask.clone();
    theirs["holder"] = json!("helper-1");
    let mut chromium = ask;
    chromium["engine"] = json!("chromium");
    for refused in [with_login, theirs, chromium] {
        assert_eq!(
            lanes.open(&refused).unwrap_err().0,
            "unsupported",
            "{refused}"
        );
    }
}

/// What HQ's chat does with a page it has just written: `e2e`'s `page`, on the real engine.
#[tokio::test(flavor = "multi_thread")]
async fn hq_tries_a_page_file_it_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let work = dir.path().join("work");
    write(
        &work,
        "order.html",
        r#"<!doctype html><html lang="en"><head><title>Order</title></head><body><h1>Order</h1>
<label>Eggs <input id="eggs" type="number" value="0"></label>
<label>Milk <input id="milk" type="number" value="0"></label>
<button id="add">Total</button><p id="total">Total: 0</p>
<script src="total.js"></script></body></html>"#,
    );
    write(
        &work,
        "total.js",
        r#"document.getElementById("add").addEventListener("click", () => {
  const n = id => Number(document.getElementById(id).value);
  document.getElementById("total").textContent = "Total: " + (n("eggs") * 400 + n("milk") * 1500);
});"#,
    );
    let (lanes, calls) = lanes(dir.path());
    let args = json!({ "path": work.join("order.html"), "steps": [
        // The two other shapes models write.
        { "fill": { "label": "Eggs", "value": "2" } },
        { "fill": { "name": "Milk", "text": "1" } },
        { "click": { "role": "button", "name": "Total" } },
        { "expect_text": "Total: 2300" },
        { "expect_no_problems": true }
    ]});
    let reply = tokio::task::spawn_blocking(move || hq_tools::e2e::try_page(&args, &calls))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reply["steps_passed"], 5, "{reply:#}");
    assert_eq!(reply["files"], 2, "{reply:#}");
    assert_eq!(lanes.list(&json!({}))["lanes"], json!([]));
}
