//! A request for the owner is answered in HQ's own apps and nowhere else: no code of a chat relay
//! records an answer, whatever a message or an old button says.

use std::path::Path;

const RECORDS_AN_ANSWER: &[&str] = &[
    "record_engagement",
    "record_action",
    "owner_approvals::approve",
    "owner_approvals::decide",
    "send_approved",
];

fn sources(folder: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn no_chat_relay_answers_a_request() {
    let mut files = Vec::new();
    sources(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    assert!(files.len() > 10, "the relay's sources are where they were");
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for word in RECORDS_AN_ANSWER {
            assert!(!text.contains(word), "{}: {word}", file.display());
        }
    }
}
