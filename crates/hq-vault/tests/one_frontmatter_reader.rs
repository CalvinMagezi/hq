//! Every crate reads a note's properties through `frontmatter::NoteYaml`, which bounds how deep a
//! block nests and how large it grows. A call to the reader underneath would skip those bounds.

use std::path::Path;

fn rust_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n != "target") {
                rust_files(&path, out);
            }
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

#[test]
fn only_the_bounded_reader_is_used() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut files = Vec::new();
    rust_files(crates, &mut files);
    assert!(files.len() > 100, "the crates were not found");
    let raw = ["engine::", "YAML"].concat();
    let users: Vec<_> = files
        .iter()
        .filter(|f| std::fs::read_to_string(f).unwrap().contains(&raw))
        .filter(|f| !f.ends_with("hq-vault/src/frontmatter.rs"))
        .collect();
    assert!(
        users.is_empty(),
        "use hq_vault::frontmatter::NoteYaml in {users:?}"
    );
}
