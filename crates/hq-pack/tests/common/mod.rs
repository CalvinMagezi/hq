#![allow(dead_code)]

use std::path::Path;

use hq_pack::{Pack, Problem, validate_text};

/// A manifest with the required keys, then `extra` (already indented as YAML).
pub fn manifest(extra: &str) -> String {
    format!("schema: 1\nname: test-pack\nversion: 1.0.0\n{extra}\n")
}

pub fn problems(extra: &str) -> Vec<Problem> {
    validate_text(&manifest(extra)).expect_err("the pack should be refused")
}

pub fn accepted(extra: &str) -> Pack {
    match validate_text(&manifest(extra)) {
        Ok(p) => p,
        Err(e) => panic!("the pack should be accepted: {e:?}"),
    }
}

/// A pack directory holding `pack.yaml` with `text`, mode 0644.
pub fn dir_with(text: &[u8]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    write_manifest(dir.path(), text);
    dir
}

pub fn write_manifest(dir: &Path, text: &[u8]) {
    let path = dir.join("pack.yaml");
    std::fs::write(&path, text).expect("write");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).expect("chmod");
    }
}

pub fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// A mode-0644 copy of a fixture in a temp dir, so the checks on modes do not depend on the
/// checkout's umask.
pub fn fixture_copy(name: &str) -> tempfile::TempDir {
    let text = std::fs::read(fixture(name).join("pack.yaml")).expect("fixture");
    dir_with(&text)
}
