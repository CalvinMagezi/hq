//! The owner's own clock: an instant, or the start of a day, in the zone they set, and on this
//! machine's clock when they set none. One place, so a brief, a meeting and a quiet hour never
//! disagree about what day it is.

use chrono::{DateTime, FixedOffset, Local, NaiveDate, NaiveTime, TimeZone, Utc};

use crate::Database;
use crate::owner_prefs::timezone;

/// `at` as the owner's wall clock shows it.
pub fn local(db: &Database, at: DateTime<Utc>) -> DateTime<FixedOffset> {
    match timezone(db) {
        Some(tz) => at.with_timezone(&tz).fixed_offset(),
        None => at.with_timezone(&Local).fixed_offset(),
    }
}

/// When the owner's local day `date` began.
pub fn day_start(db: &Database, date: NaiveDate) -> DateTime<Utc> {
    let midnight = date.and_time(NaiveTime::MIN);
    let at = match timezone(db) {
        Some(tz) => tz
            .from_local_datetime(&midnight)
            .earliest()
            .map(|t| t.to_utc()),
        None => Local
            .from_local_datetime(&midnight)
            .earliest()
            .map(|t| t.to_utc()),
    };
    at.unwrap_or_else(|| midnight.and_utc())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::owner_prefs::{OWNER_TIMEZONE, set};

    #[test]
    fn the_owners_day_starts_at_their_midnight_not_at_utc_midnight() {
        let db = Database::open_memory().unwrap();
        set(&db, OWNER_TIMEZONE, "Africa/Kampala").unwrap();
        // 22:30 in London is half past one the next morning in Kampala.
        let at = Utc.with_ymd_and_hms(2026, 12, 17, 22, 30, 0).unwrap();
        let here = local(&db, at);
        assert_eq!(
            here.format("%Y-%m-%d %H:%M").to_string(),
            "2026-12-18 01:30"
        );
        assert_eq!(
            day_start(&db, here.date_naive()),
            Utc.with_ymd_and_hms(2026, 12, 17, 21, 0, 0).unwrap()
        );
    }
}
