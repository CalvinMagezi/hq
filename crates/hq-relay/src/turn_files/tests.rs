use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

const BIG: u64 = 10_000_000;

fn write(vault: &Path, rel: &str, text: &str) {
    let path = vault.join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A vault with an ordinary note, three private ones and an empty export month.
fn vault() -> tempfile::TempDir {
    let vault = tempfile::tempdir().unwrap();
    let v = vault.path();
    write(v, "Notes/plan.md", "# Plan\nbudget\n");
    write(v, "Notebooks/People/bob/diary.md", "# Diary\n");
    write(
        v,
        "Notes/secret.md",
        "---\nvisibility: private\n---\n# Secret\n",
    );
    write(
        v,
        "Notes/shared-with-bob.md",
        "---\npeople:\n  - Bob\n---\n# Bob\n",
    );
    vault
}

fn made(turn: &TurnFiles, tool: &str, id: &str, args: Value, files: Value) {
    turn.observe(&SessionEvent::ToolStart {
        tool_name: tool.into(),
        tool_call_id: id.into(),
        arguments: args,
    });
    turn.observe(&SessionEvent::ToolEnd {
        tool_name: tool.into(),
        tool_call_id: id.into(),
        result: json!({ "files": files }).to_string(),
    });
}

fn export(vault: &Path, name: &str) -> String {
    let rel = format!("Exports/2026-12/{name}");
    write(vault, &rel, "bytes");
    rel
}

fn sent_names(s: &Settled) -> Vec<&str> {
    s.send.iter().map(|f| f.rel.as_str()).collect()
}

#[test]
fn a_clean_turns_export_from_an_ordinary_note_is_sent() {
    let vault = vault();
    let turn = TurnFiles::start(vault.path());
    let rel = export(vault.path(), "plan.xlsx");
    made(
        &turn,
        "office_export",
        "1",
        json!({"path": "Notes/plan.md", "format": "xlsx"}),
        json!([{"path": rel, "note": "Notes/plan.md"}]),
    );
    let settled = turn.settle(BIG);
    assert_eq!(sent_names(&settled), [rel.as_str()]);
    assert_eq!(settled.send[0].name, "plan.xlsx");
    assert_eq!(settled.send[0].path, vault.path().join(&rel));
    assert!(settled.held.is_empty());
}

#[test]
fn vault_export_is_judged_by_the_note_it_was_asked_for() {
    let vault = vault();
    let turn = TurnFiles::start(vault.path());
    let ok = export(vault.path(), "plan.pdf");
    made(
        &turn,
        "vault_export",
        "1",
        json!({"path": "Notes/plan", "format": "pdf"}),
        json!([{"path": ok}]),
    );
    let diary = export(vault.path(), "diary.pdf");
    made(
        &turn,
        "vault_export_pdf",
        "2",
        json!({"path": "Notebooks/People/bob/diary.md"}),
        json!([{"path": diary}]),
    );
    let settled = turn.settle(BIG);
    assert_eq!(sent_names(&settled), [ok.as_str()]);
    assert_eq!(settled.held, [(diary, Held::PrivateSource)]);
}

#[test]
fn a_private_source_is_held_however_it_is_marked() {
    for note in [
        "Notebooks/People/bob/diary.md",
        "Notes/secret.md",
        "Notes/shared-with-bob.md",
    ] {
        let vault = vault();
        let turn = TurnFiles::start(vault.path());
        let rel = export(vault.path(), "out.docx");
        made(
            &turn,
            "office_export",
            "1",
            json!({"path": note}),
            json!([{"path": rel, "note": note}]),
        );
        let settled = turn.settle(BIG);
        assert!(settled.send.is_empty(), "{note} was sent");
        assert_eq!(settled.held, [(rel, Held::PrivateSource)], "{note}");
    }
}

#[test]
fn a_turn_that_read_outside_text_sends_nothing() {
    let vault = vault();
    let turn = TurnFiles::start(vault.path());
    let rel = export(vault.path(), "plan.xlsx");
    made(
        &turn,
        "office_export",
        "1",
        json!({"path": "Notes/plan.md"}),
        json!([{"path": rel, "note": "Notes/plan.md"}]),
    );
    // The hook is the one the session calls the first time a read taints the turn.
    let reached = Arc::new(AtomicUsize::new(0));
    let next: TaintSink = {
        let reached = reached.clone();
        Arc::new(move |_| {
            reached.fetch_add(1, Ordering::SeqCst);
        })
    };
    turn.taint_hook(Some(next))("web_fetch");
    let settled = turn.settle(BIG);
    assert!(settled.send.is_empty());
    assert_eq!(settled.held, [(rel, Held::Tainted)]);
    assert_eq!(
        reached.load(Ordering::SeqCst),
        1,
        "the chat's own taint record still hears it"
    );
}

#[test]
fn a_file_with_no_known_source_note_is_held() {
    let vault = vault();
    let turn = TurnFiles::start(vault.path());
    let a = export(vault.path(), "script.pdf");
    made(
        &turn,
        "file_deliver",
        "1",
        json!({"path": "/tmp/x.pdf"}),
        json!([{"path": a}]),
    );
    let b = export(vault.path(), "md.pdf");
    made(
        &turn,
        "convert_from_markdown",
        "2",
        json!({"content": "x"}),
        json!([{"path": b}]),
    );
    let c = export(vault.path(), "lost.pdf");
    made(
        &turn,
        "office_export",
        "3",
        json!({"path": "Notes/missing.md"}),
        json!([{"path": c}]),
    );
    let d = export(vault.path(), "up.pdf");
    made(
        &turn,
        "vault_export",
        "4",
        json!({"path": "../../etc/passwd"}),
        json!([{"path": d}]),
    );
    let settled = turn.settle(BIG);
    assert!(settled.send.is_empty());
    assert_eq!(settled.held.len(), 4);
    assert!(
        settled
            .held
            .iter()
            .all(|(_, why)| *why == Held::UnknownSource)
    );
}

#[test]
fn only_a_trusted_tools_result_can_name_a_file() {
    let vault = vault();
    let turn = TurnFiles::start(vault.path());
    // A page that carries a `files` list, as an injected instruction might shape one.
    made(
        &turn,
        "web_fetch",
        "1",
        json!({"url": "https://example.com"}),
        json!([{"path": "Notes/secret.md"}, {"path": "Notebooks/People/bob/diary.md"}]),
    );
    made(
        &turn,
        "bash",
        "2",
        json!({}),
        json!([{"path": "Notes/plan.md"}]),
    );
    let settled = turn.settle(BIG);
    assert!(settled.send.is_empty());
    assert!(settled.held.is_empty(), "it was never a candidate");
}

#[test]
fn a_vault_file_outside_exports_is_never_sent_even_from_a_trusted_tool() {
    let vault = vault();
    write(vault.path(), "Notes/scan.pdf", "%PDF");
    let turn = TurnFiles::start(vault.path());
    made(
        &turn,
        "office_export",
        "1",
        json!({"path": "Notes/plan.md"}),
        json!([{"path": "Notes/scan.pdf", "note": "Notes/plan.md"}]),
    );
    let settled = turn.settle(BIG);
    assert!(settled.send.is_empty());
    assert_eq!(
        settled.held,
        [("Notes/scan.pdf".to_string(), Held::NotFresh)]
    );
}

#[test]
fn a_file_older_than_the_turn_is_held() {
    let vault = vault();
    let rel = export(vault.path(), "old.xlsx");
    let old = SystemTime::now() - Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(vault.path().join(&rel))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let turn = TurnFiles::start(vault.path());
    made(
        &turn,
        "office_export",
        "1",
        json!({"path": "Notes/plan.md"}),
        json!([{"path": rel, "note": "Notes/plan.md"}]),
    );
    let settled = turn.settle(BIG);
    assert!(settled.send.is_empty());
    assert_eq!(settled.held, [(rel, Held::NotFresh)]);
}

#[test]
fn size_and_count_are_capped_and_a_repeat_is_one_file() {
    let vault = vault();
    let turn = TurnFiles::start(vault.path());
    let big = export(vault.path(), "big.xlsx");
    write(vault.path(), &big, &"x".repeat(2000));
    made(
        &turn,
        "office_export",
        "0",
        json!({"path": "Notes/plan.md"}),
        json!([{"path": big, "note": "Notes/plan.md"}]),
    );
    for i in 0..(MAX_FILES_PER_TURN + 2) {
        let rel = export(vault.path(), &format!("f{i}.xlsx"));
        let entry = json!([{"path": rel, "note": "Notes/plan.md"}]);
        made(
            &turn,
            "office_export",
            &format!("a{i}"),
            json!({"path": "Notes/plan.md"}),
            entry.clone(),
        );
        if i == 0 {
            made(
                &turn,
                "office_export",
                "again",
                json!({"path": "Notes/plan.md"}),
                entry,
            );
        }
    }
    let settled = turn.settle(1000);
    assert_eq!(settled.send.len(), MAX_FILES_PER_TURN);
    assert!(settled.held.contains(&(big, Held::TooLarge)));
    assert_eq!(
        settled
            .held
            .iter()
            .filter(|(_, w)| *w == Held::TooMany)
            .count(),
        2
    );
}

#[test]
fn the_hooks_pass_every_event_and_taint_on_to_the_ones_they_wrap() {
    let vault = vault();
    let turn = TurnFiles::start(vault.path());
    let seen = Arc::new(AtomicUsize::new(0));
    let hook = {
        let seen = seen.clone();
        turn.event_hook(Some(Box::new(move |_| {
            seen.fetch_add(1, Ordering::SeqCst);
        })))
    };
    hook(SessionEvent::TurnEnd { turn: 1 });
    hook(SessionEvent::Error("x".into()));
    assert_eq!(seen.load(Ordering::SeqCst), 2);
    turn.taint_hook(None)("email");
    assert!(turn.lock().tainted);
}

fn recorder() -> (ChatSender, Arc<Mutex<Vec<String>>>) {
    let texts = Arc::new(Mutex::new(Vec::new()));
    let send: ChatSender = {
        let texts = texts.clone();
        Arc::new(move |t| texts.lock().unwrap().push(t))
    };
    (send, texts)
}

fn target() -> (FileTarget, Arc<Mutex<Vec<OutFile>>>) {
    let got = Arc::new(Mutex::new(Vec::new()));
    let send: FileSender = {
        let got = got.clone();
        Arc::new(move |files| got.lock().unwrap().extend(files))
    };
    (
        FileTarget {
            send,
            max_bytes: BIG,
        },
        got,
    )
}

#[test]
fn delivery_sends_the_files_and_names_what_it_held() {
    let vault = vault();
    let mut config = hq_core::config::HqConfig {
        vault_path: vault.path().to_path_buf(),
        ..Default::default()
    };
    config.relay.deliver_files = true;
    let (files, got) = target();
    let delivery = FileDelivery::for_turn(&config, Some(files)).unwrap();
    let ok = export(vault.path(), "plan.xlsx");
    made(
        &delivery.turn,
        "office_export",
        "1",
        json!({"path": "Notes/plan.md"}),
        json!([{"path": ok, "note": "Notes/plan.md"}]),
    );
    let diary = export(vault.path(), "diary.xlsx");
    made(
        &delivery.turn,
        "office_export",
        "2",
        json!({"path": "Notebooks/People/bob/diary.md"}),
        json!([{"path": diary, "note": "Notebooks/People/bob/diary.md"}]),
    );
    let (text, texts) = recorder();
    delivery.deliver(&text);
    let got = got.lock().unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(got[0].rel, ok);
    let texts = texts.lock().unwrap();
    assert_eq!(texts.len(), 1);
    assert!(
        texts[0].contains(&diary) && texts[0].contains("private note"),
        "{texts:?}"
    );
    assert!(
        !texts[0].contains("budget"),
        "no file content in the notice"
    );
}

#[test]
fn nothing_is_watched_or_sent_while_the_switch_is_off() {
    let mut config = hq_core::config::HqConfig::default();
    assert!(!config.relay.deliver_files);
    let (files, _) = target();
    assert!(FileDelivery::for_turn(&config, Some(files)).is_none());
    config.relay.deliver_files = true;
    assert!(
        FileDelivery::for_turn(&config, None).is_none(),
        "a surface with no way to send"
    );
}
