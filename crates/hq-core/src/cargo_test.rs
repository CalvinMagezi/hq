//! Telling a cargo test binary from an installed one, by where cargo put it.
//!
//! Tests must never reach the machine's real agent host or sign with its real key, and these
//! checks are what stop them. Up to Cargo 1.99 a test binary sat in `target/<profile>/deps/`;
//! from 1.100 it sits in `target/<profile>/build/<package>/<hash>/out/`. The `hq` binary a test
//! runs as a subprocess is in `target/<profile>/`, so neither rule matches it.

use std::path::Path;

/// The folder the test binaries of one build share, when `exe` is one of them: `deps` in the old
/// layout, `build` in the new one. `None` for any other program.
pub fn shared_dir(exe: &Path) -> Option<&Path> {
    let dir = exe.parent()?;
    let named = |d: &Path, name: &str| d.file_name().is_some_and(|n| n == name);
    if named(dir, "deps") {
        return Some(dir);
    }
    let build = dir.ancestors().nth(3)?;
    (named(dir, "out") && named(build, "build")).then_some(build)
}

/// Whether the running process is a cargo test binary.
pub fn is_current_process() -> bool {
    std::env::current_exe().is_ok_and(|exe| shared_dir(&exe).is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_binary_is_known_in_both_cargo_layouts() {
        for (exe, shared) in [
            ("/w/target/debug/deps/hq_db-1a2b", "/w/target/debug/deps"),
            (
                "/w/target/debug/build/hq-db/1a2b/out/hq_db-1a2b",
                "/w/target/debug/build",
            ),
        ] {
            assert_eq!(shared_dir(Path::new(exe)), Some(Path::new(shared)), "{exe}");
        }
    }

    #[test]
    fn an_installed_or_subprocess_binary_is_not_a_test() {
        for exe in [
            "/w/target/debug/hq",
            "/usr/local/bin/hq",
            "/home/me/.local/bin/hq",
            "/w/out/hq",
            // A build script's output folder in the old layout.
            "/w/target/debug/build/hq-db-1a2b/out/gen",
        ] {
            assert_eq!(shared_dir(Path::new(exe)), None, "{exe}");
        }
    }

    #[test]
    fn this_very_process_is_recognised() {
        assert!(is_current_process());
    }
}
