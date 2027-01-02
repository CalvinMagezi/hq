//! Two real hosts on this machine, each with a folder standing in for the owner's own.

use super::*;
use crate::agent_host::test_computer::Computer;

struct Pair {
    from: Computer,
    to: Computer,
}

impl Pair {
    fn new() -> Self {
        Self {
            from: Computer::start(),
            to: Computer::start(),
        }
    }

    fn at(computer: &Computer, name: &str) -> String {
        let root = computer.path().canonicalize().unwrap();
        root.join(name).to_string_lossy().into_owned()
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let file = std::path::PathBuf::from(Self::at(&self.from, name));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes).unwrap();
    }

    fn arrived(&self, name: &str) -> std::path::PathBuf {
        Self::at(&self.to, name).into()
    }

    fn send(&self, path: &str, to_path: &str) -> Result<Value> {
        let args = json!({
            "action": "send", "host": "desk", "path": Self::at(&self.from, path),
            "to_host": "tablet", "to_path": Self::at(&self.to, to_path),
        });
        send(&self.from.host(), &self.to.host(), &args, false)
    }
}

#[test]
fn a_folder_arrives_whole_without_its_secrets_and_build_folders() {
    let p = Pair::new();
    let large: Vec<u8> = (0..700_001u32)
        .map(|i| (i.wrapping_mul(7919) % 251) as u8)
        .collect();
    p.write("field/notes.md", b"walked the east side");
    p.write("field/photos/a b.bin", &large);
    p.write("field/-dash.txt", b"fine");
    p.write("field/.env", b"SECRET=1");
    p.write("field/id_rsa", b"key");
    p.write("field/node_modules/x/index.js", b"x");
    p.write("field/.git/config", b"[remote]");

    let out = p.send("field", "got/field").unwrap();
    assert_eq!(out["files"], 3, "{out}");
    assert_eq!(out["private_files_left_behind"], 2, "{out}");
    for (name, bytes) in [
        ("got/field/notes.md", &b"walked the east side"[..]),
        ("got/field/photos/a b.bin", &large),
        ("got/field/-dash.txt", b"fine"),
    ] {
        assert_eq!(std::fs::read(p.arrived(name)).unwrap(), bytes, "{name}");
    }
    for gone in [
        "got/field/.env",
        "got/field/id_rsa",
        "got/field/node_modules",
        "got/field/.git",
    ] {
        assert!(!p.arrived(gone).exists(), "{gone}");
    }

    // The folder is there now, so a second send goes inside it and touches nothing there.
    let again = p.send("field", "got/field").unwrap();
    assert_eq!(again["to_path"], json!(Pair::at(&p.to, "got/field/field")));
}

#[test]
fn a_folder_goes_inside_an_existing_one_and_is_never_merged() {
    let p = Pair::new();
    p.write("field/one.txt", b"1");
    std::fs::create_dir_all(p.arrived("inbox")).unwrap();
    std::fs::write(p.arrived("inbox/keep.txt"), "mine").unwrap();

    p.send("field", "inbox").unwrap();
    assert_eq!(
        std::fs::read(p.arrived("inbox/field/one.txt")).unwrap(),
        b"1"
    );
    assert_eq!(std::fs::read(p.arrived("inbox/keep.txt")).unwrap(), b"mine");

    p.write("field/two.txt", b"2");
    let why = format!("{:#}", p.send("field", "inbox").unwrap_err());
    assert!(why.contains("never merges"), "{why}");
    assert!(!p.arrived("inbox/field/two.txt").exists());
}

#[test]
fn one_file_is_sent_and_replaced_only_when_asked() {
    let p = Pair::new();
    p.write("report.txt", b"new");
    let out = p.send("report.txt", "a/b/report.txt").unwrap();
    assert_eq!(out["replaced"], false);
    assert_eq!(std::fs::read(p.arrived("a/b/report.txt")).unwrap(), b"new");
    let why = format!("{:#}", p.send("report.txt", "a/b/report.txt").unwrap_err());
    assert!(why.contains("is there already"), "{why}");
}

#[test]
fn a_private_source_is_refused() {
    let p = Pair::new();
    p.write("keys/id_rsa", b"key");
    let why = format!("{:#}", p.send("keys/id_rsa", "got").unwrap_err());
    assert!(why.contains("not brought"), "{why}");
    assert!(!p.arrived("got").exists());
}
