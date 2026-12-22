use std::sync::Arc;

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use hq_core::intake::{Item, Landing, NoteDraft, Plan, Proposal, Source, fingerprint};
use hq_db::Database;
use hq_db::tasks as t;
use hq_vault::VaultClient;

use super::*;

const DOC: &str = "docid-0123456789abcdef";

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, 9, 15, 0, 0).unwrap()
}

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 1, 9).unwrap()
}

struct Env {
    _dir: tempfile::TempDir,
    db: Arc<Database>,
    vault: Arc<VaultClient>,
    router: Router,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let db = Arc::new(Database::open(&dir.path().join("_data").join("vault.db")).unwrap());
    let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
    let router = Router::new(db.clone(), vault.clone());
    Env {
        _dir: dir,
        db,
        vault,
        router,
    }
}

fn meeting(source: Source, id: &str) -> Item {
    Item {
        source,
        account: "work".into(),
        external_id: id.into(),
        fingerprint: Some(fingerprint("Acme review", day())),
        finance: false,
        plan: Plan::Land(Landing {
            note: Some(NoteDraft {
                folder: "Notebooks/Meetings".into(),
                date: day(),
                title: "Acme review".into(),
                source_ref: DOC.into(),
                frontmatter: vec![("type".into(), "meeting".into())],
                body: "## Summary\n\nPrices.\n".into(),
            }),
            proposals: vec![Proposal {
                title: "Send the quote".into(),
                description: "From the review.".into(),
                due: day().succ_opt(),
                start: None,
                initiative_hint: Some("Acme review".into()),
                external_id: format!("meet:{DOC}:1"),
                link: Some(("doc".into(), DOC.into())),
            }],
        }),
    }
}

fn held(env: &Env) -> Vec<t::Task> {
    env.db
        .with_conn(|c| {
            t::list_tasks(
                c,
                &t::TaskFilter {
                    tag: Some(t::TAG_PROPOSED.into()),
                    ..Default::default()
                },
            )
        })
        .unwrap()
}

#[test]
fn a_meeting_lands_as_a_note_and_a_held_task() {
    let env = env();
    let landed = env
        .router
        .land(&meeting(Source::GeminiNotes, DOC), now())
        .unwrap();
    let Landed::Filed { note, proposed } = landed else {
        panic!("{landed:?}");
    };
    let note = note.unwrap();
    assert_eq!(note, "Notebooks/Meetings/2026-01-09 - Acme review.md");
    assert_eq!(proposed.len(), 1);

    let task = held(&env).remove(0);
    assert_eq!(task.hold.as_deref(), Some(t::HOLD_PROPOSED));
    assert_eq!(task.due_date.as_deref(), Some("2026-01-10"));
    assert_eq!(task.assignees, ["owner"]);
    env.db
        .with_conn(|c| {
            assert!(t::is_origin_tainted(c, &task.id)?);
            let kinds: Vec<String> = t::list_task_links(c, &task.id)?
                .into_iter()
                .map(|l| l.kind)
                .collect();
            assert!(kinds.contains(&"vault_note".to_string()), "{kinds:?}");
            assert!(kinds.contains(&"doc".to_string()), "{kinds:?}");
            let raw = std::fs::read_to_string(env.vault.vault_path().join(&note))?;
            let hash = hq_db::search::content_hash(&raw);
            let by = hq_db::provenance::current(c, &note, &hash)?.expect("recorded");
            assert_eq!(by.source_kind, hq_db::provenance::SourceKind::Imported);
            Ok(())
        })
        .unwrap();
}

#[test]
fn accepting_a_proposal_takes_its_tag_off() {
    let env = env();
    env.router
        .land(&meeting(Source::GeminiNotes, DOC), now())
        .unwrap();
    let task = held(&env).remove(0);
    env.db
        .with_conn(|c| t::lift_holds(c, std::slice::from_ref(&task.id), "owner"))
        .unwrap();
    assert!(held(&env).is_empty());
    let after = env
        .db
        .with_conn(|c| t::get_task(c, &task.id))
        .unwrap()
        .unwrap();
    assert_eq!(after.hold, None);
}

#[test]
fn nothing_lands_twice_from_one_source_or_another() {
    let env = env();
    env.router
        .land(&meeting(Source::GeminiNotes, DOC), now())
        .unwrap();
    assert_eq!(
        env.router
            .land(&meeting(Source::GeminiNotes, DOC), now())
            .unwrap(),
        Landed::Duplicate
    );
    // The same meeting seen as a mail: one note, one task.
    let by_mail = env
        .router
        .land(&meeting(Source::Gmail, "msg-1"), now())
        .unwrap();
    assert!(matches!(by_mail, Landed::Merged(_)), "{by_mail:?}");
    assert_eq!(
        env.vault
            .list_notes_recursive("Notebooks/Meetings")
            .unwrap()
            .len(),
        1
    );
    assert_eq!(held(&env).len(), 1);
}

#[test]
fn a_note_the_vault_already_holds_is_left_as_it_is() {
    for (name, body) in [
        ("2026-01-09 - ACME Review.md", "my own words\n".to_string()),
        ("2026-01-08 - Pricing.md", format!("Notes doc: {DOC}\n")),
    ] {
        let env = env();
        let rel = format!("Notebooks/Meetings/{name}");
        let path = env.vault.vault_path().join(&rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &body).unwrap();

        let landed = env
            .router
            .land(&meeting(Source::GeminiNotes, DOC), now())
            .unwrap();
        assert!(
            matches!(&landed, Landed::Filed { note: Some(n), .. } if *n == rel),
            "{landed:?}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), body);
    }
}

#[test]
fn money_never_lands_outside_a_local_folder() {
    let env = env();
    let mut item = meeting(Source::Gmail, "msg-2");
    item.finance = true;
    assert_eq!(
        env.router.land(&item, now()).unwrap(),
        Landed::Skipped("finance".into())
    );
    assert!(held(&env).is_empty());
    let row = env
        .db
        .with_conn(|c| hq_db::intake::get(c, "gmail", "work", "msg-2"))
        .unwrap()
        .unwrap();
    assert_eq!(row.privacy, "local_only");
}

struct Fake {
    ready: bool,
}

#[async_trait]
impl Adapter for Fake {
    fn source(&self) -> Source {
        Source::GeminiNotes
    }
    fn account(&self) -> &str {
        "work"
    }
    async fn list_changes(&self, _cursor: Option<&str>) -> anyhow::Result<Changes> {
        Ok(Changes {
            refs: vec![DOC.into()],
            cursor: Some("next".into()),
        })
    }
    async fn fetch(&self, reference: &str) -> anyhow::Result<Option<Item>> {
        Ok(self.ready.then(|| meeting(Source::GeminiNotes, reference)))
    }
}

#[tokio::test]
async fn a_run_waits_for_what_is_not_ready_and_lands_it_once() {
    let env = env();
    let cursor = |env: &Env| {
        env.db
            .with_conn(|c| hq_db::intake::cursor(c, "gemini_notes", "work"))
            .unwrap()
    };
    let first = run(&env.router, &Fake { ready: false }, now())
        .await
        .unwrap();
    assert_eq!(first.waiting, 1);
    assert_eq!(cursor(&env), None);

    let second = run(&env.router, &Fake { ready: true }, now())
        .await
        .unwrap();
    assert_eq!((second.landed, second.proposed), (1, 1));
    assert_eq!(cursor(&env).as_deref(), Some("next"));

    let third = run(&env.router, &Fake { ready: true }, now())
        .await
        .unwrap();
    assert_eq!(third, Report::default());
}
