use std::cell::RefCell;
use std::collections::HashMap;

use super::*;
use crate::ops::{PaneProc, Ran, Raw};

const NEW: &str = "0.9.2-main.1700";
const OLD: &str = "0.9.2-main.1676";

/// Service answers by command line; `<file> --version` reads the version out of the file.
#[derive(Default)]
struct Fake {
    answers: HashMap<String, String>,
    later: RefCell<Vec<String>>,
}

impl Machine for Fake {
    fn run(&self, argv: &[&str]) -> Result<Ran, String> {
        let out = if argv.get(1) == Some(&"--version") {
            fs::read_to_string(argv[0])
                .ok()
                .map(|v| format!("hq {v} (abc today)"))
        } else {
            self.answers.get(&argv.join(" ")).cloned()
        };
        Ok(Ran {
            ok: out.is_some(),
            stdout: out.unwrap_or_default(),
            stderr: String::new(),
        })
    }
    fn later(&self, argv: Vec<String>) {
        self.later.borrow_mut().push(argv.join(" "));
    }
    fn restart_host(&self) {
        unreachable!("following never restarts the host")
    }
    fn host_reloads(&self) -> bool {
        false
    }
    fn processes(&self) -> Vec<Raw> {
        Vec::new()
    }
    fn alive(&self, _: u32, _: u64) -> bool {
        false
    }
    fn signal(&self, _: u32, _: bool) -> Result<(), String> {
        unreachable!("following stops nothing")
    }
}

struct Mac {
    home: tempfile::TempDir,
    env: Env,
    fake: Fake,
}

impl Mac {
    /// A Mac whose host runs `~/.local/bin/hq`, already on the new build.
    fn new() -> Self {
        let home = tempfile::tempdir().unwrap();
        let uid = nix::unistd::geteuid().as_raw();
        let env = Env {
            platform: Platform::Mac,
            home: home.path().to_path_buf(),
            user: "alice".into(),
            uid,
            self_pid: 1,
            worktrees: PathBuf::new(),
            panes: Vec::<PaneProc>::new(),
            busy: 0,
        };
        let mac = Self {
            home,
            env,
            fake: Fake::default(),
        };
        mac.file(".local/bin/hq", NEW);
        mac
    }

    fn file(&self, rel: &str, version: &str) -> PathBuf {
        let path = self.home.path().join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, version).unwrap();
        path
    }

    fn read(&self, rel: &str) -> String {
        fs::read_to_string(self.home.path().join(rel)).unwrap()
    }

    /// A loaded, running launch agent that runs the file at `program`.
    fn service(&mut self, label: &str, program: &Path) {
        self.fake.answers.insert(
            format!("launchctl print gui/{}/{label}", self.env.uid),
            format!(
                "\tstate = running\n\tprogram = {}\n\tpid = 42\n",
                program.display()
            ),
        );
    }

    fn follow(&self, version: &str, sha: &str) -> Vec<(String, String)> {
        let exe = self.home.path().join(".local/bin/hq");
        let host = Host {
            exe: &exe,
            version,
            sha,
        };
        follow(&self.env, &self.fake, &host, self.home.path())
            .into_iter()
            .map(|f| (f.service, f.did))
            .collect()
    }

    fn restarts(&self) -> Vec<String> {
        self.fake
            .later
            .borrow()
            .iter()
            .map(|c| c.rsplit('/').next().unwrap_or_default().to_string())
            .collect()
    }
}

fn did(service: &str, what: &str) -> (String, String) {
    (service.to_string(), what.to_string())
}

#[test]
fn a_service_on_the_hosts_own_file_is_restarted_once_per_build() {
    let mut mac = Mac::new();
    let exe = mac.home.path().join(".local/bin/hq");
    mac.service("com.hq.bridge", &exe);
    assert_eq!(mac.follow(NEW, "b"), [did("bridge", "restarted")]);
    assert_eq!(mac.follow(NEW, "b"), [did("bridge", "restarted")]);
    assert_eq!(
        mac.restarts(),
        ["com.hq.bridge"],
        "the second pass does nothing"
    );
    mac.follow(NEW, "c");
    assert_eq!(mac.restarts().len(), 2, "a new build restarts it again");
}

#[test]
fn a_daemon_on_its_own_older_copy_is_given_the_new_build_and_keeps_the_old_one() {
    let mut mac = Mac::new();
    let daemon = mac.file("bin/hq", OLD);
    mac.service("com.agent-hq.hq-all", &daemon);
    assert_eq!(mac.follow(NEW, "b"), [did("daemon", "updated")]);
    assert_eq!(mac.read("bin/hq"), NEW);
    assert_eq!(mac.read("bin/hq.previous"), OLD);
    assert_eq!(mac.restarts(), ["com.agent-hq.hq-all"]);
}

#[test]
fn source_builds_newer_builds_and_other_programs_are_left_alone() {
    for (file, version) in [
        ("bin/hq", "0.9.2"),
        ("bin/hq", "0.9.2-main.1800"),
        ("bin/start-hq", OLD),
    ] {
        let mut mac = Mac::new();
        let daemon = mac.file(file, version);
        mac.service("com.agent-hq.hq-all", &daemon);
        assert_eq!(
            mac.follow(NEW, "b"),
            [did("daemon", "left")],
            "{file} {version}"
        );
        assert_eq!(mac.read(file), version);
        assert!(mac.restarts().is_empty());
    }
}

#[test]
fn a_file_outside_the_home_folder_is_never_replaced() {
    let mut mac = Mac::new();
    let elsewhere = tempfile::tempdir().unwrap();
    let system = elsewhere.path().join("hq");
    fs::write(&system, OLD).unwrap();
    mac.service("com.agent-hq.hq-all", &system);
    assert_eq!(mac.follow(NEW, "b"), [did("daemon", "left")]);
    assert_eq!(fs::read_to_string(&system).unwrap(), OLD);
}

#[test]
fn nothing_follows_a_source_build_or_a_host_file_changed_since_it_started() {
    let mut mac = Mac::new();
    let daemon = mac.file("bin/hq", OLD);
    mac.service("com.agent-hq.hq-all", &daemon);
    assert!(mac.follow("0.9.2", "a").is_empty());
    assert!(
        mac.follow("0.9.2-main.1699", "b").is_empty(),
        "the file says 1700"
    );
    assert_eq!(mac.read("bin/hq"), OLD);
}

#[test]
fn linux_reads_the_program_from_the_user_unit() {
    let mut mac = Mac::new();
    mac.env.platform = Platform::Linux;
    let bridge = mac.file("bin/hq-bridge", OLD);
    mac.fake.answers.insert(
        "systemctl --user show hq-bridge.service -p LoadState -p ActiveState -p MainPID".into(),
        "LoadState=loaded\nActiveState=active\nMainPID=7\n".into(),
    );
    mac.fake.answers.insert(
        "systemctl --user show hq-bridge.service -p ExecStart".into(),
        format!(
            "ExecStart={{ path={p} ; argv[]={p} bridge serve ; }}\n",
            p = bridge.display()
        ),
    );
    assert_eq!(mac.follow(NEW, "b"), [did("bridge", "updated")]);
    assert_eq!(
        mac.fake.later.borrow().as_slice(),
        ["systemctl --user restart hq-bridge.service"]
    );
}
