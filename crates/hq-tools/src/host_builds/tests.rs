use super::*;
use crate::agent_host::scripted::ScriptedHost;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

const NOW: i64 = 1_000_000;

fn own() -> Build {
    Build {
        version: "0.9.1-main.824".into(),
        git_sha: "aaaaaaa1111111".into(),
    }
}

fn row(host: &str, version: &str, sha: &str, reachable: bool) -> HostBuild {
    HostBuild {
        host: host.into(),
        version: version.into(),
        git_sha: sha.into(),
        reachable,
        checked_at: NOW - 60,
        answered_at: Some(NOW - 60),
        refused_at: None,
    }
}

#[test]
fn builds_read_as_the_channel_number_a_source_build_as_its_version() {
    assert_eq!(short("0.9.1-main.824", "aaaaaaa1111111"), "main.824");
    assert_eq!(short("0.9.1", "aaaaaaa1111111"), "0.9.1");
    assert_eq!(short("", "aaaaaaa1111111"), "aaaaaaa");
    assert_eq!(short("", ""), "unknown");
}

#[test]
fn nothing_is_said_when_every_host_answers_on_hqs_own_build() {
    let rows = [
        row("mac", "0.9.1-main.824", "aaaaaaa1111111", true),
        row("native", "0.9.1-main.824", "aaaaaaa1", true),
    ];
    assert_eq!(line(&rows, &own(), NOW), None);
    assert_eq!(line(&[], &own(), NOW), None);
}

#[test]
fn a_host_behind_is_named_with_its_build_and_how_to_update_it() {
    let rows = [
        row("mac", "0.9.1-main.821", "ccccccc3333333", true),
        row("office", "0.9.1-main.824", "aaaaaaa1111111", true),
    ];
    let said = line(&rows, &own(), NOW).unwrap();
    assert_eq!(
        said,
        "Builds: HQ main.824 \u{b7} mac main.821 (behind) \u{b7} office main.824. A host that is behind can be updated with host_update."
    );
}

#[test]
fn ahead_and_unordered_differences_are_told_apart() {
    let ahead = [row("mac", "0.9.1-main.830", "ddddddd4444444", true)];
    assert!(
        line(&ahead, &own(), NOW)
            .unwrap()
            .contains("mac main.830 (ahead)")
    );
    // A source build has no order against a release: it is only different.
    let source = [row("mac", "0.9.1", "eeeeeee5555555", true)];
    let said = line(&source, &own(), NOW).unwrap();
    assert!(said.contains("mac 0.9.1 (different build)"), "{said}");
    assert!(!said.contains("host_update"), "{said}");
    // The same release number with another commit is a different build, not a mismatch of versions.
    let rebuilt = [row("mac", "0.9.1-main.824", "fffffff6666666", true)];
    assert!(
        line(&rebuilt, &own(), NOW)
            .unwrap()
            .contains("(different build)")
    );
}

#[test]
fn a_host_too_old_to_name_its_commit_is_compared_by_version() {
    let same = [row("mac", "0.9.1-main.824", "", true)];
    assert_eq!(line(&same, &own(), NOW), None);
    let behind = [row("mac", "0.9.1-main.790", "", true)];
    assert!(
        line(&behind, &own(), NOW)
            .unwrap()
            .contains("mac main.790 (behind)")
    );
}

#[test]
fn a_host_not_answering_is_said_with_what_it_last_ran() {
    let mut mac = row("mac", "0.9.1-main.821", "ccccccc3333333", false);
    mac.checked_at = NOW - 30;
    let said = line(&[mac], &own(), NOW).unwrap();
    assert!(
        said.contains("mac not answering (last ran main.821)"),
        "{said}"
    );
    assert!(!said.contains("host_update"));
    let mut never = row("office", "", "", false);
    never.answered_at = None;
    assert!(
        line(&[never], &own(), NOW)
            .unwrap()
            .contains("office not answering")
    );
}

#[test]
fn old_looks_and_long_gone_hosts_are_not_repeated() {
    let mut stale = row("mac", "0.9.1-main.821", "ccccccc3333333", true);
    stale.checked_at = NOW - 2 * 60 * 60;
    assert_eq!(line(&[stale], &own(), NOW), None);
    let mut gone = row("mac", "0.9.1-main.821", "ccccccc3333333", false);
    gone.answered_at = Some(NOW - 8 * 24 * 60 * 60);
    assert_eq!(line(&[gone], &own(), NOW), None);
}

#[test]
fn the_local_host_is_named_for_what_it_is() {
    let rows = [row("native", "0.9.1-main.790", "", true)];
    assert!(
        line(&rows, &own(), NOW)
            .unwrap()
            .contains("this computer's host main.790 (behind)")
    );
}

#[test]
fn the_line_is_one_short_line() {
    let rows = [
        row("mac", "0.9.1-main.821", "ccccccc3333333", true),
        row("office", "0.9.1-main.790", "", false),
    ];
    let said = line(&rows, &own(), NOW).unwrap();
    assert!(!said.contains('\n') && said.chars().count() < 200, "{said}");
    assert!(!said.contains('\u{2014}'));
}

#[test]
fn a_status_reply_gives_the_build_and_an_older_one_only_its_version() {
    assert_eq!(
        reading_of(&json!({ "host_version": "0.9.1-main.7", "build_sha": "abcdef1234" })),
        Reading::Build(Build {
            version: "0.9.1-main.7".into(),
            git_sha: "abcdef1234".into()
        })
    );
    assert_eq!(
        reading_of(&json!({ "host_version": "0.9.1-main.7" })),
        Reading::VersionOnly("0.9.1-main.7".into())
    );
}

/// A host script that answers `status` with a version line, or fails when `down` exists.
struct Fake {
    dir: tempfile::TempDir,
}

impl Fake {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let script = "#!/bin/sh\nd=\"$(dirname \"$0\")\"\nif [ -e \"$d/down\" ]; then echo '{\"error\":{\"code\":\"gone\",\"message\":\"offline\"}}' >&2; exit 1; fi\necho 'version: 0.9.1-main.790'\n";
        let path = dir.path().join("host");
        std::fs::write(&path, script).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        Self { dir }
    }
    fn host(&self, name: &str) -> Host {
        Arc::new(
            ScriptedHost::new(self.dir.path().join("host"))
                .named(name)
                .with_command_timeout(Duration::from_secs(10)),
        )
    }
}

#[test]
fn a_host_that_cannot_answer_the_new_question_still_gives_its_version() {
    let fake = Fake::new();
    assert_eq!(
        read(&fake.host("mac")),
        Reading::VersionOnly("0.9.1-main.790".into())
    );
    std::fs::write(fake.dir.path().join("down"), "").unwrap();
    assert_eq!(read(&fake.host("mac")), Reading::Silent);
}

#[test]
fn a_refresh_records_every_host_and_forgets_the_ones_no_longer_configured() {
    let db = Database::open_memory().unwrap();
    host_builds::note_answered(&db, "removed", "1", "", 1).unwrap();
    let up = Fake::new();
    let down = Fake::new();
    std::fs::write(down.dir.path().join("down"), "").unwrap();
    refresh(&db, vec![up.host("mac"), down.host("office")]);
    let rows = host_builds::list(&db).unwrap();
    let names: Vec<_> = rows
        .iter()
        .map(|r| (r.host.as_str(), r.reachable))
        .collect();
    assert_eq!(names, [("mac", true), ("office", false)]);
    assert_eq!(rows[0].version, "0.9.1-main.790");
}

#[test]
fn the_turn_line_reads_the_table_and_says_nothing_with_no_hosts() {
    let db = Database::open_memory().unwrap();
    assert_eq!(context_line(&db), None);
}
