//! Opening the Lockbox after a stop, letting somebody use an item, and switching an item on are the
//! owner's alone. No tool a model can call, no MCP path and no agent code names what does it, and
//! only the files listed here put a value on a request. A later change that wants more has to edit
//! this list first and say why in review.

use std::path::{Path, PathBuf};

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

fn is_test(path: &Path) -> bool {
    let p = path.to_string_lossy();
    p.contains("/tests/") || p.ends_with("tests.rs")
}

/// Files outside `hq-lockbox` that name the Lockbox, with their text.
fn users() -> Vec<(String, String)> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    for krate in std::fs::read_dir(&crates).unwrap().flatten() {
        let src = krate.path().join("src");
        if src.is_dir() && krate.file_name() != "hq-lockbox" {
            rust_files(&src, &mut files);
        }
    }
    files
        .into_iter()
        .filter(|p| !is_test(p))
        .map(|p| {
            let text = std::fs::read_to_string(&p).unwrap();
            let name = p.strip_prefix(&crates).unwrap().display().to_string();
            (name, text)
        })
        .filter(|(_, t)| t.contains("hq_lockbox"))
        .collect()
}

#[test]
fn only_the_owners_doors_open_allow_or_switch_on() {
    const DOORS: &[&str] = &[
        "hq-web/src/lockbox_api.rs",
        "hq-cli/src/commands/lockbox.rs",
        // Turns the owner's signed yes on a card into the permission it was for. The next test holds
        // it to that.
        "hq-tools/src/lockbox/door.rs",
    ];
    let found: Vec<_> = users()
        .into_iter()
        .filter(|(p, t)| {
            !DOORS.contains(&p.as_str())
                && [".unfreeze(", ".allow(", ".set_on("]
                    .iter()
                    .any(|w| t.contains(w))
        })
        .map(|(p, _)| p)
        .collect();
    assert!(found.is_empty(), "{found:?}");
}

fn text_of(file: &str) -> String {
    let found = users().into_iter().find(|(p, _)| p == file);
    found.unwrap().1
}

/// `wanted` stands in the `within` bytes before the one place that says `word`.
fn right_above(text: &str, word: &str, wanted: &str, within: usize) -> bool {
    assert_eq!(text.matches(word).count(), 1, "{word}");
    let at = text.find(word).unwrap();
    text[..at].rfind(wanted).is_some_and(|c| at - c < within)
}

#[test]
fn the_card_gives_a_permission_only_for_a_signed_yes() {
    let door = text_of("hq-tools/src/lockbox/door.rs");
    assert!(!door.contains(".unfreeze(") && !door.contains(".set_on("));
    // A yes is said in one place, and the signature is the condition right above it.
    let signed = "if unspent && value_items::is_signed_approval(db, key)? {";
    assert!(right_above(&door, "Ok(Some(Answer::Yes))", signed, 100));
    // The permission is written only for that yes.
    let yes = "match standing(db, &key)? {\n        Some(Answer::Yes) => {";
    assert!(right_above(&door, ".allow(", yes, 200));
}

/// A test run's yes opens a login for that run alone: it is read again right above, and it is never
/// turned into a permission.
#[test]
fn a_test_run_opens_a_login_only_on_its_own_signed_yes() {
    let run = text_of("hq-tools/src/lockbox/door/test_run.rs");
    let yes = "if standing(db, &run.key(who))? != Some(Answer::Yes) {\n        bail!(";
    assert!(right_above(&run, ".open_approved(", yes, 250));
    for word in [".allow(", ".unfreeze(", ".set_on(", "Ok(Answer::Yes)"] {
        assert!(!run.contains(word), "{word}");
    }
}

/// Every file of the workspace, tests aside, that has one of `words` in it.
fn files_that_say(words: &[&str]) -> Vec<String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    let mut naming: Vec<String> = files
        .iter()
        .filter(|p| !is_test(p))
        .filter(|p| {
            let text = std::fs::read_to_string(p).unwrap();
            words.iter().any(|w| text.contains(w))
        })
        .map(|p| p.strip_prefix(&crates).unwrap().display().to_string())
        .collect();
    naming.sort();
    naming
}

/// A value leaves a file only on the owner's signed yes to that move, read again right above, and
/// nothing else asks a computer for one.
#[test]
fn a_file_gives_up_a_value_only_on_a_signed_yes() {
    let door = text_of("hq-tools/src/lockbox/door/from_file.rs");
    let yes = "if standing(db, &key)? != Some(Answer::Yes) {\n        bail!(";
    let store = &door[..door.find("pub(crate) struct Clean").unwrap()];
    assert!(right_above(store, "fetch()?", yes, 200));
    for word in [".allow(", ".unfreeze(", ".set_on(", "Ok(Answer::Yes)"] {
        assert!(!door.contains(word), "{word}");
    }
    assert_eq!(
        files_that_say(&["\"host.credential_take\"", "from_file::store("]),
        [
            "hq-host/src/credential_intake.rs",
            "hq-host/src/gate.rs",
            "hq-host/src/server.rs",
            "hq-tools/src/agent_host/native.rs",
            // Never asks for one: it refuses the call over a link that is not quantum safe.
            "hq-tools/src/agent_host/native/private_link.rs",
            "hq-tools/src/credential_move.rs",
        ]
    );
}

/// A value goes out of a file only on a signed yes of its own, and only once the Lockbox was seen to
/// hold exactly that value. Nothing else asks a computer to do it.
#[test]
fn a_file_loses_a_value_only_on_a_signed_yes_and_when_the_lockbox_holds_it() {
    let door = text_of("hq-tools/src/lockbox/door/from_file.rs");
    let clean = &door[door.find("pub(crate) fn clean<T>(").unwrap()..];
    let yes = "if standing(db, &key)? != Some(Answer::Yes) {\n        bail!(";
    assert!(right_above(clean, "fetch()?", yes, 200));
    let holds = "if !lockbox.holds(&clean.item.name, who, &value)? {\n        bail!(";
    assert!(right_above(clean, "\n    remove()\n", holds, 300));
    assert_eq!(
        files_that_say(&["\"host.credential_clean\"", "from_file::clean("]),
        [
            "hq-host/src/credential_intake.rs",
            "hq-host/src/credential_intake/clean.rs",
            "hq-host/src/gate.rs",
            "hq-host/src/server.rs",
            "hq-lease/src/fence.rs",
            "hq-tools/src/agent_host/native.rs",
            "hq-tools/src/credential_move.rs",
        ]
    );
    // Whether an item holds a value would answer a guess, so nobody else may ask.
    assert_eq!(
        files_that_say(&["lockbox.holds("]),
        ["hq-tools/src/lockbox/door/from_file.rs"]
    );
}

/// Which files hold a password is a map for a thief: only the tool, which gives it to HQ's own chat
/// alone, and the watch, which says a number, ask for it.
#[test]
fn a_scan_of_folders_is_for_the_owners_chat_and_watch() {
    assert_eq!(
        files_that_say(&[
            "\"host.credential_sweep\"",
            "sweep::sweep(name",
            "credential_move::sweep::"
        ]),
        [
            "hq-host/src/credential_intake.rs",
            "hq-host/src/credential_intake/sweep.rs",
            "hq-host/src/gate.rs",
            "hq-host/src/server.rs",
            "hq-tools/src/agent_host/native.rs",
            "hq-tools/src/credential_move/sweep.rs",
            "hq-tools/src/watcher/look.rs",
        ]
    );
    let tool = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../hq-tools/src/credential_move.rs"),
    )
    .unwrap();
    let refused = "Call::Sweep { .. } if !self.in_chat => bail!(NOT_OUTSIDE),";
    assert!(right_above(&tool, "sweep::sweep(", refused, 200));
    // Who the tool is for is set where it is built.
    assert_eq!(
        files_that_say(&["LockboxFromFileTool::for_chat"]),
        ["hq-tool-catalogue/src/groups.rs"]
    );
}

/// Opening without a permission is for a call or a test run the owner has approved, and a pass is the
/// only thing that leaves: each is named only here.
#[test]
fn opening_on_a_yes_and_lending_a_pass_have_their_own_doors() {
    let naming = |word: &str| -> Vec<String> {
        let mut out: Vec<_> = users()
            .into_iter()
            .filter(|(_, t)| t.contains(word))
            .map(|(p, _)| p)
            .collect();
        out.sort();
        out
    };
    assert_eq!(
        naming(".open_approved("),
        [
            "hq-tools/src/lockbox/door.rs",
            "hq-tools/src/lockbox/door/test_run.rs"
        ]
    );
    // Narrowing gives nothing, but it does take away: only a change of a connection's access does it.
    assert_eq!(
        naming(".narrow_grants("),
        ["hq-tools/src/lockbox/door/levels.rs"]
    );
    assert_eq!(
        naming("looking_pass("),
        [
            "hq-tools/src/google/lend.rs",
            "hq-tools/src/google/sign_in.rs"
        ]
    );
    // Whose a website login is, and bringing logins in, are for the owner's own screens.
    for word in [".accounts_for_owner(", "read_export("] {
        assert_eq!(
            naming(word),
            [
                "hq-cli/src/commands/lockbox.rs",
                "hq-web/src/lockbox_api.rs"
            ],
            "{word}"
        );
    }
    assert_eq!(
        naming("lend::to_"),
        [
            "hq-cli/src/commands/lockbox_run.rs",
            "hq-web/src/lockbox_pass.rs"
        ]
    );
}

/// Sent text is the one thing kept here that comes back out, and only to the owner's page.
#[test]
fn sent_text_is_read_only_by_the_owners_page() {
    let reading: Vec<_> = users()
        .into_iter()
        .filter(|(_, t)| t.contains(".sent()"))
        .map(|(p, _)| p)
        .collect();
    assert_eq!(reading, ["hq-web/src/sent_api.rs"]);
}

#[test]
fn values_are_opened_only_where_they_are_put_on_a_request() {
    const SENDERS: &[&str] = &[
        // Asks the door for a caller from outside, and hands what it opens to `remote_mcp`.
        "hq-tool-catalogue/src/keeper.rs",
        // The owner's GitHub: the `github` tool puts its pass on a request, and `account` renews
        // it and signs as the App for HQ's own repository passes.
        "hq-tools/src/github_user/account.rs",
        "hq-tools/src/github_user/api_tool.rs",
        "hq-tools/src/google/mod.rs",
        "hq-tools/src/google/lend.rs",
        "hq-tools/src/google/sign_in.rs",
        "hq-tools/src/lockbox.rs",
        "hq-tools/src/lockbox/door.rs",
        // Says how far a caller may go, and how far a call goes. Neither opens anything.
        "hq-tools/src/lockbox/door/levels.rs",
        "hq-tools-web/src/remote_mcp/marks.rs",
        "hq-tools-web/src/remote_mcp.rs",
        "hq-tools-web/src/remote_mcp/sign_in.rs",
        // Lends a website login to the computer that types it, for one call or one test.
        "hq-tools/src/lockbox/logins.rs",
    ];
    let mut found: Vec<_> = users()
        .into_iter()
        .filter(|(_, t)| t.contains("Access::"))
        .map(|(p, _)| p)
        .collect();
    found.sort();
    let mut expected = SENDERS.to_vec();
    expected.sort();
    assert_eq!(found, expected);
}

/// Signing in puts something in the Lockbox and turns it on, so only the owner's screen begins it.
#[test]
fn only_the_owners_screens_begin_a_sign_in() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    let texts: Vec<(String, String)> = files
        .iter()
        .filter(|p| !is_test(p))
        .map(|p| {
            let name = p.strip_prefix(&crates).unwrap().display().to_string();
            (name, std::fs::read_to_string(p).unwrap())
        })
        .collect();
    for (word, screen) in [
        ("google::sign_in::{", "hq-web/src/google_connect_api.rs"),
        ("remote_mcp::sign_in::{", "hq-web/src/tool_connect_api.rs"),
        ("    SignedInServer, ", "hq-web/src/tool_connect_api.rs"),
    ] {
        let found: Vec<_> = texts
            .iter()
            .filter(|(_, t)| t.contains(word))
            .map(|(p, _)| p.as_str())
            .collect();
        assert_eq!(found, [screen], "{word}");
    }
}

#[test]
fn no_tool_or_agent_names_the_owners_screen() {
    for (path, text) in users() {
        let owner_side = path.starts_with("hq-web/") || path.starts_with("hq-cli/");
        assert!(
            owner_side || !(text.contains("api/lockbox") || text.contains("lockbox_api")),
            "{path}"
        );
    }
}

/// "Sign in" on a login types it with no model asking, so only the owner's screen starts one.
#[test]
fn only_the_owners_screen_signs_in_from_the_lockbox() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    let found: Vec<String> = files
        .iter()
        .filter(|p| !is_test(p))
        .filter(|p| {
            let text = std::fs::read_to_string(p).unwrap();
            text.contains("owner_sign_in::begin") || text.contains("owner_sign_in::{")
        })
        .map(|p| p.strip_prefix(&crates).unwrap().display().to_string())
        .collect();
    assert_eq!(found, ["hq-web/src/lockbox_sign_in_api.rs"]);
}
