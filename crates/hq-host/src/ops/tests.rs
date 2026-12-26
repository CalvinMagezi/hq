use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

use hq_core::machine_ops::{Op, Outcome, proc_id};

use super::system::{marked_in, parse_etime, parse_ps_line, parse_stat};
use super::*;

const SELF: u32 = 100;
const ME: u32 = 501;

#[derive(Default)]
struct Fake {
    answers: HashMap<String, String>,
    procs: RefCell<Vec<Raw>>,
    later: RefCell<Vec<String>>,
    signals: RefCell<Vec<(u32, bool)>>,
    restarted: RefCell<u32>,
    /// Processes that ignore a polite request.
    stubborn: Vec<u32>,
    /// Whether the host can become the build on disk.
    reloads: bool,
}

impl Fake {
    fn answer(mut self, argv: &str, out: &str) -> Self {
        self.answers.insert(argv.into(), out.into());
        self
    }
}

impl Machine for Fake {
    fn run(&self, argv: &[&str]) -> Result<Ran, String> {
        let out = self.answers.get(&argv.join(" "));
        Ok(Ran {
            ok: out.is_some(),
            stdout: out.cloned().unwrap_or_default(),
            stderr: String::new(),
        })
    }
    fn later(&self, argv: Vec<String>) {
        self.later.borrow_mut().push(argv.join(" "));
    }
    fn restart_host(&self) {
        *self.restarted.borrow_mut() += 1;
    }
    fn host_reloads(&self) -> bool {
        self.reloads
    }
    fn processes(&self) -> Vec<Raw> {
        self.procs.borrow().clone()
    }
    fn alive(&self, pid: u32, start: u64) -> bool {
        self.procs
            .borrow()
            .iter()
            .any(|p| p.pid == pid && p.start == start)
    }
    fn signal(&self, pid: u32, force: bool) -> Result<(), String> {
        self.signals.borrow_mut().push((pid, force));
        if force || !self.stubborn.contains(&pid) {
            self.procs.borrow_mut().retain(|p| p.pid != pid);
        }
        Ok(())
    }
}

fn env(platform: Platform) -> Env {
    Env {
        platform,
        home: PathBuf::from("/home/alice"),
        user: "alice".into(),
        uid: ME,
        self_pid: SELF,
        worktrees: PathBuf::from("/home/alice/Documents/HQ/worktrees"),
        panes: vec![PaneProc {
            name: "builder-1".into(),
            pid: 200,
        }],
        busy: 0,
    }
}

fn raw(pid: u32, ppid: u32, name: &str, marked: bool) -> Raw {
    Raw {
        pid,
        ppid,
        uid: ME,
        start: u64::from(pid) * 10,
        name: name.into(),
        memory_bytes: 1024,
        cpu_percent: 1.0,
        age_secs: 60,
        marked,
        cwd: None,
    }
}

const PRINT_HOST: &str = "launchctl print gui/501/com.hq.host";
const PRINT_BRIDGE: &str = "launchctl print gui/501/com.agent-hq.bridge";
const RUNNING: &str = "com.hq.host = {\n\tstate = running\n\tpid = 100\n}";

fn mac() -> Fake {
    Fake::default()
        .answer(PRINT_HOST, RUNNING)
        .answer(PRINT_BRIDGE, "state = running\n\tpid = 900")
}

fn everything() -> Vec<Raw> {
    let mut left = raw(300, 1, "node", true);
    left.cwd = Some("/home/alice/Documents/HQ/worktrees/my-app/builder-0/web".into());
    left.cpu_percent = 80.0;
    let mut stranger = raw(400, 1, "Photos", false);
    stranger.cpu_percent = 99.0;
    let mut other_user = raw(401, 1, "node", true);
    other_user.uid = 0;
    vec![
        raw(1, 0, "launchd", false),
        raw(SELF, 1, "hq", false),
        // The helper's root, its build, and the build's compiler.
        raw(200, SELF, "claude", true),
        raw(201, 200, "cargo", true),
        raw(202, 201, "rustc", true),
        // The helper's own HQ tool server.
        raw(203, 200, "hq", true),
        left,
        stranger,
        other_user,
        // A service and what it runs.
        raw(900, 1, "hq-bridge", false),
        raw(901, 900, "helper", true),
        // The host's own probe, and a command the owner approved that is still running.
        raw(500, SELF, "ps", false),
        raw(501, SELF, "make", true),
    ]
}

#[test]
fn only_what_hq_started_is_listed_left_over_first() {
    let machine = mac();
    *machine.procs.borrow_mut() = everything();
    let look = look(&env(Platform::Mac), &machine);
    let names: Vec<(&str, &str, bool)> = look
        .processes
        .iter()
        .map(|p| (p.name.as_str(), p.from.as_str(), p.left_over))
        .collect();
    assert_eq!(names[0], ("node", "my-app/builder-0", true));
    let mut rest = names[1..].to_vec();
    rest.sort();
    assert_eq!(
        rest,
        [
            ("cargo", "builder-1", false),
            ("make", "a command you approved", false),
            ("rustc", "builder-1", false),
        ]
    );
}

#[test]
fn under_a_wrapper_the_helper_itself_is_not_listed_but_its_work_is() {
    let machine = mac();
    *machine.procs.borrow_mut() = vec![
        raw(SELF, 1, "hq", false),
        raw(200, SELF, "bwrap", true),
        raw(201, 200, "bwrap", true),
        raw(202, 201, "claude", true),
        raw(203, 202, "cargo", true),
    ];
    let names: Vec<String> = look(&env(Platform::Mac), &machine)
        .processes
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert_eq!(names, ["cargo"]);
}

#[test]
fn stopping_takes_only_listed_processes_and_forces_a_stubborn_one() {
    let mut machine = mac();
    machine.stubborn = vec![300];
    *machine.procs.borrow_mut() = everything();
    let report = apply(
        &env(Platform::Mac),
        &machine,
        &Op::StopProcesses {
            ids: vec![
                proc_id("node", 300, 3000),
                // Not HQ's, the host, a service, the helper's root and a reused number.
                proc_id("Photos", 400, 4000),
                proc_id("hq", SELF, u64::from(SELF) * 10),
                proc_id("hq-bridge", 900, 9000),
                proc_id("claude", 200, 2000),
                proc_id("cargo", 201, 1),
            ],
        },
    );
    let outcomes: Vec<Outcome> = report.results.iter().map(|r| r.outcome).collect();
    assert_eq!(outcomes[0], Outcome::Done);
    assert!(outcomes[1..].iter().all(|o| *o == Outcome::Skipped));
    assert_eq!(*machine.signals.borrow(), [(300, false), (300, true)]);
}

#[test]
fn a_mac_look_lists_installed_services_and_says_why_a_restart_would_strand_it() {
    let machine = mac().answer("fdesetup status", "FileVault is On.");
    let look = look(&env(Platform::Mac), &machine);
    let services: Vec<(&str, bool, bool)> = look
        .services
        .iter()
        .map(|s| (s.id.as_str(), s.running, s.can_restart))
        .collect();
    assert_eq!(services, [("host", true, true), ("bridge", true, true)]);
    assert!(look.power.restart.allowed);
    assert!(!look.power.comes_back);
    assert!(look.power.comes_back_why_not.contains("FileVault"));
}

#[test]
fn a_mac_that_logs_in_by_itself_comes_back() {
    let machine = mac()
        .answer("fdesetup status", "FileVault is Off.\n")
        .answer(
            "defaults read /Library/Preferences/com.apple.loginwindow autoLoginUser",
            "alice\n",
        );
    assert!(look(&env(Platform::Mac), &machine).power.comes_back);
}

#[test]
fn restarting_the_bridge_waits_for_the_reply_to_leave() {
    let machine = mac();
    let report = apply(
        &env(Platform::Mac),
        &machine,
        &Op::RestartService {
            service: "bridge".into(),
            even_if_busy: false,
        },
    );
    assert_eq!(report.results[0].outcome, Outcome::Scheduled);
    assert_eq!(
        *machine.later.borrow(),
        ["launchctl kickstart -k gui/501/com.agent-hq.bridge"]
    );
}

#[test]
fn the_host_restarts_only_when_idle_or_told_to_and_only_when_managed() {
    let restart = |even_if_busy| Op::RestartService {
        service: "host".into(),
        even_if_busy,
    };
    let mut busy = env(Platform::Mac);
    busy.busy = 2;
    let machine = mac();
    assert_eq!(
        apply(&busy, &machine, &restart(false)).results[0].outcome,
        Outcome::Skipped
    );
    assert_eq!(*machine.restarted.borrow(), 0);
    assert_eq!(
        apply(&busy, &machine, &restart(true)).results[0].outcome,
        Outcome::Scheduled
    );
    assert_eq!(*machine.restarted.borrow(), 1);

    // Another process is the service: ending this one would not bring it back.
    let by_hand = Fake::default().answer(PRINT_HOST, "state = running\npid = 7");
    let report = apply(&env(Platform::Mac), &by_hand, &restart(false));
    assert_eq!(report.results[0].outcome, Outcome::Skipped);
    assert!(report.results[0].why.contains("nothing would start it"));
    assert_eq!(*by_hand.restarted.borrow(), 0);
}

#[test]
fn a_computer_that_would_stay_out_of_reach_restarts_only_when_accepted() {
    let restart = |ok_if_it_stays_off| Op::RestartComputer {
        even_if_busy: false,
        ok_if_it_stays_off,
    };
    let machine = mac().answer("fdesetup status", "FileVault is On.");
    assert_eq!(
        apply(&env(Platform::Mac), &machine, &restart(false)).results[0].outcome,
        Outcome::Skipped
    );
    assert!(machine.later.borrow().is_empty());
    assert_eq!(
        apply(&env(Platform::Mac), &machine, &restart(true)).results[0].outcome,
        Outcome::Scheduled
    );
    assert!(machine.later.borrow()[0].contains("loginwindow"));
}

#[test]
fn linux_units_and_logind_answers_decide_what_can_be_done() {
    let show =
        |unit: &str| format!("systemctl --user show {unit} -p LoadState -p ActiveState -p MainPID");
    let machine = Fake::default()
        .answer(
            &show("hq-host.service"),
            "LoadState=loaded\nActiveState=active\nMainPID=100\n",
        )
        .answer(
            &show("hq-bridge.service"),
            "LoadState=not-found\nActiveState=inactive\nMainPID=0\n",
        )
        .answer(
            "systemctl show hq.service -p LoadState -p ActiveState -p MainPID",
            "LoadState=loaded\nActiveState=failed\nMainPID=0\n",
        )
        .answer(
            "busctl call org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager CanSuspend",
            "s \"challenge\"\n",
        )
        .answer(
            "busctl call org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager CanReboot",
            "s \"yes\"\n",
        )
        .answer("lsblk -rno TYPE", "disk\npart\n")
        .answer("loginctl show-user alice -p Linger", "Linger=yes\n");
    let env = env(Platform::Linux);
    let look = look(&env, &machine);
    let services: Vec<(&str, bool, bool)> = look
        .services
        .iter()
        .map(|s| (s.id.as_str(), s.running, s.can_restart))
        .collect();
    assert_eq!(services, [("host", true, true), ("daemon", false, false)]);
    assert!(!look.power.sleep.allowed && look.power.restart.allowed && look.power.comes_back);
    assert_eq!(
        apply(&env, &machine, &Op::Sleep {}).results[0].outcome,
        Outcome::Skipped
    );
}

#[test]
fn a_host_started_by_hand_is_listed_and_cannot_be_restarted() {
    let look = look(&env(Platform::Linux), &Fake::default());
    assert_eq!(look.services.len(), 1);
    assert_eq!(look.services[0].id, "host");
    assert!(!look.services[0].can_restart);
    assert!(!look.power.comes_back);
}

#[test]
fn a_host_started_by_hand_restarts_by_becoming_the_build_on_disk() {
    let machine = Fake {
        reloads: true,
        ..Fake::default()
    };
    let env = env(Platform::Linux);
    let look = look(&env, &machine);
    assert!(look.services[0].can_restart, "{:?}", look.services);
    // The computer would still not bring it back after a reboot.
    assert!(!look.power.comes_back);
    let report = apply(
        &env,
        &machine,
        &Op::RestartService {
            service: "host".into(),
            even_if_busy: false,
        },
    );
    assert_eq!(report.results[0].outcome, Outcome::Scheduled);
    assert_eq!(*machine.restarted.borrow(), 1);
}

#[test]
fn proc_and_ps_text_is_read() {
    let stat = "4321 (a (b) c) S 1 4321 4321 0 -1 4194560 1 0 0 0 250 50 0 0 20 0 4 0 9000 1 2";
    assert_eq!(parse_stat(stat), Some(('S', 1, 300, 9000)));

    assert_eq!(parse_etime("05:09"), Some(309));
    assert_eq!(parse_etime("2-03:00:01"), Some(183_601));

    let line = "  812     1   501  20480  12.5    01:02 Tue Dec 22 14:03:11 2026 /Applications/My App.app/Contents/MacOS/My App";
    let p = parse_ps_line(line).unwrap();
    assert_eq!((p.pid, p.ppid, p.uid, p.age_secs), (812, 1, 501, 62));
    assert_eq!(p.name, "My App");
    assert_eq!(p.memory_bytes, 20480 * 1024);

    let run = PathBuf::from("/home/alice/.hq/host");
    let text = "  812 node server.js PATH=/bin HQ_HOST_DIR=/home/alice/.hq/host TERM=xterm\n\
                  813 node other.js HQ_HOST_DIR=/home/alice/.hq/host-other\n\
                  814 make HQ_STARTED_BY=chat\n\
                  815 grep HQ_HOST_DIR\n";
    let mut marked: Vec<u32> = marked_in(text, Some(&run)).into_iter().collect();
    marked.sort_unstable();
    assert_eq!(marked, [812, 814]);
}

/// The real process list and real signals: a program left behind with HQ's mark is found and
/// stopped, one without it is not.
#[cfg(target_os = "linux")]
#[test]
fn a_real_left_over_process_is_found_and_stopped() {
    use std::process::{Child, Command};

    let run = tempfile::tempdir().unwrap();
    let spawn = |mark: bool| -> Child {
        let mut cmd = Command::new("sleep");
        cmd.arg("60")
            .env_remove("HQ_HOST_DIR")
            .env_remove(STARTED_BY_ENV);
        if mark {
            cmd.env("HQ_HOST_DIR", run.path());
        }
        cmd.spawn().unwrap()
    };
    let (mut mine, mut theirs) = (spawn(true), spawn(false));
    let none = || {};
    let machine = Real::for_test(run.path(), &none);
    let mut env = env(Platform::Linux);
    env.uid = nix::unistd::geteuid().as_raw();
    env.panes.clear();
    // The test stands where init would: the two children are under no pane and not under "the host".
    env.self_pid = u32::MAX - 1;

    let listed = procs::mine(&env, &[], machine.processes());
    let entry = listed
        .iter()
        .find(|p| p.id.split(':').nth(1) == Some(&mine.id().to_string()))
        .expect("the marked process is listed");
    assert_eq!(entry.name, "sleep");
    assert!(entry.left_over);
    assert!(
        !listed
            .iter()
            .any(|p| p.id.split(':').nth(1) == Some(&theirs.id().to_string()))
    );

    let id = entry.id.clone();
    // Reap it as it ends, so it does not linger as a zombie of this test.
    let waiter = std::thread::spawn(move || mine.wait().unwrap());
    let results = procs::stop(&env, &machine, &[], &[id]);
    assert_eq!(results[0].outcome, Outcome::Done, "{}", results[0].why);
    assert!(!waiter.join().unwrap().success());
    assert!(theirs.try_wait().unwrap().is_none());
    theirs.kill().unwrap();
    theirs.wait().unwrap();
}
