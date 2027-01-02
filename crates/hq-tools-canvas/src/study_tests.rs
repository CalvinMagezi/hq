use std::path::Path;

use hq_tool_api::registry::HqTool;
use serde_json::{Value, json};

use crate::create_canvas_tools;

fn tool(vault: &Path) -> Box<dyn HqTool> {
    create_canvas_tools(vault.to_path_buf(), None)
        .into_iter()
        .find(|t| t.name() == "layout_study")
        .unwrap()
}

fn example() -> Value {
    serde_json::from_str(hq_study::EXAMPLE).unwrap()
}

async fn run(t: &dyn HqTool, args: Value) -> Value {
    t.execute(args).await.unwrap()
}

fn files(out: &Value) -> Vec<String> {
    out["files_written"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn a_study_goes_through_all_five_ways_of_looking_and_changing_it() {
    let v = tempfile::tempdir().unwrap();
    let t = tool(v.path());
    let t = t.as_ref();
    let made = run(t, json!({"action": "design", "study": example()})).await;
    let path = made["path"].as_str().unwrap().to_string();
    assert_eq!(path, "Notebooks/Design/Pen options.md");
    assert!(made["files"][0]["shows"].as_bool().unwrap(), "{made}");
    assert!(crate::is_canvas(
        &std::fs::read_to_string(v.path().join(&path)).unwrap()
    ));
    // The drawing in the note draws, with nothing for the check to say.
    let laid = crate::look::lay(v.path(), &path).unwrap();
    assert!(laid.findings.is_empty(), "{:?}", laid.findings);

    // Inspect and explain.
    let seen = run(
        t,
        json!({"action": "inspect", "path": path, "alternative": "expansion", "element": "2"}),
    )
    .await;
    assert_eq!(seen["element"], "shelter");
    let why = run(
        t,
        json!({"action": "explain", "path": path, "alternative": "expansion"}),
    )
    .await;
    assert_eq!(why["total"]["known_total"], 2_268_000);
    assert_eq!(why["total"]["unknown_lines"], 1);

    // Export: a sheet note, and a model with its binding for each option.
    let out = run(t, json!({"action": "simulate", "path": path})).await;
    let first = files(&out);
    assert_eq!(first.len(), 7, "{first:?}");
    let comparison = std::fs::read_to_string(v.path().join(&first[0])).unwrap();
    assert!(comparison.contains("suite_kind: sheet"));
    let binding: Value = serde_json::from_str(
        &std::fs::read_to_string(v.path().join(first.last().unwrap())).unwrap(),
    )
    .unwrap();
    assert_eq!(binding["schema"], "site.model_binding.v1");
    let again = run(t, json!({"action": "simulate", "path": path})).await;
    assert_eq!(files(&again), first, "nothing changed, nothing new");

    // A what-if saves nothing.
    let before = std::fs::read_to_string(v.path().join(&path)).unwrap();
    let tried = run(
        t,
        json!({"action": "simulate", "path": path, "changes": [
            {"op": "price", "id": "gate", "price": 90000, "quoted": "2027-01-02"}
        ]}),
    )
    .await;
    assert_eq!(tried["saved"], false);
    assert_eq!(tried["with_changes"][2]["known_total"], 2_358_000);
    assert_eq!(
        std::fs::read_to_string(v.path().join(&path)).unwrap(),
        before
    );

    // Operate: propose, then link, against the revision that was seen.
    let revision = why["revision"].as_str().unwrap().to_string();
    let args = json!({"action": "operate", "path": path, "alternative": "expansion", "revision": revision});
    let proposed = run(t, args.clone()).await;
    assert_eq!(proposed["created"], false);
    let mut link = args;
    link["task_id"] = json!("tk-1");
    run(t, link).await;
    let linked = run(t, json!({"action": "simulate", "path": path})).await;
    let second = files(&linked);
    assert_ne!(second[0], first[0], "the old export is kept");
    assert!(
        std::fs::read_to_string(v.path().join(&second[0]))
            .unwrap()
            .contains("tk-1 reviews expansion")
    );

    // Design: a changed dimension makes the exports old, and the stale review is refused.
    let changed = run(
        t,
        json!({"action": "design", "path": path, "changes": [
            {"op": "measure", "id": "pen.width", "value": 9000, "observed": "2027-01-02"}
        ]}),
    )
    .await;
    assert_eq!(
        changed["exports_out_of_date"],
        json!(["current", "minimal", "expansion"])
    );
    let old = t
        .execute(json!({"action": "operate", "path": path, "alternative": "expansion", "revision": revision}))
        .await;
    assert!(old.unwrap_err().to_string().contains("the numbers changed"));
    let note = std::fs::read_to_string(v.path().join(&path)).unwrap();
    assert!(note.contains("Exported files are out of date"), "{note}");
}

#[tokio::test]
async fn readings_come_in_from_a_batch_and_a_bad_change_writes_nothing() {
    let v = tempfile::tempdir().unwrap();
    let t = tool(v.path());
    let mut study = example();
    study["measurements"][0]["id"] = json!("room.width");
    let study = study.to_string().replace("pen.length", "room.width");
    let study: Value = serde_json::from_str(&study).unwrap();
    let made = run(t.as_ref(), json!({"action": "design", "study": study})).await;
    let path = made["path"].as_str().unwrap().to_string();

    let samples = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/site-lab/v1/site/world"
    );
    let batches: String = ["01-first-visit", "02-late-correction", "03-withdrawal"]
        .iter()
        .map(|n| std::fs::read_to_string(format!("{samples}/{n}.ndjson")).unwrap())
        .collect();
    std::fs::create_dir_all(v.path().join("Notebooks/Imports")).unwrap();
    std::fs::write(v.path().join("Notebooks/Imports/room.ndjson"), batches).unwrap();
    run(
        t.as_ref(),
        json!({"action": "design", "path": path, "changes": [
            {"op": "import", "path": "Notebooks/Imports/room.ndjson"}
        ]}),
    )
    .await;
    let seen = run(t.as_ref(), json!({"action": "inspect", "path": path})).await;
    assert_eq!(seen["measurements"][0]["value"], 3200.0);
    assert_eq!(
        seen["measurements"][0]["evidence"],
        json!(["as:r1-width-2"])
    );

    // A tape measurement is matched by its words, in metres, and goes when a later complete
    // export from the same source no longer has it.
    let tape = |batch: &str, key: &str, what: &str, metres: f64| {
        json!({
            "schema": "ekifo.ingest.v0", "source_id": "src:capture-made-up", "record_key": key,
            "record_rev": 1, "event_type": "observation.recorded",
            "batch": {"batch_id": batch, "completeness": "complete"},
            "payload": {"content": {"value": {"what": what, "metres": metres, "method": "tape"}},
                "structure": {"entity_id": "lab-pen", "property": key, "unit": "m",
                    "assertion_id": format!("as:{key}:{batch}"), "epistemic_kind": "observed"}}
        })
        .to_string()
    };
    let label = seen["measurements"][1]["label"]
        .as_str()
        .unwrap()
        .to_string();
    for (name, batch) in [
        ("tape", tape("1", "measurement.a", &label, 5.5)),
        ("gone", tape("2", "measurement.b", "something else", 1.0)),
    ] {
        std::fs::write(
            v.path().join(format!("Notebooks/Imports/{name}.ndjson")),
            batch,
        )
        .unwrap();
        run(
            t.as_ref(),
            json!({"action": "design", "path": path, "changes": [
                {"op": "import", "path": format!("Notebooks/Imports/{name}.ndjson")}
            ]}),
        )
        .await;
        let seen = run(t.as_ref(), json!({"action": "inspect", "path": path})).await;
        let second = &seen["measurements"][1];
        match name {
            "tape" => assert_eq!(second["value"], 5500.0, "{second}"),
            _ => assert_eq!(second["value"], Value::Null, "{second}"),
        }
    }

    let before = std::fs::read_to_string(v.path().join(&path)).unwrap();
    let bad = t
        .execute(json!({"action": "design", "path": path, "changes": [
            {"op": "value", "alternative": "expansion", "name": "rails", "value": 4},
            {"op": "price", "id": "nothing"}
        ]}))
        .await;
    assert!(bad.is_err());
    assert_eq!(
        std::fs::read_to_string(v.path().join(&path)).unwrap(),
        before
    );
}
