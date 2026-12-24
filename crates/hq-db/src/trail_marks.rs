//! Trail marks (`sql/270_trail_marks.sql`): the rules for the short notes agents leave each other.
//!
//! The rules are borrowed from how ants use scent, keeping only the parts that change what an
//! agent does next:
//!
//! - **Evaporation.** Every mark expires. A warning lives twice as long as a tip, as the "no
//!   entry" scent of Pharaoh's ants outlasts their food trail, so old knowledge leaves by itself.
//! - **Reinforcement.** A second agent that confirms a mark (or leaves the same words) lengthens
//!   its life. One agent saying a thing again does not count as a second opinion.
//! - **Cross-inhibition.** A mark is gone once as many agents say it is wrong as stand behind it,
//!   so one bad note cannot keep steering everyone.
//! - **Limited senses.** A reader gets a few marks about the place it is in, never the whole pile.

use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};
use serde::Serialize;

use crate::rows::RowsExt;

const DAY: i64 = 24 * 60 * 60;
/// How long a fresh warning lives.
pub const WARN_LIFE_SECS: i64 = 14 * DAY;
/// How long a fresh tip lives.
pub const TIP_LIFE_SECS: i64 = 7 * DAY;
/// The longest any mark lives past its latest confirmation.
pub const MAX_LIFE_SECS: i64 = 60 * DAY;
/// Most live marks one place holds; the ones closest to expiry make room.
pub const MAX_PER_PLACE: i64 = 100;
/// Most new marks one agent may leave in a day.
pub const MAX_NEW_PER_AUTHOR_PER_DAY: i64 = 12;
pub const MIN_TEXT_CHARS: usize = 12;
pub const MAX_TEXT_CHARS: usize = 240;
/// The place of a mark that applies everywhere.
pub const EVERYWHERE: &str = "";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Warn,
    Tip,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Warn => "warn",
            Kind::Tip => "tip",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "warn" => Some(Kind::Warn),
            "tip" => Some(Kind::Tip),
            _ => None,
        }
    }

    fn life(self) -> i64 {
        match self {
            Kind::Warn => WARN_LIFE_SECS,
            Kind::Tip => TIP_LIFE_SECS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Mark {
    pub id: String,
    pub place: String,
    pub kind: Kind,
    pub text: String,
    pub author: String,
    pub created_at: i64,
    pub expires_at: i64,
    /// Agents other than the author that found it true.
    pub confirmed: i64,
    /// Agents that found it wrong.
    pub disputed: i64,
    pub shown: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Left {
    New(String),
    /// The same words were already there; the mark is this one.
    Known(String),
}

impl Left {
    pub fn id(&self) -> &str {
        match self {
            Left::New(id) | Left::Known(id) => id,
        }
    }
}

/// One line, no control characters, single spaces.
pub fn one_line(text: &str) -> String {
    let flat: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    flat.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn folded(text: &str) -> String {
    text.to_lowercase()
        .trim_end_matches(['.', '!', ' '])
        .to_string()
}

/// Leaves a mark. `text` is refused when it is empty talk, too long or looks like it holds a
/// secret: it is read by other agents and kept for weeks.
pub fn leave(
    conn: &Connection,
    place: &str,
    kind: Kind,
    text: &str,
    author: &str,
    now: i64,
) -> Result<Left> {
    let text = one_line(text);
    let chars = text.chars().count();
    anyhow::ensure!(
        chars >= MIN_TEXT_CHARS,
        "say what happens and what to do instead, in at least {MIN_TEXT_CHARS} characters"
    );
    anyhow::ensure!(
        chars <= MAX_TEXT_CHARS,
        "keep it to one line of at most {MAX_TEXT_CHARS} characters; put detail in a note"
    );
    anyhow::ensure!(
        hq_core::redact::redact_secrets(&text) == text,
        "this looks like it holds a key or password; name where it lives instead"
    );
    let norm = folded(&text);
    conn.execute(
        "DELETE FROM trail_marks WHERE expires_at <= ?1",
        params![now],
    )?;
    let existing: Option<(String, String)> = conn
        .query_row(
            "SELECT id, author FROM trail_marks WHERE place = ?1 AND norm = ?2",
            params![place, norm],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    if let Some((id, first)) = existing {
        if first == author {
            // Laid again by the same agent: fresh, but no stronger.
            conn.execute(
                "UPDATE trail_marks SET expires_at = MAX(expires_at, ?2) WHERE id = ?1",
                params![id, now + kind.life()],
            )?;
        } else {
            confirm(conn, &id, author, now)?;
        }
        return Ok(Left::Known(id));
    }
    let today: i64 = conn.query_row(
        "SELECT COUNT(*) FROM trail_marks WHERE author = ?1 AND created_at > ?2",
        params![author, now - DAY],
        |r| r.get(0),
    )?;
    anyhow::ensure!(
        today < MAX_NEW_PER_AUTHOR_PER_DAY,
        "you have left {today} marks today; keep only what the next agent needs"
    );
    let id = format!("tm-{}", &uuid::Uuid::new_v4().simple().to_string()[..8]);
    conn.execute(
        "INSERT INTO trail_marks (id, place, kind, text, norm, author, created_at, expires_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![
            id,
            place,
            kind.as_str(),
            text,
            norm,
            author,
            now,
            now + kind.life()
        ],
    )?;
    conn.execute(
        "DELETE FROM trail_marks WHERE place = ?1 AND id NOT IN
           (SELECT id FROM trail_marks WHERE place = ?1 ORDER BY expires_at DESC, id LIMIT ?2)",
        params![place, MAX_PER_PLACE],
    )?;
    Ok(Left::New(id))
}

/// `voter` found the mark true. Each agent counts once, and the author cannot vouch for itself.
/// False when there is no such live mark or the voter wrote it.
pub fn confirm(conn: &Connection, id: &str, voter: &str, now: i64) -> Result<bool> {
    if !vote(conn, id, voter, false, now)? {
        return Ok(false);
    }
    let Some(mark) = get(conn, id)? else {
        return Ok(false);
    };
    let life = (mark.kind.life() * (1 + mark.confirmed)).min(MAX_LIFE_SECS);
    conn.execute(
        "UPDATE trail_marks SET expires_at = MAX(expires_at, ?2) WHERE id = ?1",
        params![id, now + life],
    )?;
    Ok(true)
}

/// `voter` found the mark wrong. The author may take its own mark back, which removes it.
pub fn dispute(conn: &Connection, id: &str, voter: &str, now: i64) -> Result<bool> {
    if get(conn, id)?.is_some_and(|m| m.author == voter) {
        return remove(conn, id);
    }
    vote(conn, id, voter, true, now)
}

fn vote(conn: &Connection, id: &str, voter: &str, wrong: bool, now: i64) -> Result<bool> {
    let n = conn.execute(
        "INSERT INTO trail_mark_votes (mark_id, voter, wrong, at)
         SELECT id, ?2, ?3, ?4 FROM trail_marks
          WHERE id = ?1 AND author <> ?2 AND expires_at > ?4
         ON CONFLICT (mark_id, voter) DO UPDATE SET wrong = excluded.wrong, at = excluded.at",
        params![id, voter, wrong, now],
    )?;
    Ok(n == 1)
}

/// Takes a mark off the trail, for the owner.
pub fn remove(conn: &Connection, id: &str) -> Result<bool> {
    Ok(conn.execute("DELETE FROM trail_marks WHERE id = ?1", params![id])? == 1)
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Mark> {
    let kind: String = r.get(2)?;
    Ok(Mark {
        id: r.get(0)?,
        place: r.get(1)?,
        kind: Kind::parse(&kind).unwrap_or(Kind::Tip),
        text: r.get(3)?,
        author: r.get(4)?,
        created_at: r.get(5)?,
        expires_at: r.get(6)?,
        confirmed: r.get(7)?,
        disputed: r.get(8)?,
        shown: r.get(9)?,
    })
}

pub fn get(conn: &Connection, id: &str) -> Result<Option<Mark>> {
    Ok(conn
        .query_row(
            "SELECT m.id, m.place, m.kind, m.text, m.author, m.created_at, m.expires_at,
                    (SELECT COUNT(*) FROM trail_mark_votes v WHERE v.mark_id = m.id AND v.wrong = 0),
                    (SELECT COUNT(*) FROM trail_mark_votes v WHERE v.mark_id = m.id AND v.wrong = 1),
                    m.shown
               FROM trail_marks m WHERE m.id = ?1",
            params![id],
            row,
        )
        .optional()?)
}

/// The marks still standing at `place` and everywhere, or all of them when `place` is `None`.
/// Ones about this place come first, then warnings, then the most confirmed, then the newest.
pub fn standing(
    conn: &Connection,
    place: Option<&str>,
    now: i64,
    limit: usize,
) -> Result<Vec<Mark>> {
    let mut all = {
        let mut stmt = conn.prepare(
            "SELECT m.id, m.place, m.kind, m.text, m.author, m.created_at, m.expires_at,
                    (SELECT COUNT(*) FROM trail_mark_votes v WHERE v.mark_id = m.id AND v.wrong = 0),
                    (SELECT COUNT(*) FROM trail_mark_votes v WHERE v.mark_id = m.id AND v.wrong = 1),
                    m.shown
               FROM trail_marks m
              WHERE m.expires_at > ?1 AND (?2 IS NULL OR m.place = ?2 OR m.place = '')",
        )?;
        stmt.query_map(params![now, place], row)?.readable()?
    };
    // As many against as for, the author included, and it no longer stands.
    all.retain(|m| m.disputed <= m.confirmed);
    all.sort_by(|a, b| {
        let key = |m: &Mark| {
            (
                m.place == EVERYWHERE,
                m.kind != Kind::Warn,
                -(m.confirmed - m.disputed),
                -m.created_at,
            )
        };
        key(a).cmp(&key(b)).then_with(|| a.id.cmp(&b.id))
    });
    all.truncate(limit);
    Ok(all)
}

/// Counts that these marks were put in front of an agent.
pub fn note_shown(conn: &Connection, marks: &[Mark]) -> Result<()> {
    let mut stmt = conn.prepare("UPDATE trail_marks SET shown = shown + 1 WHERE id = ?1")?;
    for m in marks {
        stmt.execute(params![m.id])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Database;

    const NOW: i64 = 1_000_000;
    const TRAP: &str = "`cargo nextest` is not installed here; install it before testing.";

    fn with(f: impl FnOnce(&Connection) -> Result<()>) {
        Database::open_memory().unwrap().with_conn(f).unwrap();
    }

    fn texts(c: &Connection, place: &str, now: i64) -> Vec<String> {
        standing(c, Some(place), now, 10)
            .unwrap()
            .into_iter()
            .map(|m| m.text)
            .collect()
    }

    #[test]
    fn a_mark_fades_and_a_warning_outlasts_a_tip() {
        with(|c| {
            leave(c, "app", Kind::Warn, TRAP, "a", NOW)?;
            leave(c, "app", Kind::Tip, "Run the small suite first.", "a", NOW)?;
            assert_eq!(texts(c, "app", NOW).len(), 2);
            assert_eq!(texts(c, "app", NOW + TIP_LIFE_SECS), [TRAP]);
            assert!(texts(c, "app", NOW + WARN_LIFE_SECS).is_empty());
            Ok(())
        });
    }

    #[test]
    fn only_another_agent_makes_a_mark_stronger() {
        with(|c| {
            let id = leave(c, "app", Kind::Warn, TRAP, "a", NOW)?
                .id()
                .to_string();
            assert!(!confirm(c, &id, "a", NOW)?);
            // The same words again from the author only refresh it.
            let again = leave(c, "app", Kind::Warn, &TRAP.to_uppercase(), "a", NOW)?;
            assert_eq!(again, Left::Known(id.clone()));
            assert_eq!(get(c, &id)?.unwrap().confirmed, 0);
            // From someone else they are a second opinion, counted once however often said.
            leave(c, "app", Kind::Warn, TRAP, "b", NOW)?;
            confirm(c, &id, "b", NOW)?;
            let mark = get(c, &id)?.unwrap();
            assert_eq!(mark.confirmed, 1);
            assert_eq!(mark.expires_at, NOW + 2 * WARN_LIFE_SECS);
            Ok(())
        });
    }

    #[test]
    fn a_mark_goes_when_as_many_say_wrong_as_stand_behind_it() {
        with(|c| {
            let id = leave(c, "app", Kind::Warn, TRAP, "a", NOW)?
                .id()
                .to_string();
            confirm(c, &id, "b", NOW)?;
            assert!(dispute(c, &id, "c", NOW)?);
            assert_eq!(texts(c, "app", NOW), [TRAP], "two for, one against");
            assert!(dispute(c, &id, "d", NOW)?);
            assert!(texts(c, "app", NOW).is_empty());
            // Its author can simply take a mark back.
            let own = leave(c, "app", Kind::Tip, "Run the small suite first.", "a", NOW)?;
            assert!(dispute(c, own.id(), "a", NOW)?);
            assert!(get(c, own.id())?.is_none());
            Ok(())
        });
    }

    #[test]
    fn a_reader_sees_its_own_place_first_and_not_other_places() {
        with(|c| {
            leave(
                c,
                EVERYWHERE,
                Kind::Warn,
                "Mail sign-in needs the owner.",
                "a",
                NOW,
            )?;
            leave(c, "app", Kind::Tip, "Run the small suite first.", "a", NOW)?;
            leave(c, "other", Kind::Warn, TRAP, "a", NOW)?;
            assert_eq!(
                texts(c, "app", NOW),
                [
                    "Run the small suite first.",
                    "Mail sign-in needs the owner."
                ]
            );
            assert_eq!(standing(c, None, NOW, 10)?.len(), 3);
            Ok(())
        });
    }

    #[test]
    fn secrets_essays_and_floods_are_refused() {
        with(|c| {
            // Built here, so a secret scanner does not read the fixture as a real one.
            let made_up = "a1b2c3".repeat(3);
            let secret = format!("Use DEPLOY_TOKEN={made_up} for the deploy step.");
            assert!(leave(c, "app", Kind::Tip, &secret, "a", NOW).is_err());
            assert!(leave(c, "app", Kind::Tip, "short", "a", NOW).is_err());
            assert!(leave(c, "app", Kind::Tip, &"x".repeat(300), "a", NOW).is_err());
            for i in 0..MAX_NEW_PER_AUTHOR_PER_DAY {
                leave(
                    c,
                    "app",
                    Kind::Tip,
                    &format!("A useful note number {i}"),
                    "a",
                    NOW,
                )?;
            }
            assert!(leave(c, "app", Kind::Tip, "One note too many today", "a", NOW).is_err());
            Ok(())
        });
    }
}
