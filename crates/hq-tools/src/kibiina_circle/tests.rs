use super::*;
use std::cell::RefCell;

/// A computer that answers as the real `kibiina` does, and remembers what it was asked.
struct Fake {
    name: &'static str,
    state: RefCell<String>,
    ran: RefCell<Vec<(Vec<String>, bool)>>,
}

const NONE: &str = r#"{"v":1,"circle":false}"#;

fn member(role: &str, road: &str) -> String {
    format!(
        r#"{{"v":1,"circle":true,"circle_id":"c1c1c1c1aaaa","circle_name":"home","role":"{role}","road":"{road}","devices":[{{"name":"box","role":"{role}","me":true,"removed":false}}]}}"#
    )
}

fn request_code() -> String {
    format!("kib1-req-{}", "abcde-fghij-sk234-".repeat(300))
}

fn invite_code() -> String {
    format!("kib1-inv-{}", "mnopq-rstuv-wxyz2-".repeat(500))
}

impl Fake {
    fn new(name: &'static str, state: &str) -> Self {
        Self {
            name,
            state: RefCell::new(state.to_string()),
            ran: RefCell::default(),
        }
    }

    fn commands(&self) -> Vec<String> {
        self.ran
            .borrow()
            .iter()
            .map(|(a, _)| a[1].clone())
            .collect()
    }
}

impl Link for Fake {
    fn name(&self) -> &str {
        self.name
    }

    fn run(
        &self,
        argv: &[String],
        _timeout_secs: u64,
        walled: bool,
    ) -> Result<ExecOutcome, AgentHostError> {
        self.ran.borrow_mut().push((argv.to_vec(), walled));
        let stdout = match argv[1].as_str() {
            "status" => self.state.borrow().clone(),
            "init" => {
                *self.state.borrow_mut() = member("admin", "none");
                r#"{"v":1,"circle_id":"c1c1c1c1aaaa","circle_name":"home","device":"d","words":["one","two","three","four","five","six","seven","eight"]}"#.into()
            }
            "request" => format!("Send this to an admin:\n{}\n", request_code()),
            "invite" => format!("{}\nkibiina-link: kib1-link-abcde-fghij\n", invite_code()),
            "join" => {
                *self.state.borrow_mut() = member("writer", "hub");
                "Joined the circle \"home\".\n".into()
            }
            _ => "Done.\n".into(),
        };
        Ok(ExecOutcome {
            program: "/usr/local/bin/kibiina".into(),
            exit_code: Some(0),
            signal: None,
            timed_out: false,
            stdout,
            stderr: String::new(),
            truncated: false,
            duration_ms: 1,
        })
    }
}

fn approved(mut args: Value) -> Value {
    args[owner_attestation::APPROVED_ARG] = json!(owner_attestation::attestation());
    args
}

#[test]
fn a_helper_may_not_ask_and_an_outside_agent_may() {
    let add = json!({ "action": "add", "host": "tablet" });
    assert_eq!(refusal(&add), None);
    let mut helper = add.clone();
    helper[crate::harness_session::FROM_SESSION_ARG] = json!("s1");
    assert!(refusal(&helper).is_some());
    let mut outside = add.clone();
    outside[crate::harness_session::CONNECTOR_ARG] = json!("claude");
    assert_eq!(refusal(&outside), None);

    for bad in [
        json!({ "action": "add", "host": "a b" }),
        json!({ "action": "add", "host": "a", "via": "a" }),
        json!({ "action": "add", "host": "a", "role": "owner" }),
        json!({ "action": "create", "host": "a", "name": "--folder" }),
        json!({ "action": "drop", "host": "a" }),
    ] {
        assert!(refusal(&bad).is_some(), "{bad}");
    }
}

#[test]
fn a_card_is_only_built_from_what_a_look_found() {
    let facts = Facts::default();
    let add = json!({ "action": "add", "host": "tablet" });
    let why = card_text_from(&add, &facts).unwrap_err();
    assert!(why.downcast_ref::<Refusal>().is_some(), "{why}");
    assert!(why.to_string().contains("look"), "{why}");

    let admin = Fake::new("laptop", &member("admin", "hub"));
    let tablet = Fake::new("tablet", NONE);
    let seen = look(&[&admin, &tablet], &facts);
    assert_eq!(seen["computers"][0]["state"], "in_a_circle");
    assert_eq!(seen["computers"][1]["state"], "not_in_a_circle");
    // A look runs one fixed command, walled off.
    assert_eq!(
        *tablet.ran.borrow(),
        vec![(argv(&["status", "--json", "--probe"]), true)]
    );

    let card = card_text_from(&add, &facts).unwrap().unwrap();
    assert!(card.contains("circle \"home\""), "{card}");
    assert!(card.contains("laptop lets it in"), "{card}");
    assert!(card.contains("read everything"), "{card}");
    assert!(card.contains("keeper"), "{card}");

    // A second circle beside the first is not offered.
    let create = json!({ "action": "create", "host": "tablet" });
    let why = card_text_from(&create, &facts).unwrap_err();
    assert!(why.to_string().contains("Use add"), "{why}");
}

#[test]
fn starting_a_circle_keeps_the_words_from_everything_but_the_owners_screen() {
    let facts = Facts::default();
    let store = words::Words::default();
    let laptop = Fake::new("laptop", NONE);
    look(&[&laptop], &facts);
    let args = json!({ "action": "create", "host": "laptop" });

    assert!(create(&laptop, &args, &facts, &store).is_err());
    assert_eq!(laptop.commands(), ["status"]);

    let reply = create(&laptop, &approved(args), &facts, &store).unwrap();
    for w in ["three", "seven", "eight\""] {
        assert!(!reply.to_string().contains(w), "{reply}");
    }
    assert_eq!(store.waiting().unwrap().computer, "laptop");
    assert_eq!(store.show().unwrap().len(), WORDS);
    assert!(store.done());
    assert!(store.waiting().is_none() && store.show().is_none());
    assert!(matches!(facts.of("laptop"), Some(State::In(_))));
}

#[test]
fn a_computer_is_let_in_without_any_code_reaching_the_model() {
    let facts = Facts::default();
    let admin = Fake::new("laptop", &member("admin", "hub"));
    let tablet = Fake::new("tablet", NONE);
    look(&[&admin, &tablet], &facts);
    let args = json!({ "action": "add", "host": "tablet" });
    assert!(add(&tablet, &admin, &args, &facts).is_err());

    let reply = add(&tablet, &admin, &approved(args), &facts).unwrap();
    assert!(!reply.to_string().contains("kib1-"), "{reply}");
    assert_eq!(reply["role"], "writer");
    assert_eq!(admin.commands(), ["status", "status", "invite", "sync"]);
    assert_eq!(
        tablet.commands(),
        ["status", "status", "request", "join", "sync", "status"]
    );

    // Joining starts no keeper and no loop on either computer.
    for link in [&admin, &tablet] {
        for (words, _) in link.ran.borrow().iter() {
            assert!(
                words[1] != "hub" && !words.iter().any(|w| w == "--every"),
                "{words:?}"
            );
        }
    }

    // A long code travels in pieces that join back to it, and the sealed line goes with it.
    let ran = tablet.ran.borrow();
    let join = &ran.iter().find(|(a, _)| a[1] == "join").unwrap().0;
    let hub = join.iter().position(|a| a == "--hub").unwrap();
    assert_eq!(join[hub + 1], "kib1-link-abcde-fghij");
    assert_eq!(join[2..hub].concat(), invite_code());
    assert!(join.iter().all(|a| a.len() <= 4096));
}

/// The host refuses a command word that looks like a secret, so a code must not.
#[test]
fn codes_pass_the_hosts_check_on_command_words() {
    for code in [request_code(), invite_code()] {
        for piece in pieces(&code) {
            assert!(!hq_core::redact::looks_like_credential(piece));
            assert_eq!(hq_core::redact::redact_secrets(piece), piece);
        }
    }
}

/// One computer in a circle, with the places its `status` reports.
fn seen_copy(road: &str, copies: &str, restore: &str) -> Value {
    let state = member("admin", road).replace(
        r#""devices""#,
        &format!(r#""copies":[{copies}]{restore},"devices""#),
    );
    let seen = look(&[&Fake::new("laptop", &state)], &Facts::default());
    seen["computers"][0]["copy"].clone()
}

const SENT: &str =
    r#""route":"folder","sent_ms":1,"unsent_records":0,"reach":"ok","waiting_pieces":0"#;

/// Audit HQ-11: being in a circle is not being backed up.
#[test]
fn a_circle_with_no_route_never_looks_backed_up() {
    for copy in [
        seen_copy("none", "", ""),
        // A build that cannot report places still says there is no route.
        look(
            &[&Fake::new("laptop", &member("admin", "none"))],
            &Facts::default(),
        )["computers"][0]["copy"]
            .clone(),
    ] {
        let said = copy["summary"].as_str().unwrap();
        assert!(said.starts_with("Not backed up"), "{copy}");
    }
}

#[test]
fn what_was_not_shown_is_said_to_be_unknown() {
    let old = &look(
        &[&Fake::new("laptop", &member("admin", "hub"))],
        &Facts::default(),
    )["computers"][0]["copy"];
    assert_eq!(old["places"], "unknown", "{old}");
    assert_eq!(old["restore_tested"], "unknown", "{old}");
    assert!(
        old["summary"].as_str().unwrap().starts_with("Unknown"),
        "{old}"
    );
}

#[test]
fn each_stage_of_a_copy_reads_differently() {
    let place = |fields: &str| {
        let copy = seen_copy("folder", &format!("{{{fields}}}"), "");
        let one = copy["places"][0].clone();
        (
            one["copying"].as_str().unwrap().to_string(),
            one["verified"].as_str().unwrap().to_string(),
            copy["summary"].as_str().unwrap().to_string(),
        )
    };
    let (copying, verified, said) = place(
        r#""route":"folder","sent_ms":1,"reach":"unreachable","why":"the folder is not there""#,
    );
    assert_eq!(
        (copying.as_str(), verified.as_str()),
        ("unreachable", "never")
    );
    assert!(said.starts_with("No copy can be confirmed"), "{said}");

    let (copying, _, said) =
        place(r#""route":"folder","unsent_records":4,"reach":"ok","waiting_pieces":0"#);
    assert_eq!(copying, "not_yet");
    assert!(said.starts_with("Not fully copied"), "{said}");

    let (copying, _, _) = place(r#""route":"folder","sent_ms":1,"reach":"ok","waiting_pieces":2"#);
    assert_eq!(copying, "behind");

    let (copying, verified, said) = place(SENT);
    assert_eq!(
        (copying.as_str(), verified.as_str()),
        ("up_to_date", "never")
    );
    assert!(said.contains("has not been read back"), "{said}");

    let (_, verified, said) = place(&format!(
        r#"{SENT},"checked_ms":1,"check_ok":false,"check_current":true"#
    ));
    assert_eq!(verified, "failed");
    assert!(said.starts_with("Do not count on"), "{said}");

    let (_, verified, _) = place(&format!(
        r#"{SENT},"checked_ms":1,"check_ok":true,"check_current":false"#
    ));
    assert_eq!(verified, "out_of_date");

    let (_, verified, said) = place(&format!(
        r#"{SENT},"checked_ms":1,"check_ok":true,"check_current":true"#
    ));
    assert_eq!(verified, "yes");
    assert!(said.contains("was read back"), "{said}");
    assert!(said.contains("restore-test"), "{said}");
    assert!(
        said.contains("cannot tell whether it is on another disk"),
        "{said}"
    );

    let tested = seen_copy(
        "folder",
        &format!(r#"{{{SENT},"checked_ms":1,"check_ok":true,"check_current":true}}"#),
        r#","restore_tested_ms":1"#,
    );
    assert!(
        !tested["summary"].as_str().unwrap().contains("restore-test"),
        "{tested}"
    );
    assert!(
        tested["restore_tested"].as_str().unwrap().ends_with("ago"),
        "{tested}"
    );
}

#[test]
fn the_card_says_when_the_keeper_did_not_answer() {
    let facts = Facts::default();
    let state = member("admin", "hub").replace(
        r#""devices""#,
        r#""copies":[{"route":"hub","reach":"unreachable"}],"devices""#,
    );
    let admin = Fake::new("laptop", &state);
    let tablet = Fake::new("tablet", NONE);
    look(&[&admin, &tablet], &facts);
    let card = card_text_from(&json!({ "action": "add", "host": "tablet" }), &facts)
        .unwrap()
        .unwrap();
    assert!(card.contains("did not answer"), "{card}");
}

/// A computer whose `kibiina` is the real program, with a home folder of its own. It applies the
/// two things a host does to a command: it refuses a word that looks like a secret, and it
/// redacts what is printed.
struct Real {
    name: &'static str,
    program: std::path::PathBuf,
    home: std::path::PathBuf,
}

impl Link for Real {
    fn name(&self) -> &str {
        self.name
    }

    fn run(
        &self,
        argv: &[String],
        _timeout_secs: u64,
        _walled: bool,
    ) -> Result<ExecOutcome, AgentHostError> {
        for word in argv {
            assert!(word.len() <= 4096);
            assert!(!hq_core::redact::looks_like_credential(word));
        }
        let out = std::process::Command::new(&self.program)
            .args(&argv[1..])
            .env("HOME", &self.home)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        Ok(ExecOutcome {
            program: self.program.display().to_string(),
            exit_code: out.status.code(),
            signal: None,
            timed_out: false,
            stdout: hq_core::redact::redact_secrets(&String::from_utf8_lossy(&out.stdout)),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
            truncated: false,
            duration_ms: 1,
        })
    }
}

/// Stops the keeper however the test ends.
struct Keeper(std::process::Child);

impl Drop for Keeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "needs the kibiina program: KIBIINA_BIN=<path> cargo test -p hq-tools --lib kibiina_circle -- --ignored"]
fn the_real_program_starts_a_circle_and_lets_a_second_computer_in() {
    let program = std::path::PathBuf::from(std::env::var("KIBIINA_BIN").expect("KIBIINA_BIN"));
    let dir = tempfile::tempdir().unwrap();
    let computer = |name: &'static str| {
        let home = dir.path().join(name);
        std::fs::create_dir_all(&home).unwrap();
        Real {
            name,
            program: program.clone(),
            home,
        }
    };
    let (laptop, tablet) = (computer("laptop"), computer("tablet"));
    let facts = Facts::default();
    let store = words::Words::default();

    let seen = look(&[&laptop, &tablet], &facts);
    assert_eq!(seen["computers"][0]["state"], "not_in_a_circle", "{seen}");
    let copy_of = |link: &Real| look(&[link], &Facts::default())["computers"][0]["copy"].clone();
    let summary_of = |link: &Real| copy_of(link)["summary"].as_str().unwrap().to_string();
    let args = approved(json!({ "action": "create", "host": "laptop" }));
    create(&laptop, &args, &facts, &store).unwrap();
    assert_eq!(store.show().unwrap().len(), WORDS);

    // In a circle with no route: not backed up.
    assert!(summary_of(&laptop).starts_with("Not backed up"));

    // The keeper the owner sets up by hand, on the admin's computer.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let listen = format!("127.0.0.1:{port}");
    let log = dir.path().join("keeper.log");
    let keeper = Keeper(
        std::process::Command::new(&program)
            .args(["hub", "--listen", &listen, "--plain"])
            .env("HOME", &laptop.home)
            .stdout(std::fs::File::create(&log).unwrap())
            .spawn()
            .unwrap(),
    );
    std::thread::sleep(Duration::from_secs(2));
    let line = std::fs::read_to_string(&log)
        .unwrap()
        .split_whitespace()
        .find(|w| w.ends_with(&listen) && w.contains("://"))
        .expect("the keeper prints its line")
        .to_string();
    let linked = std::process::Command::new(&program)
        .args(["link", &line])
        .env("HOME", &laptop.home)
        .output()
        .unwrap();
    assert!(linked.status.success(), "{linked:?}");

    look(&[&laptop, &tablet], &facts);
    let card = card_text_from(&json!({ "action": "add", "host": "tablet" }), &facts)
        .unwrap()
        .unwrap();
    assert!(card.contains("through its keeper"), "{card}");
    let args = approved(json!({ "action": "add", "host": "tablet" }));
    let reply = add(&tablet, &laptop, &args, &facts).unwrap();
    assert!(
        reply["tell_the_owner"]
            .as_str()
            .unwrap()
            .contains("records"),
        "{reply}"
    );
    let State::In(member) = state_of(&tablet) else {
        panic!("the tablet is not in the circle");
    };
    assert_eq!(member.role, "writer");
    assert_eq!(member.road, "hub");
    assert_eq!(member.devices.len(), 2, "{member:?}");

    // A made-up file goes from one computer to the other, byte for byte.
    let work = dir.path().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let body: Vec<u8> = (0..300_000u32).flat_map(|n| n.to_le_bytes()).collect();
    std::fs::write(work.join("synthetic.bin"), &body).unwrap();
    let must = |link: &Real, words: &[&str]| {
        let out = link.run(&argv(words), SLOW, false).unwrap();
        assert_eq!(out.exit_code, Some(0), "{words:?}: {}", out.stderr);
    };
    must(&laptop, &["keep", work.to_str().unwrap()]);
    let waiting = copy_of(&laptop);
    assert_ne!(waiting["places"][0]["copying"], "up_to_date", "{waiting}");
    must(&laptop, &["sync"]);
    let sent = copy_of(&laptop);
    assert_eq!(sent["places"][0]["copying"], "up_to_date", "{sent}");
    assert_eq!(sent["places"][0]["verified"], "never", "{sent}");
    must(&laptop, &["check-copy", "--yes"]);
    assert!(summary_of(&laptop).contains("was read back"));

    must(&tablet, &["sync"]);
    let got = dir.path().join("got");
    must(&tablet, &["fetch", got.to_str().unwrap(), "--yes"]);
    assert_eq!(std::fs::read(got.join("synthetic.bin")).unwrap(), body);

    // The keeper stops: configured, and said to be out of reach.
    drop(keeper);
    let gone = copy_of(&laptop);
    assert_eq!(gone["places"][0]["copying"], "unreachable", "{gone}");
    assert!(summary_of(&laptop).starts_with("No copy can be confirmed"));
}
