use super::*;
use hq_core::charter::{Charter, Fields, Scope};

const SESSION: &str = "hs-grant";

fn setup(classes: Option<Vec<Class>>, drive: bool) -> Database {
    let db = Database::open_memory().unwrap();
    db.with_conn(|c| {
        registry::insert(
            c,
            &registry::NewSession {
                id: SESSION,
                harness: "codex",
                label: "",
                cwd: "/work/app",
                mission_id: None,
                placement: registry::Placement {
                    host: "local",
                    agent_name: SESSION,
                    workspace_id: "w",
                    pane_id: "p",
                },
                purpose: None,
            },
        )?;
        registry::watch_from_chat(c, SESSION, "t1", drive)
    })
    .unwrap();
    let charter = Charter::from_fields(Fields {
        goal: "Ship the app change",
        scope: Scope {
            hosts: vec![],
            folders: vec!["/work/app".into()],
            repos: vec!["acme/app".into()],
            tasks: vec![],
        },
        classes,
        ..Fields::default()
    })
    .unwrap();
    hq_db::charters::create(&db, "web:t1", &charter, chrono::Utc::now().timestamp()).unwrap();
    db
}

fn req(capability: Capability, resource: &str) -> GrantRequest {
    GrantRequest {
        capability,
        resource: resource.into(),
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

#[test]
fn a_path_inside_a_charter_folder_is_covered_and_logged() {
    let db = setup(None, true);
    for cap in [Capability::FsRead, Capability::FsWrite] {
        assert!(covers(
            &db,
            SESSION,
            &req(cap, "/work/app/build/out"),
            now()
        ));
    }
    let row = hq_db::charters::active_for_scope(&db, "web:t1", now())
        .unwrap()
        .unwrap();
    let brief = hq_db::charters::log(&db, &row.id, 10).unwrap();
    assert!(
        brief
            .iter()
            .any(|a| a.class == "grants" && a.verdict == "covered"),
        "{brief:?}"
    );
}

#[test]
fn nothing_else_is_covered() {
    let db = setup(None, true);
    // Another folder, a sibling that only shares a prefix, a way out with `..`.
    for path in ["/work/other/x", "/work/application/x", "/work/app/../other"] {
        assert!(
            !covers(&db, SESSION, &req(Capability::FsWrite, path), now()),
            "{path}"
        );
    }
    // A port or a host is not a folder.
    assert!(!covers(
        &db,
        SESSION,
        &req(Capability::Loopback, "5037"),
        now()
    ));
    assert!(!covers(
        &db,
        SESSION,
        &req(Capability::Egress, "example.org:443"),
        now()
    ));
}

#[test]
fn a_charter_without_the_class_or_a_helper_the_chat_does_not_drive_covers_nothing() {
    let db = setup(Some(vec![Class::Publish]), true);
    assert!(!covers(
        &db,
        SESSION,
        &req(Capability::FsWrite, "/work/app/x"),
        now()
    ));
    let db = setup(None, false);
    assert!(!covers(
        &db,
        SESSION,
        &req(Capability::FsWrite, "/work/app/x"),
        now()
    ));
    // A session nobody knows.
    assert!(!covers(
        &db,
        "hs-nobody",
        &req(Capability::FsWrite, "/work/app/x"),
        now()
    ));
}

#[test]
fn an_ended_charter_covers_nothing() {
    let db = setup(None, true);
    let row = hq_db::charters::active_for_scope(&db, "web:t1", now())
        .unwrap()
        .unwrap();
    assert!(covers(
        &db,
        SESSION,
        &req(Capability::FsWrite, "/work/app/x"),
        now()
    ));
    assert!(!covers(
        &db,
        SESSION,
        &req(Capability::FsWrite, "/work/app/x"),
        row.ends_at + 1
    ));
}
