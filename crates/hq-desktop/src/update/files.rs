//! The file side of an update: the staged app beside the live one, the `hq` copies this Mac runs,
//! the swap and the note the next start reads. Every step that can fail leaves the live files as
//! they were, or puts them back.
//!
//! Layout, beside the live bundle (one volume, so every move is a rename):
//! `AgentHQ.app.download.noindex` while unpacking, `AgentHQ.app.new.noindex` once staged (Spotlight
//! skips a folder named `.noindex`, so a second copy never shows in search),
//! `AgentHQ.app.new.json` the receipt (outside the bundle, so its signature is untouched) and
//! `AgentHQ.app.old.noindex` the copy the swap replaced, deleted at the next good start.

use super::channel::{Arch, Description};
use serde::{Deserialize, Serialize};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The launchd job of the helper host.
pub(crate) const HOST_LABEL: &str = "com.hq.host";

/// The bundle's name inside the app tarball.
pub const PACKED_APP: &str = "AgentHQ.app";
/// Where the app's own program sits inside the bundle.
pub const APP_EXE: &str = "Contents/MacOS/hq-desktop";
/// The `hq` copies `scripts/install-hq.sh` keeps on a Mac, relative to the home folder, with the
/// launchd label that runs each (if any). `/usr/local/bin/hq` is not here: on a developer Mac it
/// is a link to `~/bin/hq`, and otherwise it belongs to root.
pub const HQ_COPIES: &[(&str, Option<&str>)] = &[
    ("bin/hq", Some("com.agent-hq.hq-all")),
    ("bin/hq-bridge", Some("com.agent-hq.bridge")),
    (".local/bin/hq", Some(HOST_LABEL)),
];

/// Runs a program and returns its standard output, or why it failed. Faked in tests.
pub trait Runner: Send + Sync {
    fn run(&self, program: &Path, args: &[OsString]) -> Result<String, String>;
}

pub struct System;

impl Runner for System {
    fn run(&self, program: &Path, args: &[OsString]) -> Result<String, String> {
        let out = std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(|e| format!("{}: {e}", program.display()))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).into_owned())
        } else {
            Err(format!(
                "{} exited with {}: {}",
                program.display(),
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            ))
        }
    }
}

pub fn os(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

/// `<bundle><suffix>.noindex` (or `.json` for the receipt) beside the live bundle.
pub fn beside(bundle: &Path, suffix: &str) -> PathBuf {
    let mut name = bundle.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    if !suffix.ends_with(".json") {
        name.push(".noindex");
    }
    bundle.with_file_name(name)
}

/// The live bundle of the running app: `<x>.app` from `<x>.app/Contents/MacOS/<exe>`, and only
/// when it sits in an Applications folder. A build run from `target/` never updates itself.
pub fn installed_bundle(exe: &Path) -> Option<PathBuf> {
    let bundle = exe.parent()?.parent()?.parent()?;
    if bundle.extension()? != "app" {
        return None;
    }
    let parent = bundle.parent()?;
    (parent.file_name()? == "Applications").then(|| bundle.to_path_buf())
}

/// What a staged update is, written once both downloads are checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub version: String,
    pub seq: u64,
    pub git_sha: String,
    /// The checked `hq` program, in the app's own folder.
    pub hq: PathBuf,
}

/// Reads the receipt, and only when the staged bundle and `hq` it names are both there.
pub fn staged(bundle: &Path) -> Option<Receipt> {
    let text = std::fs::read(beside(bundle, ".new.json")).ok()?;
    let r: Receipt = serde_json::from_slice(&text).ok()?;
    let ok = beside(bundle, ".new").join(APP_EXE).is_file() && r.hq.is_file();
    ok.then_some(r)
}

pub(super) fn check_staged(bundle: &Path, receipt: &Receipt, arch: Arch) -> Result<(), String> {
    arch.check(&receipt.hq)?;
    arch.check(&beside(bundle, ".new").join(APP_EXE))
}

pub(super) fn prune_update_dirs(root: &Path, keep: Option<&Path>) {
    if !std::fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if Some(path.as_path()) != keep && entry.file_type().is_ok_and(|ty| ty.is_dir()) {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

pub fn sha256_file(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(hex::encode(h.finalize()))
}

/// Checks a downloaded file against the description's hash.
pub fn check_hash(path: &Path, want: &str, what: &str) -> Result<(), String> {
    let got = sha256_file(path)?;
    if got == want {
        Ok(())
    } else {
        Err(format!(
            "the {what} download is damaged (checksum mismatch)"
        ))
    }
}

/// Unpacks the checked `hq` tarball into `work/hq` and makes sure it runs as the release it
/// claims to be.
pub fn stage_hq(
    run: &dyn Runner,
    tarball: &Path,
    work: &Path,
    d: &Description,
    arch: Arch,
) -> Result<PathBuf, String> {
    let hq = work.join("hq");
    let _ = std::fs::remove_file(&hq);
    hq_update::archive::extract_single_file(tarball, "hq", &hq, 512 * 1024 * 1024)
        .map_err(|e| e.to_string())?;
    arch.check(&hq)?;
    let out = run.run(&hq, &os(&["--version"]))?;
    let short = d.git_sha.get(..7).unwrap_or(&d.git_sha);
    if !out.contains(&d.version) || !out.contains(short) {
        return Err(format!(
            "the downloaded hq does not run as {} (it says {})",
            d.version,
            out.trim()
        ));
    }
    Ok(hq)
}

/// Unpacks the checked app tarball beside the live bundle and moves it to the staged name, then
/// writes the receipt. Nothing live is touched.
pub fn stage_app(
    run: &dyn Runner,
    tarball: &Path,
    bundle: &Path,
    receipt: &Receipt,
    arch: Arch,
) -> Result<(), String> {
    let work = beside(bundle, ".download");
    let staged_dir = beside(bundle, ".new");
    let receipt_path = beside(bundle, ".new.json");
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| format!("{}: {e}", work.display()))?;
    let result = (|| {
        let mut args = os(&["-xzf"]);
        args.push(tarball.into());
        args.extend(os(&["-C"]));
        args.push(work.clone().into());
        run.run(Path::new("tar"), &args)?;
        let app = work.join(PACKED_APP);
        if !app.join(APP_EXE).is_file() {
            return Err(format!("the app download holds no {PACKED_APP}"));
        }
        arch.check(&app.join(APP_EXE))?;
        // A copy fetched by this app carries no quarantine flag, but one moved in by hand may.
        if cfg!(target_os = "macos") {
            let mut x = os(&["-dr", "com.apple.quarantine"]);
            x.push(app.clone().into());
            let _ = run.run(Path::new("/usr/bin/xattr"), &x);
            let mut v = os(&["--verify", "--deep", "--strict"]);
            v.push(app.clone().into());
            run.run(Path::new("/usr/bin/codesign"), &v)
                .map_err(|e| format!("the app download's signature does not check out: {e}"))?;
        }
        let _ = std::fs::remove_file(&receipt_path);
        let _ = std::fs::remove_dir_all(&staged_dir);
        std::fs::rename(&app, &staged_dir).map_err(|e| format!("{}: {e}", staged_dir.display()))?;
        let body = serde_json::to_vec_pretty(receipt).map_err(|e| e.to_string())?;
        std::fs::write(&receipt_path, body).map_err(|e| e.to_string())
    })();
    let _ = std::fs::remove_dir_all(&work);
    result
}

/// One `hq` copy that was replaced.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Installed {
    pub path: PathBuf,
    pub label: Option<String>,
}

/// The copies to replace: each of [`HQ_COPIES`] that is a plain file this user owns, plus the
/// program the app was told to use when that is one too. Links and anything root owns are left.
pub fn hq_targets(home: &Path, configured: Option<&Path>) -> Vec<(PathBuf, Option<String>)> {
    let mut out: Vec<(PathBuf, Option<String>)> = Vec::new();
    let mut add = |path: PathBuf, label: Option<String>| {
        if !mine_plain_file(&path) {
            return;
        }
        let real = std::fs::canonicalize(&path).unwrap_or(path.clone());
        if !out
            .iter()
            .any(|(p, _)| std::fs::canonicalize(p).unwrap_or(p.clone()) == real)
        {
            out.push((path, label));
        }
    };
    for (rel, label) in HQ_COPIES {
        add(home.join(rel), label.map(String::from));
    }
    if let Some(p) = configured {
        add(p.to_path_buf(), None);
    }
    out
}

#[cfg(unix)]
fn mine_plain_file(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(m) = std::fs::symlink_metadata(path) else {
        return false;
    };
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    m.file_type().is_file() && m.uid() == me
}

#[cfg(not(unix))]
fn mine_plain_file(_: &Path) -> bool {
    false
}

/// Replaces each target with the staged `hq`: a copy beside it, signed with this Mac's HQ identity
/// (so folder approvals hold), then one rename over the old file, which is kept as
/// `<file>.previous`. A target that fails keeps its old file and is reported; the others go on.
pub fn install_hq(
    run: &dyn Runner,
    staged_hq: &Path,
    targets: &[(PathBuf, Option<String>)],
) -> (Vec<Installed>, Vec<String>) {
    let mut done = Vec::new();
    let mut failed = Vec::new();
    for (target, label) in targets {
        match install_one(run, staged_hq, target) {
            Ok(()) => done.push(Installed {
                path: target.clone(),
                label: label.clone(),
            }),
            Err(e) => failed.push(format!("{}: {e}", target.display())),
        }
    }
    (done, failed)
}

fn install_one(run: &dyn Runner, staged_hq: &Path, target: &Path) -> Result<(), String> {
    let mut tmp = target.as_os_str().to_os_string();
    tmp.push(".hq-update-tmp");
    let tmp = PathBuf::from(tmp);
    let mut prev = target.as_os_str().to_os_string();
    prev.push(".previous");
    let _ = std::fs::remove_file(&tmp);
    std::fs::copy(staged_hq, &tmp).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
    }
    if cfg!(target_os = "macos") {
        // Best effort: without the identity the copy keeps the release's own signature, and macOS
        // asks once more for folders it was allowed before.
        let mut a = os(&["host", "sign"]);
        a.push(tmp.clone().into());
        if let Err(e) = run.run(&tmp, &a) {
            tracing::warn!("update: could not sign {} as HQ: {e}", target.display());
        }
    }
    let _ = std::fs::copy(target, PathBuf::from(&prev));
    std::fs::rename(&tmp, target).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

/// Restarts the launchd jobs whose program was replaced and that are loaded, the way
/// `install-hq.sh` does. Returns the labels restarted.
pub fn restart_services(run: &dyn Runner, uid: u32, installed: &[Installed]) -> Vec<String> {
    let launchctl = Path::new("/bin/launchctl");
    let mut out = Vec::new();
    for label in installed.iter().filter_map(|i| i.label.as_deref()) {
        let target = format!("gui/{uid}/{label}");
        if run.run(launchctl, &os(&["print", &target])).is_err() {
            continue;
        }
        match run.run(launchctl, &os(&["kickstart", "-k", &target])) {
            Ok(_) => out.push(label.to_string()),
            Err(e) => tracing::warn!("update: could not restart {label}: {e}"),
        }
    }
    out
}

/// Puts the staged bundle in place of the live one. The live one is moved aside first and put
/// back if the second rename fails, so there is always an app at the live path.
pub fn swap(bundle: &Path) -> Result<(), String> {
    let staged = beside(bundle, ".new");
    let old = beside(bundle, ".old");
    if !staged.join(APP_EXE).is_file() {
        return Err("no update is staged".into());
    }
    let _ = std::fs::remove_dir_all(&old);
    std::fs::rename(bundle, &old)
        .map_err(|e| format!("cannot move {} aside: {e}", bundle.display()))?;
    if let Err(e) = std::fs::rename(&staged, bundle) {
        if let Err(back) = std::fs::rename(&old, bundle) {
            tracing::error!("update: cannot put the previous app back: {back}");
        }
        return Err(format!("cannot put the new app in place: {e}"));
    }
    let _ = std::fs::remove_file(beside(bundle, ".new.json"));
    Ok(())
}

/// What the next start is told: which build it came from and to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Updated {
    pub from: String,
    pub to: String,
    /// What the tap changed, one plain line each (`hq replaced at ~/bin/hq`, `restarted ...`).
    #[serde(default)]
    pub changed: Vec<String>,
    /// What it could not change.
    #[serde(default)]
    pub failed: Vec<String>,
}

pub fn marker(desktop_dir: &Path) -> PathBuf {
    desktop_dir.join("updated.json")
}

pub fn write_marker(desktop_dir: &Path, updated: &Updated) {
    if let Ok(body) = serde_json::to_vec(updated) {
        let _ = std::fs::write(marker(desktop_dir), body);
    }
}

/// At start: takes the note an update left (once), and clears what the update no longer needs:
/// the replaced bundle and the downloads. A start with no note clears nothing.
pub fn after_start(desktop_dir: &Path, bundle: Option<&Path>) -> Option<Updated> {
    let path = marker(desktop_dir);
    let note: Updated = serde_json::from_slice(&std::fs::read(&path).ok()?).ok()?;
    let _ = std::fs::remove_file(&path);
    if let Some(bundle) = bundle {
        let _ = std::fs::remove_dir_all(beside(bundle, ".old"));
    }
    let _ = std::fs::remove_dir_all(desktop_dir.join("update"));
    Some(note)
}

/// Opens the app again once this process has exited. A small `sh` waits for this process id to be
/// gone, then `open`s the bundle; it is in its own process group so quitting does not take it too.
#[cfg(unix)]
pub fn relaunch(bundle: &Path) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(r#"while kill -0 "$0" 2>/dev/null; do sleep 0.1; done; exec /usr/bin/open "$1""#)
        .arg(std::process::id().to_string())
        .arg(bundle)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("cannot reopen the app: {e}"))
}

#[cfg(not(unix))]
pub fn relaunch(_: &Path) -> Result<(), String> {
    Err("not supported here".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::arch::{TEST_ARCH, thin_header};
    use std::sync::Mutex;

    #[derive(Default)]
    pub struct Fake {
        pub calls: Mutex<Vec<String>>,
        pub fail: Vec<&'static str>,
    }

    impl Runner for Fake {
        fn run(&self, program: &Path, args: &[OsString]) -> Result<String, String> {
            let line = std::iter::once(program.as_os_str().to_string_lossy().into_owned())
                .chain(args.iter().map(|a| a.to_string_lossy().into_owned()))
                .collect::<Vec<_>>()
                .join(" ");
            self.calls.lock().unwrap().push(line.clone());
            if self.fail.iter().any(|f| line.contains(f)) {
                return Err("no".into());
            }
            if program == Path::new("tar") {
                return System.run(program, args);
            }
            Ok(String::new())
        }
    }

    fn bundle_in(dir: &Path) -> PathBuf {
        let b = dir.join("Applications").join("AgentHQ.app");
        std::fs::create_dir_all(b.join("Contents/MacOS")).unwrap();
        std::fs::write(b.join(APP_EXE), "old").unwrap();
        b
    }

    #[test]
    fn only_a_bundle_in_applications_updates() {
        assert_eq!(
            installed_bundle(Path::new(
                "/Applications/AgentHQ.app/Contents/MacOS/hq-desktop"
            )),
            Some(PathBuf::from("/Applications/AgentHQ.app"))
        );
        assert!(
            installed_bundle(Path::new(
                "/home/example/Applications/AgentHQ.app/Contents/MacOS/hq-desktop"
            ))
            .is_some()
        );
        assert!(
            installed_bundle(Path::new(
                "/src/target/release/bundle/macos/AgentHQ.app/Contents/MacOS/hq-desktop"
            ))
            .is_none()
        );
        assert!(installed_bundle(Path::new("/src/target/debug/hq-desktop")).is_none());
        assert_eq!(
            beside(Path::new("/Applications/AgentHQ.app"), ".new"),
            PathBuf::from("/Applications/AgentHQ.app.new.noindex")
        );
        assert_eq!(
            beside(Path::new("/Applications/AgentHQ.app"), ".new.json"),
            PathBuf::from("/Applications/AgentHQ.app.new.json")
        );
    }

    fn app_tarball(dir: &Path, with_exe: bool) -> PathBuf {
        let src = dir.join("src");
        let app = src.join(PACKED_APP);
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        if with_exe {
            std::fs::write(app.join(APP_EXE), thin_header(TEST_ARCH)).unwrap();
        }
        let tar = dir.join("app.tar.gz");
        System
            .run(
                Path::new("tar"),
                &[
                    "-czf".into(),
                    tar.clone().into(),
                    "-C".into(),
                    src.into(),
                    PACKED_APP.into(),
                ],
            )
            .unwrap();
        tar
    }

    #[test]
    fn stage_then_swap_then_start_again() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = bundle_in(dir.path());
        let hq = dir.path().join("hq");
        std::fs::write(&hq, "hq").unwrap();
        let receipt = Receipt {
            version: "0.9.1-main.5".into(),
            seq: 9,
            git_sha: "a".repeat(40),
            hq: hq.clone(),
        };
        let tar = app_tarball(dir.path(), true);
        stage_app(&Fake::default(), &tar, &bundle, &receipt, TEST_ARCH).unwrap();
        assert_eq!(staged(&bundle), Some(receipt));
        assert!(!beside(&bundle, ".download").exists());
        // Still the old app until the swap.
        assert_eq!(
            std::fs::read_to_string(bundle.join(APP_EXE)).unwrap(),
            "old"
        );
        swap(&bundle).unwrap();
        assert_eq!(
            std::fs::read(bundle.join(APP_EXE)).unwrap(),
            thin_header(TEST_ARCH)
        );
        assert!(beside(&bundle, ".old").join(APP_EXE).is_file());
        assert!(staged(&bundle).is_none());
        let desktop = dir.path().join("desktop");
        std::fs::create_dir_all(desktop.join("update")).unwrap();
        let note = Updated {
            from: "main.4".into(),
            to: "main.5".into(),
            changed: vec!["hq replaced at ~/bin/hq".into()],
            failed: vec![],
        };
        write_marker(&desktop, &note);
        assert_eq!(after_start(&desktop, Some(&bundle)), Some(note));
        assert!(!beside(&bundle, ".old").exists());
        assert!(!desktop.join("update").exists());
        assert_eq!(after_start(&desktop, Some(&bundle)), None, "told once");
    }

    #[test]
    fn a_tarball_without_the_app_stages_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = bundle_in(dir.path());
        let tar = app_tarball(dir.path(), false);
        let receipt = Receipt {
            version: "v".into(),
            seq: 1,
            git_sha: "a".into(),
            hq: dir.path().join("hq"),
        };
        assert!(stage_app(&Fake::default(), &tar, &bundle, &receipt, TEST_ARCH).is_err());
        assert!(!beside(&bundle, ".new").exists());
        assert!(!beside(&bundle, ".download").exists());
        assert!(swap(&bundle).is_err());
        assert_eq!(
            std::fs::read_to_string(bundle.join(APP_EXE)).unwrap(),
            "old"
        );
    }

    #[cfg(unix)]
    #[test]
    fn hq_copies_are_replaced_and_kept_and_links_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        std::fs::create_dir_all(home.join("bin")).unwrap();
        std::fs::create_dir_all(home.join(".local/bin")).unwrap();
        std::fs::write(home.join("bin/hq"), "old cli").unwrap();
        std::fs::write(home.join(".local/bin/hq"), "old host").unwrap();
        // A link (as /usr/local/bin/hq is on a developer Mac) is never written through.
        std::os::unix::fs::symlink(home.join("bin/hq"), home.join("bin/hq-bridge")).unwrap();
        let elsewhere = home.join("hq-link");
        std::os::unix::fs::symlink(home.join("bin/hq"), &elsewhere).unwrap();
        let targets = hq_targets(home, Some(&elsewhere));
        assert_eq!(
            targets.iter().map(|(p, _)| p.clone()).collect::<Vec<_>>(),
            vec![home.join("bin/hq"), home.join(".local/bin/hq")]
        );
        let staged = home.join("staged-hq");
        std::fs::write(&staged, "new").unwrap();
        let (done, failed) = install_hq(&Fake::default(), &staged, &targets);
        assert!(failed.is_empty(), "{failed:?}");
        assert_eq!(done.len(), 2);
        assert_eq!(std::fs::read_to_string(home.join("bin/hq")).unwrap(), "new");
        assert_eq!(
            std::fs::read_to_string(home.join("bin/hq.previous")).unwrap(),
            "old cli"
        );
        assert_eq!(
            std::fs::read_to_string(home.join(".local/bin/hq.previous")).unwrap(),
            "old host"
        );
        assert!(!home.join("bin/hq.hq-update-tmp").exists());

        let run = Fake {
            fail: vec!["print gui/501/com.hq.host"],
            ..Default::default()
        };
        let restarted = restart_services(&run, 501, &done);
        assert_eq!(restarted, vec!["com.agent-hq.hq-all".to_string()]);
        let calls = run.calls.lock().unwrap();
        assert!(
            calls
                .iter()
                .any(|c| c == "/bin/launchctl kickstart -k gui/501/com.agent-hq.hq-all")
        );
        assert!(
            !calls
                .iter()
                .any(|c| c.contains("kickstart -k gui/501/com.hq.host"))
        );
    }

    #[test]
    fn a_damaged_download_is_named() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("x");
        std::fs::write(&f, "abc").unwrap();
        let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(check_hash(&f, good, "app").is_ok());
        assert!(
            check_hash(&f, &"0".repeat(64), "app")
                .unwrap_err()
                .contains("damaged")
        );
    }
}
