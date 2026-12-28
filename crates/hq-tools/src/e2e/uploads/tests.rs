use super::*;

fn start(uploads: Value) -> Value {
    json!({
        "action": "start",
        "target": "http://localhost:4179",
        "title": "upload form",
        "host": "macbook",
        "uploads": uploads,
    })
}

#[test]
fn files_are_written_in_the_call_or_are_a_sample_and_never_a_path() {
    let good = start(json!([
        { "name": "notes.csv", "text": "a,b\n" },
        { "name": "photo.png" },
        { "name": "receipt.pdf" },
        { "name": "blob.bin", "base64": "AAEC" },
    ]));
    assert_eq!(mistake(&good), None);
    let sent = for_host(&good);
    assert_eq!(sent.len(), 4);
    assert_eq!(sent[0]["data"], STANDARD.encode("a,b\n"));
    assert_eq!(sent[1]["data"], SAMPLE_PNG);
    assert_eq!(sent[3]["data"], "AAEC");
    assert!(
        sent.iter()
            .all(|f| f.as_object().is_some_and(|f| f.len() == 2))
    );

    for bad in [
        json!("notes.csv"),
        json!([{ "name": "/etc/passwd", "text": "x" }]),
        json!([{ "name": "../x.txt", "text": "x" }]),
        json!([{ "name": "a\nAllow all.txt", "text": "x" }]),
        json!([{ "name": "notes.txt" }]),
        json!([{ "name": "a.txt", "text": "x", "base64": "AAEC" }]),
        json!([{ "name": "a.txt", "base64": "not base64!" }]),
        json!([{ "name": "a.txt", "text": "x" }, { "name": "a.txt", "text": "y" }]),
        json!([{ "name": "big.txt", "text": "x".repeat(MAX_BYTES + 1) }]),
        json!(vec![json!({ "name": "a.png" }); MAX_FILES + 1]),
    ] {
        assert!(mistake(&start(bad.clone())).is_some(), "{bad}");
    }
}

#[test]
fn the_card_names_the_files_and_a_yes_without_them_does_not_cover_them() {
    let args = start(json!([{ "name": "receipt.pdf" }]));
    assert!(refusal(&args).is_none());
    assert_eq!(engine_of(&args), "ekyuma");
    let card = describe(&args).unwrap();
    assert!(card.contains("receipt.pdf"), "{card}");
    for (key, value) in [("engine", "chromium"), ("device", "phone")] {
        let mut other = args.clone();
        other[key] = json!(value);
        assert!(refusal(&other).is_some(), "{key}");
    }
    let plain = start(json!([]));
    assert!(!describe(&plain).unwrap().contains("upload forms"));
    yes::remember(&plain, "macbook");
    assert!(yes::covers(&plain));
    assert!(!yes::covers(&args));
}

#[test]
fn attaching_names_files() {
    let act = |files: Value| json!({"action":"act","lane":"l1-1","act":{"type":"attach","reference":"e1-a","files":files}});
    assert!(refusal(&act(json!(["receipt.pdf"]))).is_none());
    assert!(refusal(&act(json!([]))).is_none());
    assert!(refusal(&act(json!("receipt.pdf"))).is_some());
    assert!(refusal(&act(json!(["../x"]))).is_some());
    assert_eq!(
        request_for("act", &act(json!(["a.png"])))["action"]["files"],
        json!(["a.png"])
    );
}
