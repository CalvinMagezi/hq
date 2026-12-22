//! Work intake: the pure rules for bringing meetings, mail and calendar events into HQ. No I/O
//! and no model here; `hq-db` keeps the rows and `hq-tools` does the landing.

pub mod finance;
