//! Results HQ keeps true by itself.
//!
//! A kept result is a sentence the owner should be able to rely on. It is kept in four steps, none
//! of which involves a model: **check** by asking the thing itself, **record** since when it has not
//! held (`hq_db::kept`), **repair** with what HQ may already do without asking, and **tell** the
//! owner once, only when a repair is out of reach or has not worked for days.
//!
//! The check never takes the repair's word for it. What a repair reports is ignored; the result
//! holds again when the next look finds that it does.
//!
//! One result so far: [`computers`].

pub mod computers;
