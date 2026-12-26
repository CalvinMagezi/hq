//! The card for "Sign in" on a login in the Lockbox screen (`browser/owner_sign_in.rs`). It is a
//! Lockbox card like any other: only a yes the owner signs counts, it counts once, and Stop
//! everything voids it.

use super::*;

/// Puts one card up and returns its id.
pub(crate) fn file(
    db: &Database,
    key: &str,
    title: &str,
    body: &str,
    lives: Duration,
) -> Result<String> {
    let mut card = ValueItem::new(SOURCE, ValueKind::ActionNeeded, title, body)
        .with_dedup_key(format!("{KEY_PREFIX}{key}"));
    card.expires_at = Some(chrono::Utc::now() + chrono::Duration::from_std(lives)?);
    let id = card.id.clone();
    approval_requests::file(db, &card)?;
    Ok(id)
}

/// Where the card stands, or `None` once it ran out or was voided (Stop everything).
pub(crate) fn answer(db: &Database, key: &str) -> Result<Option<Answer>> {
    standing(db, &format!("{KEY_PREFIX}{key}"))
}

/// Uses the yes up: one press, one sign-in.
pub(crate) fn spend(db: &Database, key: &str) -> Result<()> {
    super::spend(db, &format!("{KEY_PREFIX}{key}"))
}
