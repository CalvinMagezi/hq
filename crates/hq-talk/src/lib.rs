//! A live spoken talk with HQ (`docs/LIVE_TALK.md`).
//!
//! The parts that can be changed for others sit behind small traits, so a faster model, another
//! voice or a new way to tell that somebody has finished is one implementation and no change here:
//!
//! - [`turns`]: when the person has started, paused, finished or cut in. Fed with sound by
//!   whatever hears ([`turns::Ears`], [`turns::SpeechDetector`], [`turns::TurnCheck`]).
//! - [`timing`]: every wait, in one place.
//! - [`words`]: what is said aloud, and how early the first part of it can go.
//! - [`wire`]: the lines between the program that hears and speaks and the one that thinks.
//! - [`front`]: what the quick front voice is told, and the two things it can ask for.
//! - [`cards`]: what waits in HQ for the person, and which answer a few spoken words are.
//! - [`plan`]: thinking a plan through, and the notes kept of it.
//! - `session`: the talk, behind [`session::FrontModel`] and [`session::Desk`].
//! - `loan`: a model on another computer, lent for the length of one talk.

pub mod cards;
pub mod front;
#[cfg(feature = "session")]
pub mod loan;
pub mod plan;
#[cfg(feature = "session")]
pub mod session;
pub mod timing;
pub mod turns;
pub mod wire;
pub mod words;
