//! What the owner's tap does. Called only from the owner's answer routes (the Inbox item and the
//! Decision Desk), never from a tool: `crates/hq-web/tests` and `handoff_stays_with_the_owner`
//! below keep the tool from reaching it.
//!
//! The claim comes first: the handoff is settled as applied before any file moves, so a second tap
//! (or a second device) finds nothing to do and cannot trash the note the first tap just filed. If
//! the work then fails the handoff goes back to staged with the reason, and nothing is lost.

use std::sync::Arc;

use anyhow::{Result, bail};
use hq_core::handoff::State;
use hq_db::Database;
use hq_db::handoffs::{self, Handoff};
use hq_vault::VaultClient;

/// What a tap did, in words the owner reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub state: State,
    pub line: String,
}

/// Why a tap changed nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// No such handoff.
    Unknown,
    /// Already decided; the state says how.
    Settled(State),
    /// The work failed and the handoff is staged again. The reason is for the owner.
    Failed(String),
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refused::Unknown => f.write_str("there is no such handoff"),
            Refused::Settled(s) => write!(f, "this was already decided ({})", s.as_str()),
            Refused::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Refused {}

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

fn load(db: &Database, id: &str) -> Result<Handoff, Refused> {
    let id = id.to_string();
    match db.with_conn(|c| handoffs::get(c, &id)) {
        Ok(Some(h)) if h.state == State::Staged => Ok(h),
        Ok(Some(h)) => Err(Refused::Settled(h.state)),
        Ok(None) => Err(Refused::Unknown),
        Err(e) => Err(Refused::Failed(format!("could not read the handoff: {e}"))),
    }
}

/// The owner said yes: do what the kind's tap does.
pub async fn apply(
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    id: &str,
) -> Result<Outcome, Refused> {
    apply_with(vault, db, id, &super::email::GwsDrafts).await
}

/// [`apply`] with the mailbox named, so a test can use a recorder instead of `gws`.
pub async fn apply_with(
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    id: &str,
    drafts: &dyn super::email::Drafts,
) -> Result<Outcome, Refused> {
    let h = load(&db, id)?;
    // Claim it before anything moves.
    let claimed = {
        let (db, id) = (db.clone(), h.id.clone());
        db.with_conn(|c| handoffs::settle(c, &id, State::Applied, "applying", now()))
            .map_err(|e| Refused::Failed(format!("could not record the answer: {e}")))?
    };
    if !claimed {
        return Err(load(&db, id).err().unwrap_or(Refused::Unknown));
    }
    match run(vault, db.clone(), &h, drafts).await {
        Ok(line) => {
            let (id, l) = (h.id.clone(), line.clone());
            let _ = db.with_conn(|c| handoffs::set_result(c, &id, &l));
            Ok(Outcome {
                state: State::Applied,
                line,
            })
        }
        Err(e) => {
            let why = format!("Nothing was changed: {e}");
            let (id, w) = (h.id.clone(), why.clone());
            let _ = db.with_conn(|c| handoffs::reopen(c, &id, &w));
            Err(Refused::Failed(why))
        }
    }
}

/// The owner said no. The staged note stays where it is.
pub fn discard(db: &Database, id: &str) -> Result<Outcome, Refused> {
    let h = load(db, id)?;
    let line = "Not kept. The staged note was left where it is.".to_string();
    let (hid, l) = (h.id.clone(), line.clone());
    match db.with_conn(|c| handoffs::settle(c, &hid, State::Discarded, &l, now())) {
        Ok(true) => Ok(Outcome {
            state: State::Discarded,
            line,
        }),
        Ok(false) => Err(load(db, id).err().unwrap_or(Refused::Unknown)),
        Err(e) => Err(Refused::Failed(format!("could not record the answer: {e}"))),
    }
}

async fn run(
    vault: Arc<VaultClient>,
    db: Arc<Database>,
    h: &Handoff,
    drafts: &dyn super::email::Drafts,
) -> Result<String> {
    if h.kind.is_email() {
        return super::email::save_draft(h, drafts).await;
    }
    if !h.kind.is_note() {
        bail!("this kind of handoff cannot be applied here");
    }
    let Some(staged) = h.staged_path.clone() else {
        bail!("it has no staged note");
    };
    if !vault.note_exists(&staged) {
        bail!("the staged note {staged} is gone");
    }
    let Some(target) = h.target_path.clone() else {
        return Ok(format!("Marked as reviewed. The note stays at {staged}."));
    };
    let mut trashed: Option<String> = None;
    if h.replace_target {
        if !vault.note_exists(&target) {
            bail!("the note to replace, {target}, is gone");
        }
        trashed = Some(
            crate::vault_reorg::trash_and_forget(vault.clone(), Some(db.clone()), &target, true)
                .await?,
        );
    }
    let moved = crate::vault_reorg::move_note_value(
        vault.clone(),
        Some(db.clone()),
        &staged,
        &target,
        false,
    )
    .await;
    if let Err(e) = moved {
        // Put the old note back so a failed replace loses nothing.
        if let Some(t) = &trashed {
            let (v, t) = (vault.clone(), t.clone());
            let _ = tokio::task::spawn_blocking(move || v.restore_note(&t)).await;
        }
        return Err(e);
    }
    Ok(match trashed {
        Some(t) => format!("Replaced {target}. The old note is in the trash at {t}."),
        None => format!("Filed at {target}."),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::handoff::Kind;
    use hq_db::handoffs::NewHandoff;
    use serde_json::json;

    struct Fixture {
        _dir: tempfile::TempDir,
        vault: Arc<VaultClient>,
        db: Arc<Database>,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let vault = Arc::new(VaultClient::new(dir.path().to_path_buf()).unwrap());
        Fixture {
            _dir: dir,
            vault,
            db: Arc::new(Database::open_memory().unwrap()),
        }
    }

    fn write(f: &Fixture, rel: &str, text: &str) {
        let path = f.vault.vault_path().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(f: &Fixture, rel: &str) -> Option<String> {
        std::fs::read_to_string(f.vault.vault_path().join(rel)).ok()
    }

    fn stage(f: &Fixture, target: Option<&str>, replace: bool) -> Handoff {
        let new = NewHandoff {
            kind: Kind::Document,
            title: "Plan".into(),
            summary: "Ready".into(),
            assumptions: vec![],
            staged_path: Some("Notebooks/Staging/plan.md".into()),
            target_path: target.map(str::to_string),
            replace_target: replace,
            payload: json!({}),
            project: None,
            stage_key: None,
            staged_by: "chat".into(),
            tainted: false,
        };
        f.db.with_conn(|c| Ok(handoffs::stage(c, &new, 1)?.0))
            .unwrap()
    }

    fn state(f: &Fixture, id: &str) -> State {
        f.db.with_conn(|c| Ok(handoffs::get(c, id)?.unwrap().state))
            .unwrap()
    }

    #[tokio::test]
    async fn a_tap_files_the_note_at_its_target() {
        let f = fixture();
        write(&f, "Notebooks/Staging/plan.md", "# New\n");
        let h = stage(&f, Some("Notebooks/Plans/plan.md"), false);
        let out = apply(f.vault.clone(), f.db.clone(), &h.id).await.unwrap();
        assert_eq!(out.state, State::Applied);
        assert!(out.line.contains("Filed at Notebooks/Plans/plan.md"));
        assert!(read(&f, "Notebooks/Staging/plan.md").is_none());
        assert_eq!(read(&f, "Notebooks/Plans/plan.md").unwrap(), "# New\n");
        assert_eq!(state(&f, &h.id), State::Applied);
    }

    #[tokio::test]
    async fn a_second_tap_changes_nothing() {
        let f = fixture();
        write(&f, "Notebooks/Staging/plan.md", "# New\n");
        let h = stage(&f, Some("Notebooks/Plans/plan.md"), false);
        apply(f.vault.clone(), f.db.clone(), &h.id).await.unwrap();
        let again = apply(f.vault.clone(), f.db.clone(), &h.id).await;
        assert_eq!(again, Err(Refused::Settled(State::Applied)));
        assert_eq!(read(&f, "Notebooks/Plans/plan.md").unwrap(), "# New\n");
        assert_eq!(discard(&f.db, &h.id), Err(Refused::Settled(State::Applied)));
    }

    #[tokio::test]
    async fn replacing_sends_the_old_note_to_the_trash() {
        let f = fixture();
        write(&f, "Notebooks/Staging/plan.md", "# New\n");
        write(&f, "Notebooks/Plans/plan.md", "# Old\n");
        let h = stage(&f, Some("Notebooks/Plans/plan.md"), true);
        let out = apply(f.vault.clone(), f.db.clone(), &h.id).await.unwrap();
        assert!(out.line.starts_with("Replaced Notebooks/Plans/plan.md"));
        assert_eq!(read(&f, "Notebooks/Plans/plan.md").unwrap(), "# New\n");
        let trash = f.vault.list_trash().unwrap();
        assert_eq!(trash.len(), 1, "the old note is recoverable");
    }

    #[tokio::test]
    async fn a_target_that_appeared_meanwhile_is_not_overwritten_and_the_handoff_stays_staged() {
        let f = fixture();
        write(&f, "Notebooks/Staging/plan.md", "# New\n");
        write(&f, "Notebooks/Plans/plan.md", "# Someone else's\n");
        let h = stage(&f, Some("Notebooks/Plans/plan.md"), false);
        let err = apply(f.vault.clone(), f.db.clone(), &h.id)
            .await
            .unwrap_err();
        assert!(matches!(err, Refused::Failed(ref w) if w.starts_with("Nothing was changed")));
        assert_eq!(
            read(&f, "Notebooks/Plans/plan.md").unwrap(),
            "# Someone else's\n"
        );
        assert_eq!(read(&f, "Notebooks/Staging/plan.md").unwrap(), "# New\n");
        assert_eq!(
            state(&f, &h.id),
            State::Staged,
            "the owner can still decide"
        );
    }

    #[tokio::test]
    async fn a_failed_replace_puts_the_old_note_back() {
        let f = fixture();
        // The staged note is gone, so the replace cannot complete.
        write(&f, "Notebooks/Plans/plan.md", "# Old\n");
        let h = stage(&f, Some("Notebooks/Plans/plan.md"), true);
        let err = apply(f.vault.clone(), f.db.clone(), &h.id)
            .await
            .unwrap_err();
        assert!(matches!(err, Refused::Failed(_)));
        assert_eq!(read(&f, "Notebooks/Plans/plan.md").unwrap(), "# Old\n");
        assert!(f.vault.list_trash().unwrap().is_empty());
    }

    #[tokio::test]
    async fn no_target_means_reviewed_and_left_in_place() {
        let f = fixture();
        write(&f, "Notebooks/Staging/plan.md", "# New\n");
        let h = stage(&f, None, false);
        let out = apply(f.vault.clone(), f.db.clone(), &h.id).await.unwrap();
        assert!(out.line.starts_with("Marked as reviewed"));
        assert!(read(&f, "Notebooks/Staging/plan.md").is_some());
    }

    #[tokio::test]
    async fn discard_leaves_the_note_and_a_second_discard_is_refused() {
        let f = fixture();
        write(&f, "Notebooks/Staging/plan.md", "# New\n");
        let h = stage(&f, Some("Notebooks/Plans/plan.md"), false);
        let out = discard(&f.db, &h.id).unwrap();
        assert_eq!(out.state, State::Discarded);
        assert!(read(&f, "Notebooks/Staging/plan.md").is_some());
        assert_eq!(
            discard(&f.db, &h.id),
            Err(Refused::Settled(State::Discarded))
        );
        assert_eq!(
            apply(f.vault.clone(), f.db.clone(), "ho_nope").await,
            Err(Refused::Unknown)
        );
    }

    #[tokio::test]
    async fn an_email_tap_saves_one_draft_and_a_repeat_saves_none() {
        use super::super::email::Drafts;
        use std::sync::Mutex;
        struct Rec(Mutex<usize>);
        #[async_trait::async_trait]
        impl Drafts for Rec {
            async fn create(&self, _: &str) -> Result<String> {
                *self.0.lock().unwrap() += 1;
                Ok("d1".into())
            }
        }
        let f = fixture();
        let new = NewHandoff {
            kind: Kind::Email,
            title: "Reply".into(),
            summary: "s".into(),
            assumptions: vec![],
            staged_path: None,
            target_path: None,
            replace_target: false,
            payload: json!({"to": ["a@example.com"], "cc": [], "subject": "Hi", "body": "Hello"}),
            project: None,
            stage_key: None,
            staged_by: "chat".into(),
            tainted: false,
        };
        let h =
            f.db.with_conn(|c| Ok(handoffs::stage(c, &new, 1)?.0))
                .unwrap();
        let rec = Rec(Mutex::new(0));
        let out = apply_with(f.vault.clone(), f.db.clone(), &h.id, &rec)
            .await
            .unwrap();
        assert_eq!(out.state, State::Applied);
        assert!(out.line.contains("Nothing was sent"));
        let again = apply_with(f.vault.clone(), f.db.clone(), &h.id, &rec).await;
        assert!(matches!(again, Err(Refused::Settled(State::Applied))));
        assert_eq!(*rec.0.lock().unwrap(), 1);
    }

    #[tokio::test]
    async fn a_failed_draft_reopens_the_email_with_the_reason() {
        use super::super::email::Drafts;
        struct Down;
        #[async_trait::async_trait]
        impl Drafts for Down {
            async fn create(&self, _: &str) -> Result<String> {
                bail!("Gmail did not save the draft: not signed in")
            }
        }
        let f = fixture();
        let new = NewHandoff {
            kind: Kind::Email,
            title: "Reply".into(),
            summary: "s".into(),
            assumptions: vec![],
            staged_path: None,
            target_path: None,
            replace_target: false,
            payload: json!({"to": ["a@example.com"], "cc": [], "subject": "Hi", "body": "Hello"}),
            project: None,
            stage_key: None,
            staged_by: "chat".into(),
            tainted: false,
        };
        let h =
            f.db.with_conn(|c| Ok(handoffs::stage(c, &new, 1)?.0))
                .unwrap();
        let err = apply_with(f.vault.clone(), f.db.clone(), &h.id, &Down)
            .await
            .unwrap_err();
        assert!(matches!(err, Refused::Failed(ref w) if w.contains("not signed in")));
        assert_eq!(state(&f, &h.id), State::Staged);
    }
}
