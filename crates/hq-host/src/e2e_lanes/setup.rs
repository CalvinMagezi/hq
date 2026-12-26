//! What the Chromium lane needs on this computer: node, its worker files, and the driver that talks
//! to the browser. The first two are written or found at each start. The driver is Playwright's, taken
//! from the owner's own install when there is one, and otherwise fetched once into a folder of HQ's:
//! one package, one version, held to the hash below, with no install script run.

use super::{Failure, Lanes};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The worker, speaking the same protocol as the Ekyuma engine, and the parts it is made of.
const FILES: [(&str, &str); 6] = [
    ("worker.cjs", include_str!("chromium_worker.cjs")),
    ("sign_in.cjs", include_str!("sign_in.cjs")),
    ("door.cjs", include_str!("door.cjs")),
    ("link.cjs", include_str!("link.cjs")),
    ("picture.cjs", include_str!("picture.cjs")),
    ("phone.cjs", include_str!("phone.cjs")),
];
/// What the worker says in its hello when it finds no driver.
pub(super) const NO_DRIVER: &str = "playwright_missing";
const DRIVER_VERSION: &str = "1.63.0";
const DRIVER_HASH: &str = "sha512-rYCsBF/M5HjUch52bbtVONEFjv6Xu8sm8h72dNlR5bzIE1fvC/bxgspzkjSfU+MweEMmPM8KJebG6nnyxo5mCg==";
/// How long a start waits for the driver. The fetch goes on after it, for the next start.
const FETCH_WAIT: Duration = Duration::from_secs(40);

/// A program on PATH, or where Homebrew and the installers put it: a host started by the system has a
/// short PATH.
fn find(program: &str) -> Option<PathBuf> {
    which::which(program).ok().or_else(|| {
        ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
            .iter()
            .map(|dir| Path::new(dir).join(program))
            .find(|p| p.is_file())
    })
}

fn io(what: &str, e: std::io::Error) -> Failure {
    ("spawn_failed", format!("could not {what}: {e}"))
}

impl Lanes {
    fn node_program(&self) -> Result<PathBuf, Failure> {
        self.node.as_ref().map(PathBuf::from).or_else(|| find("node")).ok_or((
            "needs_setup",
            "the chromium engine needs node on this computer: install it (nodejs.org), then ask again"
                .to_string(),
        ))
    }

    fn chromium_dir(&self) -> PathBuf {
        self.browser.join("chromium")
    }

    /// The command that runs the worker. Its files are written fresh, so a host update brings the new
    /// worker with it.
    pub(super) fn chromium_command(&self) -> Result<Vec<String>, Failure> {
        let node = self.node_program()?;
        let dir = self.chromium_dir();
        std::fs::create_dir_all(&dir).map_err(|e| io("make the browser's folder", e))?;
        for (name, text) in FILES {
            hq_core::fs_atomic::write_atomic(&dir.join(name), text.as_bytes())
                .map_err(|e| ("spawn_failed", format!("could not write the worker: {e}")))?;
        }
        Ok(vec![
            node.to_string_lossy().into_owned(),
            dir.join(FILES[0].0).to_string_lossy().into_owned(),
        ])
    }

    /// Fetches the driver, or waits for a fetch that is under way.
    pub(super) fn fetch_driver(&self) -> Result<(), Failure> {
        static FETCHING: Mutex<Option<Child>> = Mutex::new(None);
        let mut fetching = FETCHING.lock().unwrap_or_else(|p| p.into_inner());
        let mut child = match fetching.take() {
            Some(child) => child,
            None => start_fetch(&self.node_program()?, &self.chromium_dir().join("driver"))?,
        };
        let until = Instant::now() + FETCH_WAIT;
        loop {
            match child.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(Some(_)) | Err(_) => {
                    return Err((
                        "needs_setup",
                        format!(
                            "this computer could not fetch the browser driver (playwright-core {DRIVER_VERSION} from npm). Check that it is online, then ask again"
                        ),
                    ));
                }
                Ok(None) if Instant::now() >= until => {
                    *fetching = Some(child);
                    return Err((
                        "setting_up",
                        "this computer is fetching the browser driver, which happens once: start the run again in a minute"
                            .into(),
                    ));
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(200)),
            }
        }
    }
}

fn start_fetch(node: &Path, dir: &Path) -> Result<Child, Failure> {
    let beside = node.with_file_name("npm");
    let npm = Some(beside).filter(|p| p.is_file()).or_else(|| find("npm"));
    let npm = npm.ok_or((
        "needs_setup",
        "the browser driver is fetched with npm, which is not on this computer: install node with npm, then ask again"
            .to_string(),
    ))?;
    std::fs::create_dir_all(dir).map_err(|e| io("make the driver's folder", e))?;
    let (package, lock) = manifest();
    for (name, text) in [("package.json", package), ("package-lock.json", lock)] {
        std::fs::write(dir.join(name), text).map_err(|e| io("write the driver's version", e))?;
    }
    // npm is itself a node script, so node has to be on its PATH.
    let mut path = vec![node.parent().unwrap_or(Path::new("/usr/bin")).to_path_buf()];
    path.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    let mut cmd = Command::new(npm);
    cmd.args(["ci", "--ignore-scripts", "--no-audit", "--no-fund"])
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(path) = std::env::join_paths(path) {
        cmd.env("PATH", path);
    }
    cmd.spawn().map_err(|e| io("start npm", e))
}

/// `package.json` and `package-lock.json` for the one package. `npm ci` refuses anything whose hash
/// is not the one in the lock.
fn manifest() -> (String, String) {
    let needs = serde_json::json!({ "playwright-core": DRIVER_VERSION });
    let root = serde_json::json!({ "name": "hq-browser-driver", "version": "1.0.0", "private": true, "dependencies": needs });
    let lock = serde_json::json!({
        "name": "hq-browser-driver", "version": "1.0.0", "lockfileVersion": 3, "requires": true,
        "packages": {
            "": { "name": "hq-browser-driver", "version": "1.0.0", "dependencies": needs },
            "node_modules/playwright-core": {
                "version": DRIVER_VERSION,
                "resolved": format!("https://registry.npmjs.org/playwright-core/-/playwright-core-{DRIVER_VERSION}.tgz"),
                "integrity": DRIVER_HASH,
                "license": "Apache-2.0",
                "bin": { "playwright-core": "cli.js" },
                "engines": { "node": ">=20" }
            }
        }
    });
    (root.to_string(), lock.to_string())
}
