use super::arch::{TEST_ARCH, thin_header};
use super::channel::tests::{Signer, description};
use super::fetch::Fut;
use super::files::{APP_EXE, PACKED_APP, System, beside};
use super::*;
use std::collections::HashMap;
use std::ffi::OsString;

const BASE: &str = "https://example.com";

struct FakeNet {
    files: HashMap<String, Vec<u8>>,
    asked: Mutex<Vec<String>>,
}

impl Fetch for FakeNet {
    fn bytes<'a>(&'a self, url: &'a str, max: u64) -> Fut<'a, Vec<u8>> {
        Box::pin(async move {
            self.asked.lock().unwrap().push(url.to_string());
            let b = self
                .files
                .get(url)
                .cloned()
                .ok_or(format!("{url}: HTTP 404"))?;
            if b.len() as u64 > max {
                return Err("too large".into());
            }
            Ok(b)
        })
    }
    fn to_file<'a>(&'a self, url: &'a str, dest: &'a Path, max: u64) -> Fut<'a, ()> {
        Box::pin(async move {
            let b = self.bytes(url, max).await?;
            std::fs::write(dest, b).map_err(|e| e.to_string())
        })
    }
}

/// Runs `tar` for real, answers `hq --version` as the release, records the rest.
struct FakeRun {
    version: String,
    calls: Mutex<Vec<String>>,
}

impl Runner for FakeRun {
    fn run(&self, program: &Path, args: &[OsString]) -> Result<String, String> {
        let line = std::iter::once(program.display().to_string())
            .chain(args.iter().map(|a| a.to_string_lossy().into_owned()))
            .collect::<Vec<_>>()
            .join(" ");
        self.calls.lock().unwrap().push(line);
        if program == Path::new("tar") {
            return System.run(program, args);
        }
        if args.first().is_some_and(|a| a == "--version") {
            return Ok(self.version.clone());
        }
        Ok(String::new())
    }
}

fn tgz(dir: &Path, name: &str, src: &Path, item: &str) -> Vec<u8> {
    let out = dir.join(name);
    let status = std::process::Command::new("tar")
        .env("COPYFILE_DISABLE", "1")
        .arg("-czf")
        .arg(&out)
        .arg("-C")
        .arg(src)
        .arg(item)
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::read(out).unwrap()
}

struct World {
    _dir: tempfile::TempDir,
    root: PathBuf,
    bundle: PathBuf,
    home: PathBuf,
    desktop: PathBuf,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    let bundle = root.join("Applications").join(PACKED_APP);
    std::fs::create_dir_all(bundle.join("Contents/MacOS")).unwrap();
    std::fs::write(bundle.join(APP_EXE), "old app").unwrap();
    let home = root.join("home");
    std::fs::create_dir_all(home.join("bin")).unwrap();
    std::fs::write(home.join("bin/hq"), "old hq").unwrap();
    let desktop = home.join(".hq/desktop");
    std::fs::create_dir_all(&desktop).unwrap();
    World {
        _dir: dir,
        root,
        bundle,
        home,
        desktop,
    }
}

/// A fake release N signed by `signer`, with a real app tarball and hq tarball.
fn release(w: &World, signer: &Signer, n: u64, seq: u64) -> (HashMap<String, Vec<u8>>, String) {
    release_with_binaries(w, signer, n, seq, TEST_ARCH, TEST_ARCH)
}

fn release_with_binaries(
    w: &World,
    signer: &Signer,
    n: u64,
    seq: u64,
    app_arch: Arch,
    hq_arch: Arch,
) -> (HashMap<String, Vec<u8>>, String) {
    let src = w.root.join(format!("src{n}"));
    std::fs::create_dir_all(src.join(PACKED_APP).join("Contents/MacOS")).unwrap();
    std::fs::write(src.join(PACKED_APP).join(APP_EXE), thin_header(app_arch)).unwrap();
    std::fs::write(src.join("hq"), thin_header(hq_arch)).unwrap();
    let app = tgz(&w.root, &format!("app{n}.tgz"), &src, PACKED_APP);
    let hq = tgz(&w.root, &format!("hq{n}.tgz"), &src, "hq");
    let mut d = description(n, seq, TEST_ARCH);
    d.app.sha256 = files_sha(&app);
    d.app.size = app.len() as u64;
    d.hq.sha256 = files_sha(&hq);
    d.hq.size = hq.len() as u64;
    let body = serde_json::to_vec(&d).unwrap();
    let name = TEST_ARCH.channel();
    let chan = format!("{BASE}/acme/hq/releases/download/channel-main/{name}");
    let mut m = HashMap::new();
    m.insert(format!("{chan}.minisig"), signer.sign(&body, name));
    m.insert(chan, body);
    m.insert(d.app.url.clone(), app);
    m.insert(d.hq.url.clone(), hq);
    let version = format!("hq {} ({})", d.version, &d.git_sha[..7]);
    (m, version)
}

fn files_sha(b: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(b))
}

fn updater(w: &World, signer: &Signer, build: Build, net: FakeNet, version: String) -> Updater {
    Updater::with_arch(
        Options {
            base_url: BASE.into(),
            repo: "acme/hq".into(),
            bundle: Some(w.bundle.clone()),
            desktop_dir: w.desktop.clone(),
            home: w.home.clone(),
            build,
            key: signer.public(),
            turned_off: false,
            idle_host_dir: None,
            helper_host_dir: None,
        },
        Arc::new(net),
        Arc::new(FakeRun {
            version,
            calls: Mutex::new(Vec::new()),
        }),
        TEST_ARCH,
    )
}

fn net(files: HashMap<String, Vec<u8>>) -> FakeNet {
    FakeNet {
        files,
        asked: Mutex::new(Vec::new()),
    }
}

#[tokio::test]
async fn a_newer_release_is_staged_then_one_tap_installs_it() {
    let w = world();
    let s = Signer::new(3);
    let (files, version) = release(&w, &s, 1003, 77);
    let u = updater(
        &w,
        &s,
        Build::new(Some("0.9.1-main.1000"), None),
        net(files),
        version,
    );
    assert_eq!(u.status().phase, Phase::Idle);
    assert!(u.check().await.unwrap());
    assert_eq!(
        u.status().phase,
        Phase::Ready {
            version: "0.9.1-main.1003".into()
        }
    );
    // Nothing live changed before the tap.
    assert_eq!(
        std::fs::read_to_string(w.bundle.join(APP_EXE)).unwrap(),
        "old app"
    );
    assert_eq!(
        std::fs::read_to_string(w.home.join("bin/hq")).unwrap(),
        "old hq"
    );

    let applied = u.apply(None, 501).unwrap();
    assert_eq!(applied.version, "0.9.1-main.1003");
    assert!(applied.failed.is_empty(), "{:?}", applied.failed);
    assert_eq!(
        std::fs::read(w.bundle.join(APP_EXE)).unwrap(),
        thin_header(TEST_ARCH)
    );
    assert_eq!(
        std::fs::read(w.home.join("bin/hq")).unwrap(),
        thin_header(TEST_ARCH)
    );
    assert_eq!(
        std::fs::read_to_string(w.home.join("bin/hq.previous")).unwrap(),
        "old hq"
    );

    // The next start says where it came from, once, and clears what the update left.
    let s2 = Signer::new(3);
    let again = updater(
        &w,
        &s2,
        Build::new(Some("0.9.1-main.1003"), None),
        net(HashMap::new()),
        String::new(),
    );
    let note = again.status().updated.expect("a note");
    assert_eq!(
        (note.from.as_str(), note.to.as_str()),
        ("main.1000", "main.1003")
    );
    assert!(note.changed.contains(&"App replaced".to_string()));
    assert!(
        note.changed
            .contains(&"hq replaced at ~/bin/hq".to_string()),
        "{:?}",
        note.changed
    );
    assert!(note.failed.is_empty());
    assert!(!beside(&w.bundle, ".old").exists());
    assert!(!w.desktop.join("update").exists());
}

#[tokio::test]
async fn the_same_or_older_release_is_not_offered() {
    let w = world();
    let s = Signer::new(3);
    let (files, version) = release(&w, &s, 1003, 77);
    let u = updater(
        &w,
        &s,
        Build::new(Some("0.9.1-main.1003"), None),
        net(files),
        version,
    );
    assert!(!u.check().await.unwrap());
    assert_eq!(u.status().phase, Phase::Idle);
    assert!(u.status().checked_at.is_some());
    assert!(
        !w.desktop.join("update").exists()
            || std::fs::read_dir(w.desktop.join("update"))
                .unwrap()
                .next()
                .is_none()
    );
}

#[tokio::test]
async fn a_build_from_source_is_offered_the_release() {
    let w = world();
    let s = Signer::new(3);
    let (files, version) = release(&w, &s, 1003, 77);
    let u = updater(&w, &s, Build::new(None, None), net(files), version);
    assert!(u.check().await.unwrap());
    assert_eq!(u.status().build, "a build from source");
}

#[tokio::test]
async fn a_description_signed_by_another_key_stages_nothing() {
    let w = world();
    let s = Signer::new(3);
    let (files, version) = release(&w, &Signer::new(4), 1003, 77);
    let u = updater(
        &w,
        &s,
        Build::new(Some("0.9.1-main.1000"), None),
        net(files),
        version,
    );
    assert!(u.check().await.is_err());
    let st = u.status();
    assert_eq!(st.phase, Phase::Idle);
    assert!(st.error.unwrap().contains("not signed"));
    assert!(!beside(&w.bundle, ".new").exists());
}

#[tokio::test]
async fn a_damaged_download_or_a_wrong_hq_stages_nothing() {
    let w = world();
    let s = Signer::new(3);
    let (mut files, version) = release(&w, &s, 1003, 77);
    let d = description(1003, 77, TEST_ARCH);
    files.insert(d.app.url.clone(), b"not the app".to_vec());
    let u = updater(
        &w,
        &s,
        Build::new(Some("0.9.1-main.1000"), None),
        net(files.clone()),
        version,
    );
    assert!(u.check().await.unwrap_err().contains("damaged"));
    assert!(!beside(&w.bundle, ".new").exists());
    assert!(u.apply(None, 501).is_err());

    let (files, _) = release(&w, &s, 1003, 78);
    let u = updater(
        &w,
        &s,
        Build::new(Some("0.9.1-main.1000"), None),
        net(files),
        "hq 0.9.1-main.999 (aaaaaaa)".into(),
    );
    assert!(u.check().await.unwrap_err().contains("does not run as"));
    assert_eq!(
        std::fs::read_to_string(w.home.join("bin/hq")).unwrap(),
        "old hq"
    );
}

#[tokio::test]
async fn signed_tarballs_with_the_wrong_cpu_cannot_stage() {
    let w = world();
    let s = Signer::new(3);
    for (app, hq) in [(Arch::Aarch64, TEST_ARCH), (TEST_ARCH, Arch::Aarch64)] {
        let (files, version) = release_with_binaries(&w, &s, 1003, 77, app, hq);
        let u = updater(&w, &s, Build::new(None, None), net(files), version);
        assert!(u.check().await.unwrap_err().contains("x86_64 Mach-O"));
        assert!(files::staged(&w.bundle).is_none());
        assert!(u.apply(None, 501).is_err());
    }
}

#[tokio::test]
async fn a_rejected_app_does_not_change_the_hq_for_an_older_stage() {
    let w = world();
    let s = Signer::new(3);
    let (files, version) = release(&w, &s, 1003, 77);
    let u = updater(&w, &s, Build::new(None, None), net(files), version);
    assert!(u.check().await.unwrap());
    let old = files::staged(&w.bundle).unwrap();
    let (files, version) = release_with_binaries(&w, &s, 1004, 78, Arch::Aarch64, TEST_ARCH);
    let u = updater(&w, &s, Build::new(None, None), net(files), version);
    assert!(u.check().await.unwrap_err().contains("x86_64 Mach-O"));
    assert_eq!(files::staged(&w.bundle), Some(old));
    assert_eq!(u.apply(None, 501).unwrap().version, "0.9.1-main.1003");
}

#[tokio::test]
async fn a_check_prunes_interrupted_downloads_but_keeps_the_current_stage() {
    let w = world();
    let s = Signer::new(3);
    let (files, version) = release(&w, &s, 1003, 77);
    let u = updater(&w, &s, Build::new(None, None), net(files), version);
    assert!(u.check().await.unwrap());

    let root = w.desktop.join("update");
    let stale = root.join("1004-78");
    let unrelated = w.desktop.join("unrelated");
    std::fs::create_dir(&stale).unwrap();
    std::fs::write(stale.join("partial"), b"download").unwrap();
    std::fs::create_dir(&unrelated).unwrap();
    let note = root.join("note");
    std::fs::write(&note, b"keep").unwrap();
    let receipt = files::staged(&w.bundle).unwrap();
    let kept = [
        beside(&w.bundle, ".new.json"),
        beside(&w.bundle, ".new").join(APP_EXE),
        receipt.hq,
        note,
        w.home.join("bin/hq"),
        w.bundle.join(APP_EXE),
    ]
    .map(|path| {
        let bytes = std::fs::read(&path).unwrap();
        (path, bytes)
    });

    let offline = updater(
        &w,
        &s,
        Build::new(None, None),
        net(HashMap::new()),
        String::new(),
    );
    assert!(offline.check().await.unwrap_err().contains("HTTP 404"));
    assert!(!stale.exists());
    assert!(unrelated.is_dir());
    for (path, bytes) in kept {
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }
}

#[tokio::test]
async fn a_wrong_cpu_in_a_preexisting_stage_cannot_replace_either_binary() {
    let w = world();
    let s = Signer::new(3);
    let (files, version) = release(&w, &s, 1003, 77);
    let u = updater(&w, &s, Build::new(None, None), net(files), version);
    assert!(u.check().await.unwrap());
    let hq = files::staged(&w.bundle).unwrap().hq;
    let app = beside(&w.bundle, ".new").join(APP_EXE);
    for path in [hq, app] {
        std::fs::write(&path, thin_header(Arch::Aarch64)).unwrap();
        assert!(u.apply(None, 501).unwrap_err().contains("x86_64 Mach-O"));
        assert_eq!(std::fs::read(w.home.join("bin/hq")).unwrap(), b"old hq");
        assert_eq!(std::fs::read(w.bundle.join(APP_EXE)).unwrap(), b"old app");
        assert!(!w.home.join("bin/hq.previous").exists());
        std::fs::write(path, thin_header(TEST_ARCH)).unwrap();
    }
}

#[tokio::test]
async fn a_replayed_older_description_is_refused() {
    let w = world();
    let s = Signer::new(3);
    std::fs::write(w.desktop.join("update-seen-x86_64.json"), r#"{"seq":100}"#).unwrap();
    let (files, version) = release(&w, &s, 1003, 77);
    let u = updater(
        &w,
        &s,
        Build::new(Some("0.9.1-main.1000"), None),
        net(files),
        version,
    );
    assert!(u.check().await.unwrap_err().contains("older"));
}

#[test]
fn a_copy_outside_applications_or_with_the_switch_never_updates() {
    let w = world();
    let s = Signer::new(3);
    let mut opts = Options {
        base_url: BASE.into(),
        repo: "acme/hq".into(),
        bundle: None,
        desktop_dir: w.desktop.clone(),
        home: w.home.clone(),
        build: Build::new(None, None),
        key: s.public(),
        turned_off: false,
        idle_host_dir: None,
        helper_host_dir: None,
    };
    let fake = || -> (Arc<dyn Fetch>, Arc<dyn Runner>) {
        (
            Arc::new(net(HashMap::new())),
            Arc::new(FakeRun {
                version: String::new(),
                calls: Mutex::new(Vec::new()),
            }),
        )
    };
    let (f, r) = fake();
    assert!(matches!(
        Updater::new(opts.clone(), f, r).status().phase,
        Phase::Off { .. }
    ));
    opts.bundle = Some(w.bundle.clone());
    opts.turned_off = true;
    let (f, r) = fake();
    assert!(matches!(
        Updater::new(opts, f, r).status().phase,
        Phase::Off { .. }
    ));
}

#[test]
fn only_a_stale_empty_host_is_moved_to_the_new_build() {
    let j = |v: serde_json::Value| idle_and_stale(&v);
    assert!(j(serde_json::json!({"binary_stale": true, "agents": 0})));
    assert!(!j(serde_json::json!({"binary_stale": true, "agents": 2})));
    assert!(!j(serde_json::json!({"binary_stale": false, "agents": 0})));
    assert!(!j(serde_json::json!({"agents": 0})));
}

#[tokio::test]
async fn install_when_idle_waits_for_a_staged_update_and_is_shown() {
    let w = world();
    let s = Signer::new(3);
    let u = updater(
        &w,
        &s,
        Build::new(Some("0.9.1-main.1000"), None),
        net(HashMap::new()),
        String::new(),
    );
    let nobody = w.home.join("no-host-here");
    assert!(!u.status().when_idle);
    u.set_when_idle(true);
    assert!(u.status().when_idle);
    // Nothing is staged, so there is nothing to install yet even with no desk working.
    assert!(!u.due_when_idle(&nobody));
    u.set_when_idle(false);
    assert!(!u.status().when_idle);
}

#[test]
fn a_host_that_does_not_answer_has_nothing_working() {
    let dir = tempfile::tempdir().unwrap();
    assert!(due(&[Some(&dir.path().join("gone")), None]));
}
