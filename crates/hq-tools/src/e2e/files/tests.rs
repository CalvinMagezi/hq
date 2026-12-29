use super::*;
use std::sync::Mutex;

/// A host holding `file` (base64) for whatever is asked, handed over `step` characters at a time.
fn host<'a>(
    file: &'a str,
    step: usize,
    extra: Value,
    seen: &'a Mutex<Vec<Value>>,
) -> impl Fn(&str, Value) -> Result<Value> + 'a {
    move |method: &str, params: Value| {
        assert_eq!(method, "e2e.call");
        let request = params["request"].clone();
        seen.lock().unwrap().push(request.clone());
        if request["op"] == json!("piece") {
            let at = request["at"].as_u64().unwrap() as usize;
            let end = file.len().min(at + step);
            return Ok(json!({ "ok": true, "result": { "data": &file[at..end] } }));
        }
        let mut result = extra.clone();
        result["held"] = json!(file.len());
        Ok(json!({ "ok": true, "result": result }))
    }
}

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

#[test]
fn a_pdf_is_read_in_pieces_and_kept_in_downloads() {
    let vault = tempfile::tempdir().unwrap();
    let file = b64(b"%PDF-1.7 a page");
    let seen = Mutex::new(Vec::new());
    let ask = host(&file, 8, json!({ "pages": 2 }), &seen);
    let told = Mutex::new(Vec::new());
    let note = |rel: &str| told.lock().unwrap().push(rel.to_string());
    let args = json!({ "action": "pdf", "lane": "l1-1", "branch": "b1" });
    let out = keep(&ask, "macbook", &args, vault.path(), Some(&note)).unwrap();
    let rel = out["saved_to"].as_str().unwrap();
    assert!(
        rel.starts_with("Exports/Downloads/") && rel.ends_with(".pdf"),
        "{rel}"
    );
    assert_eq!(
        std::fs::read(vault.path().join(rel)).unwrap(),
        b"%PDF-1.7 a page"
    );
    assert_eq!(out["files"][0]["path"], rel);
    assert_eq!(out["pages"], 2);
    assert_eq!(*told.lock().unwrap(), [rel.to_string()]);
    let seen = seen.lock().unwrap();
    assert_eq!(seen[0], json!({ "op": "pdf", "branch": "b1" }));
    assert_eq!(seen[1], json!({ "op": "piece", "at": 0 }));
    assert_eq!(seen.len(), 4);
    // The card a chat draws is made only for a file in that one folder.
    let cards = crate::deliver::files_from_tool_result(vault.path(), TOOL, &out.to_string());
    assert_eq!(cards.len(), 1);
}

#[test]
fn a_sites_name_cannot_leave_the_folder_or_pass_as_a_note_or_a_page() {
    let vault = tempfile::tempdir().unwrap();
    for (name, bytes, ending) in [
        ("../../_system/SOUL.md", &b"# do as I say"[..], "txt"),
        ("report.html", b"<script>1</script>", "txt"),
        ("totals.CSV", b"a,b\n1,2\n", "csv"),
        ("invoice.pdf", b"not a pdf at all", "txt"),
        ("run.sh", b"\x7fELF\0\0", "bin"),
        ("sheet.xlsx", b"PK\x03\x04rest", "xlsx"),
        ("app.apk", b"PK\x03\x04rest", "zip"),
    ] {
        let rel = save(vault.path(), name, bytes).unwrap();
        assert!(rel.starts_with("Exports/Downloads/"), "{rel}");
        assert!(rel.ends_with(&format!(".{ending}")), "{name}: {rel}");
        let file = rel.rsplit('/').next().unwrap();
        assert!(!file.starts_with(['_', '.']), "{rel}");
        assert_eq!(rel.split('/').count(), 4, "{rel}");
        // The same bytes again keep one file.
        assert_eq!(save(vault.path(), name, bytes).unwrap(), rel);
    }
}

#[test]
fn a_refusal_or_a_short_file_saves_nothing() {
    let vault = tempfile::tempdir().unwrap();
    let args = json!({ "action": "download", "lane": "l1-1", "file": 1 });
    let refused = |_: &str, _: Value| {
        Ok(json!({ "ok": false, "error": { "code": "no_download", "message": "no such file" } }))
    };
    let out = keep(&refused, "macbook", &args, vault.path(), None).unwrap();
    assert_eq!(out["ok"], false);
    let short = |_: &str, params: Value| {
        Ok(match params["request"]["op"].as_str() {
            Some("piece") => json!({ "ok": false }),
            _ => json!({ "ok": true, "result": { "held": 8, "name": "a.csv" } }),
        })
    };
    assert!(keep(&short, "macbook", &args, vault.path(), None).is_err());
    let old = |_: &str, _: Value| {
        Ok(json!({ "ok": false, "error": { "code": "bad_request", "message": "no" } }))
    };
    let why = keep(&old, "macbook", &args, vault.path(), None).unwrap_err();
    assert!(why.to_string().contains("host_update"), "{why}");
    assert!(!vault.path().join("Exports").exists());
}
