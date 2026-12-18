use super::*;
use std::os::unix::fs::PermissionsExt;

fn plan(root: &Path) -> InstallPlan {
    InstallPlan {
        hq_exe: PathBuf::from("/opt/my hq/it's/hq"),
        hosts_dir: root.join("hosts"),
        hq_dir: root.join("hq"),
    }
}

fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn the_committed_extension_has_the_pinned_id() {
    assert_eq!(extension_id().unwrap(), "jddbookhelkaogbnogonmockhfhafpbn");
}

#[test]
fn install_pins_the_origin_and_keeps_files_private() {
    let dir = tempfile::tempdir().unwrap();
    let report = install(&plan(dir.path())).unwrap();
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(&report.manifest_path).unwrap()).unwrap();
    assert_eq!(manifest["name"], NATIVE_HOST_NAME);
    assert_eq!(
        manifest["allowed_origins"],
        json!(["chrome-extension://jddbookhelkaogbnogonmockhfhafpbn/"])
    );
    assert_eq!(
        manifest["path"],
        report.wrapper_path.to_string_lossy().as_ref()
    );
    assert_eq!(mode(&report.manifest_path), 0o600);
    assert_eq!(mode(&report.wrapper_path), 0o700);
    for (name, _) in EXTENSION_FILES {
        assert!(report.extension_dir.join(name).is_file(), "{name}");
    }
    let wrapper = std::fs::read_to_string(&report.wrapper_path).unwrap();
    assert!(
        wrapper.contains(r"exec '/opt/my hq/it'\''s/hq' chrome-bridge"),
        "{wrapper}"
    );
}

#[test]
fn install_twice_replaces_and_leaves_no_temp_files() {
    let dir = tempfile::tempdir().unwrap();
    install(&plan(dir.path())).unwrap();
    let again = install(&plan(dir.path())).unwrap();
    let leftovers = std::fs::read_dir(again.manifest_path.parent().unwrap())
        .unwrap()
        .filter(|e| {
            e.as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".tmp")
        })
        .count();
    assert_eq!(leftovers, 0);
}

#[test]
fn a_relative_hq_path_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = plan(dir.path());
    p.hq_exe = PathBuf::from("hq");
    assert!(install(&p).is_err());
}

#[test]
fn refresh_skips_a_machine_that_never_installed() {
    let dir = tempfile::tempdir().unwrap();
    assert!(!refresh_extension(dir.path()).unwrap());
    assert!(!dir.path().join("chrome-extension").exists());
}

#[test]
fn refresh_rewrites_only_stale_files_and_then_settles() {
    let dir = tempfile::tempdir().unwrap();
    let report = install(&plan(dir.path())).unwrap();
    assert!(!refresh_extension(&dir.path().join("hq")).unwrap());
    std::fs::write(report.extension_dir.join("background.js"), "old").unwrap();
    assert!(refresh_extension(&dir.path().join("hq")).unwrap());
    let body = std::fs::read_to_string(report.extension_dir.join("background.js")).unwrap();
    assert_eq!(body, EXTENSION_FILES[1].1);
    assert!(!refresh_extension(&dir.path().join("hq")).unwrap());
}

#[test]
fn the_embedded_version_is_a_chrome_version() {
    let v = embedded_version();
    let parts: Vec<_> = v.split('.').collect();
    assert!((1..=4).contains(&parts.len()) && parts.iter().all(|p| p.parse::<u16>().is_ok()));
}
