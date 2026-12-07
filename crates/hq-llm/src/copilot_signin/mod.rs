//! One-tap GitHub Copilot sign-in, for a personal plan or an organization's seat.
//!
//! The person never types a key. HQ asks GitHub for a short code, shows it, and the person enters
//! it on github.com in their own browser (where a company's single sign-on and two-step checks run
//! as usual). HQ then asks whether the account really has a Copilot seat and sorts a "no" into the
//! cases someone can act on ([`Reason`]). Nothing is stored here: the caller seals the token where
//! its device keeps secrets (the phone's key store, or [`store`] on a Mac or server).
//!
//! Which route this is: it signs in the way GitHub's own editor plugins do and uses Copilot's
//! internal token exchange, the route HQ's `github-copilot-api` backend already takes. GitHub's
//! documented route for other software is the Copilot CLI (`hq copilot link`); a profile that
//! allows only documented routes (`profile: lite`) keeps using that one.

mod device;
mod host;
mod seat;
pub mod store;
mod words;

pub use device::{
    CLIENT_ID, DeviceCode, Poll, SCOPE, parse_code, parse_poll, poll_once, request_code,
    wait_for_token,
};
pub use host::{Endpoints, configured, forget_cached, normalize_host};
pub use seat::{Plan, Seat, check_seat, classify_exchange, read_user};
pub use words::{Failure, Reason};

use std::time::Duration;

/// A sign-in that ended with a working seat.
#[derive(Clone)]
pub struct Linked {
    pub token: String,
    pub seat: Seat,
    pub endpoints: Endpoints,
}

impl std::fmt::Debug for Linked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Linked")
            .field("seat", &self.seat)
            .field("endpoints", &self.endpoints)
            .finish_non_exhaustive()
    }
}

/// What the person sees along the way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Show this code and the page to enter it on.
    Code {
        user_code: String,
        verification_uri: String,
        expires_in: u64,
    },
    /// The code was entered; HQ is checking the seat.
    Checking,
}

/// The shortest wait between asks GitHub, whatever its answer says.
pub const POLL_FLOOR: Duration = Duration::from_secs(5);

/// Run the whole sign-in: code, wait, seat check. Cancel by dropping it.
pub async fn sign_in(
    ep: &Endpoints,
    floor: Duration,
    mut on: impl FnMut(Event),
) -> Result<Linked, Failure> {
    let code = request_code(ep).await?;
    on(Event::Code {
        user_code: code.user_code.clone(),
        verification_uri: code.verification_uri.clone(),
        expires_in: code.expires_in,
    });
    let token = wait_for_token(ep, &code, floor).await?;
    on(Event::Checking);
    let seat = check_seat(ep, &token).await?;
    Ok(Linked {
        token,
        seat,
        endpoints: ep.clone(),
    })
}

#[cfg(test)]
mod tests;
