use std::collections::BTreeMap;

use crate::*;

const TODAY: &str = "2027-01-02";

fn study() -> Study {
    Study::read(EXAMPLE).unwrap()
}

fn change(json: serde_json::Value) -> Change {
    serde_json::from_value(json).unwrap()
}

#[test]
fn the_totals_match_the_sums_done_by_hand() {
    let s = study();
    let of = |id: &str| compute(&s, id).unwrap();

    let current = of("current");
    assert_eq!(
        (current.totals.known(), current.totals.missing.len()),
        (0, 0)
    );

    // 6 rotten posts at 12,000 = 72,000. 6 / 4 = 1.5 days at 20,000 = 30,000.
    // The gate has no price and the drain has no length.
    let minimal = of("minimal");
    assert_eq!(minimal.totals.materials, 72_000);
    assert_eq!(minimal.totals.labour, 30_000);
    let missing: Vec<&str> = minimal
        .totals
        .missing
        .iter()
        .map(|m| m.element.as_str())
        .collect();
    assert_eq!(missing, ["gate", "drain"]);
    assert!(minimal.unmeasured.contains("drain.run"));

    // Fence 14,000 x 10,000, round it 48,000. Posts ceil(48000 / 2500) = 20 -> 240,000.
    // Rails 48000 * 3 / 4000 = 36, plus 10% = 39.6, buy 40 -> 360,000. Labour 4 days -> 80,000.
    // Roof 6000 x 10000 / 1.8 m2 = 33.33 sheets, plus 5% = 35, buy 35 -> 1,330,000.
    // 4 roof posts 48,000. 3 days 60,000. Trough 150,000. Gate unknown.
    let expansion = of("expansion");
    let line = |key: &str| {
        let (el, item) = key.split_once('.').unwrap();
        expansion
            .lines
            .iter()
            .find(|l| l.element == el && l.item == item)
            .unwrap()
            .clone()
    };
    assert_eq!(line("fence.posts").cost, Some(240_000));
    assert_eq!(line("fence.rails").buy, Some(40.0));
    assert_eq!(line("shelter.sheets").buy, Some(35.0));
    assert_eq!(
        expansion.totals.materials,
        240_000 + 360_000 + 1_330_000 + 48_000 + 150_000
    );
    assert_eq!(expansion.totals.labour, 80_000 + 60_000);
    assert_eq!(expansion.totals.missing.len(), 1);
    assert!(!expansion.totals.complete());
}

#[test]
fn a_change_marks_only_what_it_touches_and_keeps_the_old_decision() {
    let mut s = study();
    let before = compute_all(&s).unwrap();
    let revisions: BTreeMap<String, String> = before
        .iter()
        .map(|c| (c.alternative.clone(), c.revision.clone()))
        .collect();
    record_published(&mut s, revisions.clone(), vec![], TODAY);
    record_decision(
        &mut s,
        "minimal",
        &revisions["minimal"],
        "start small",
        TODAY,
    )
    .unwrap();
    assert!(stale(&s).unwrap().is_empty());

    // Only the expansion reads the post spacing.
    let changed = apply(
        &mut s,
        &[change(serde_json::json!(
            {"op": "value", "alternative": "expansion", "name": "post_spacing", "value": 2000}
        ))],
        TODAY,
    )
    .unwrap();
    assert_eq!(changed, ["expansion"]);
    assert_eq!(stale(&s).unwrap(), ["expansion"]);

    // A rename is the same numbers.
    let rename = serde_json::json!(
        {"op": "rename", "alternative": "minimal", "id": "gate", "name": "Crush gate"}
    );
    assert!(apply(&mut s, &[change(rename)], TODAY).unwrap().is_empty());

    // A dimension is withdrawn: what needs it is unknown, not zero.
    let withdraw = serde_json::json!(
        {"op": "withdraw", "id": "pen.length", "reason": "tape read from the wrong end"}
    );
    let changed = apply(&mut s, &[change(withdraw)], TODAY).unwrap();
    assert_eq!(changed, ["current", "minimal", "expansion"]);
    let expansion = compute(&s, "expansion").unwrap();
    assert_eq!(expansion.geometry["fence"], None);
    let rails = expansion.lines.iter().find(|l| l.item == "rails").unwrap();
    assert_eq!((rails.cost, rails.net), (None, None));
    assert_eq!(rails.unknown.as_deref(), Some("Pen length was withdrawn"));

    // The corrected reading brings the numbers back, and they moved.
    let measure = serde_json::json!(
        {"op": "measure", "id": "pen.length", "value": 10500, "observed": TODAY,
         "evidence": ["as:pen-length-2"]}
    );
    apply(&mut s, &[change(measure)], TODAY).unwrap();
    assert!(compute(&s, "expansion").unwrap().totals.known() > 0);

    // The old decision is still there, on the numbers it was made on.
    let kept = s
        .log
        .iter()
        .find_map(|e| match e {
            Entry::Decision {
                revision,
                known_total,
                ..
            } => Some((revision.clone(), *known_total)),
            _ => None,
        })
        .unwrap();
    assert_eq!(kept, (revisions["minimal"].clone(), 102_000));
    let note = comparison_note(&s, TODAY).unwrap();
    assert!(note.contains("made on earlier numbers"), "{note}");
    assert!(record_decision(&mut s, "expansion", &revisions["expansion"], "", TODAY).is_err());
}

#[test]
fn a_change_that_would_break_the_study_changes_nothing() {
    let mut s = study();
    let was = s.clone();
    for bad in [
        serde_json::json!({"op": "value", "alternative": "current", "name": "pen.length", "value": 1}),
        serde_json::json!({"op": "price", "id": "gate", "price": 5000}),
        serde_json::json!({"op": "remove", "alternative": "expansion", "id": "fence"}),
        serde_json::json!({"op": "measure", "id": "fence.height", "value": 0}),
        serde_json::json!({"op": "measure", "id": "new.one", "value": 5}),
    ] {
        let first = change(serde_json::json!(
            {"op": "value", "alternative": "expansion", "name": "rails", "value": 4}
        ));
        assert!(
            apply(&mut s, &[first, change(bad.clone())], TODAY).is_err(),
            "{bad}"
        );
        assert_eq!(s, was, "{bad}");
    }
}

#[test]
fn an_unknown_price_is_never_a_zero() {
    let s = study();
    let note = comparison_note(&s, TODAY).unwrap();
    assert!(
        note.contains("| gate | Gate | 1 | 0 | 1 | each | unknown | unknown | no price for Gate |"),
        "{note}"
    );
    assert!(
        note.contains("at least UGX 102,000, 2 lines unknown"),
        "{note}"
    );
    assert!(note.contains("| Known subtotal |"));
    let markup = canvas_markup(&s, TODAY).unwrap();
    assert!(markup.contains("To measure: Drain run."), "{markup}");
}

#[test]
fn one_review_task_for_one_revision() {
    let mut s = study();
    let revision = compute(&s, "expansion").unwrap().revision;
    let task = task_proposal(&s, "expansion", &revision).unwrap();
    assert_eq!(task["external_id"], format!("study-expansion-{revision}"));
    let body = task["description"].as_str().unwrap();
    assert!(body.contains("- gate: no price for Gate"), "{body}");
    assert!(body.find("Build the longer fence") < body.find("Roof the shelter"));
    assert!(task_proposal(&s, "expansion", "000000000000").is_err());
    record_task(&mut s, "expansion", &revision, "tk-1", TODAY).unwrap();
    record_task(&mut s, "expansion", &revision, "tk-1", TODAY).unwrap();
    assert!(record_task(&mut s, "expansion", &revision, "tk-2", TODAY).is_err());
    // The log survives a round trip through the note.
    assert_eq!(Study::read(&s.write()).unwrap(), s);
}

#[test]
fn looking_says_where_each_number_came_from() {
    let s = study();
    let seen = inspect(&s, "2027-01-12", Some("expansion"), Some("fence")).unwrap();
    assert_eq!(seen["entity"], "bound");
    assert_eq!(seen["measurements"][0]["age_days"], 10);
    assert_eq!(seen["materials_and_work"][0]["quote_age_days"], 23);
    assert_eq!(
        seen["then"],
        serde_json::json!(["Shelter", "Trough", "Gate"])
    );
    // The number on the plan selects the same element.
    assert_eq!(
        inspect(&s, TODAY, Some("expansion"), Some("1")).unwrap()["element"],
        "fence"
    );

    let why = explain(&s, TODAY, "expansion", Some("fence.posts")).unwrap();
    let line = &why["lines"][0];
    assert_eq!(line["arithmetic"], "20 x 12000 = 240000");
    assert_eq!(line["quantity"]["sum"], "ceil(2*(w+d)/post_spacing)");
    let input = |name: &str| {
        let with = line["quantity"]["with"].as_array().unwrap();
        with.iter().find(|i| i["name"] == name).unwrap().clone()
    };
    assert_eq!(input("w")["value"], 14000.0);
    assert_eq!(input("w")["from"], "element size: pen.length + 4000");
    assert_eq!(
        input("post_spacing")["from"],
        "chosen in this alternative, not measured"
    );

    let all = inspect(&s, TODAY, None, None).unwrap();
    let issues = all["issues"].to_string();
    assert!(
        issues.contains("Drain run is not measured; minimal needs it"),
        "{issues}"
    );
    assert!(issues.contains("no price for Gate"), "{issues}");
    assert_eq!(days_between("2026-12-31", "2027-01-01"), Some(1));
    assert_eq!(days_between("2028-02-28", "2028-03-01"), Some(2));
}

#[test]
fn sums_are_read_strictly() {
    let mut s = study();
    for bad in ["2**3", "sqrt(4)", "pen.length +", "__x", "1 / 0", "nobody"] {
        s.alternatives[2].elements[0].items[0].qty = Expr::Text(bad.into());
        assert!(
            s.check()
                .and_then(|()| compute(&s, "expansion").map(|_| ()))
                .is_err(),
            "{bad}"
        );
    }
}

/// The frozen Hoima-shaped samples: dimensions as the shared oracle reads them.
#[test]
fn the_shared_site_samples_read_the_same_way() {
    let root = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../fixtures/site-lab/v1/site"
    );
    let read = |name: &str| std::fs::read_to_string(format!("{root}/{name}")).unwrap();
    let expected: serde_json::Value = serde_json::from_str(&read("expected.json")).unwrap();
    let scenario: serde_json::Value = serde_json::from_str(&read("scenario.json")).unwrap();
    let batches: Vec<String> = scenario["deliveries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| read(p.as_str().unwrap().strip_prefix("site/").unwrap()))
        .collect();
    let batches: Vec<&str> = batches.iter().map(String::as_str).collect();
    let got = readings(&batches).unwrap();
    let room = "01900000-0000-7000-8000-000000000002";
    let of = |p: &str| got.readings.get(&(room.to_string(), p.to_string()));
    for (property, want) in expected["dimensions"].as_object().unwrap() {
        match (want["state"].as_str().unwrap(), of(property)) {
            (
                "known",
                Some(Reading::Known {
                    value, evidence, ..
                }),
            ) => {
                assert_eq!(*value, want["value"].as_f64().unwrap(), "{property}");
                assert_eq!(serde_json::json!(evidence), want["inputs"], "{property}");
            }
            ("withdrawn", Some(Reading::Withdrawn { .. })) | ("unknown", None) => {}
            (state, other) => panic!("{property} should be {state}, read {other:?}"),
        }
    }

    // The two layouts, priced as nothing: one has a floor area, one waits for the height.
    let measure = |id: &str| {
        let value = match of(id) {
            Some(Reading::Known { value, .. }) => Some(*value),
            _ => None,
        };
        serde_json::json!({ "id": id, "label": id, "unit": "mm", "value": value })
    };
    let layout = |id: &str, height: &str| {
        serde_json::json!({ "id": id, "name": id,
            "elements": [{ "id": "floor", "name": "Floor", "kind": "box", "at": [0, 0],
                "size": ["room.width", "room.length", height],
                "items": [{ "id": "screed", "price": "screed", "qty": "w*d/1000000" }] }] })
    };
    let s = Study::read(
        &serde_json::json!({
            "schema": "hq.study.v1", "title": "Room", "site": "lab-01",
            "measurements": [measure("room.width"), measure("room.length"), measure("room.height")],
            "prices": [{ "id": "screed", "label": "Screed", "unit": "m2" }],
            "alternatives": [layout("layout-a", "1"), layout("layout-b", "room.height")],
        })
        .to_string(),
    )
    .unwrap();
    let a = compute(&s, "layout-a").unwrap();
    let area = expected["layouts"]["layout-a"]["floor_area_mm2"]
        .as_f64()
        .unwrap();
    assert_eq!(a.lines[0].net, Some(area / 1_000_000.0));
    let b = compute(&s, "layout-b").unwrap();
    assert_eq!(b.geometry["floor"], None);
    assert_eq!(b.unmeasured.iter().collect::<Vec<_>>(), ["room.height"]);
}

#[test]
fn the_drawing_lays_out_cleanly_and_the_model_nodes_are_bound_by_id() {
    let s = study();
    let markup = canvas_markup(&s, TODAY).unwrap();
    let canvas = hq_canvas::parse(&markup).unwrap_or_else(|e| panic!("{e}\n{markup}"));
    let laid = hq_canvas::layout(&canvas, &hq_canvas::NoAssets).unwrap();
    assert!(laid.findings.is_empty(), "{:?}", laid.findings);
    let c = compute(&s, "expansion").unwrap();
    let alt = s.alternative("expansion").unwrap();
    let alone = hq_canvas::parse(&model_canvas(alt, &c).unwrap()).unwrap();
    let alone = hq_canvas::layout(&alone, &hq_canvas::NoAssets).unwrap();
    let board = &alone.boards[0];
    let glb = board.model_file(hq_canvas::ModelFile::Glb).unwrap();
    let len = u32::from_le_bytes(glb[12..16].try_into().unwrap()) as usize;
    let doc: serde_json::Value = serde_json::from_slice(&glb[20..20 + len]).unwrap();
    let nodes: Vec<String> = doc["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|n| n.get("mesh").is_some())
        .map(|n| n["name"].as_str().unwrap().to_string())
        .collect();
    assert!(nodes.contains(&"fence-post1".to_string()), "{nodes:?}");

    // The frame the sidecar claims: metres, the ground's middle at x = z = 0, its underside at y = 0.
    let ground = doc["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["name"] == "ground")
        .unwrap();
    let mesh = ground["mesh"].as_u64().unwrap() as usize;
    let at = doc["meshes"][mesh]["primitives"][0]["attributes"]["POSITION"]
        .as_u64()
        .unwrap();
    let bounds = &doc["accessors"][at as usize];
    let edge = |k: &str, i: usize| (bounds[k][i].as_f64().unwrap() * 1000.0).round();
    assert_eq!(
        (edge("min", 0), edge("max", 0)),
        (-7500.0, 7500.0),
        "{bounds}"
    );
    assert_eq!((edge("min", 1), edge("max", 1)), (0.0, 100.0), "{bounds}");
    assert_eq!(
        (edge("min", 2), edge("max", 2)),
        (-5500.0, 5500.0),
        "{bounds}"
    );

    let sidecar = binding(&s, alt, &c, &nodes);
    assert_eq!(sidecar["model_revision"], c.revision);
    let entity = |node: &str| {
        sidecar["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|n| n["node_id"] == node)
            .unwrap()["entity_id"]
            .clone()
    };
    assert_eq!(
        entity("fence-rail-n"),
        "01900000-0000-7000-8000-000000000101"
    );
    assert_eq!(entity("shelter"), "01900000-0000-7000-8000-000000000102");
    assert_eq!(
        entity("shelter-post4"),
        "01900000-0000-7000-8000-000000000102"
    );
    assert_eq!(entity("ground"), "01900000-0000-7000-8000-000000000100");
    assert!(
        entity("trough").is_null(),
        "a node nobody bound stays unbound"
    );
}

#[test]
fn a_field_measurement_is_read_and_a_complete_export_takes_it_back() {
    let line = |batch: &str, key: &str, value: serde_json::Value| {
        serde_json::json!({
            "schema": "ekifo.ingest.v0", "source_id": "src:capture-made-up", "record_key": key,
            "record_rev": 1, "event_type": "observation.recorded",
            "batch": { "batch_id": batch, "completeness": "complete" },
            "payload": { "content": { "value": value },
                "structure": { "entity_id": "lab-pen", "property": key, "unit": "m",
                    "assertion_id": format!("as:{key}"), "epistemic_kind": "observed" } }
        })
        .to_string()
    };
    let long = serde_json::json!({ "what": "long wall", "metres": 12, "method": "tape" });
    let short = serde_json::json!({ "what": "short wall", "metres": 8, "method": "paced" });
    let first = [
        line("1", "measurement.a", long.clone()),
        line("1", "measurement.b", short),
    ];
    let first = first.join("\n");
    let got = readings(&[&first]).unwrap();
    assert!(got.complete.contains("src:capture-made-up"));
    let of = |got: &Export, p: &str| got.readings[&("lab-pen".into(), p.into())].clone();
    let Reading::Known {
        value,
        what,
        method,
        ..
    } = of(&got, "measurement.b")
    else {
        panic!("not read");
    };
    assert_eq!(
        (value, what.as_deref(), method.as_deref()),
        (8.0, Some("short wall"), Some("paced"))
    );

    let second = line("2", "measurement.a", long);
    let got = readings(&[&first, &second]).unwrap();
    assert!(matches!(of(&got, "measurement.a"), Reading::Known { .. }));
    assert!(matches!(
        of(&got, "measurement.b"),
        Reading::Withdrawn { .. }
    ));
}
