//! A ChatGPT plan as HQ's model, through OpenAI's "Sign in with ChatGPT" for open-source and
//! locally hosted apps (<https://developers.openai.com/siwc/token-sharing-open-source>).
//!
//! There is no key to type. HQ registers this computer (or phone) with the owner's account in
//! their own browser, keeps the tokens in one owner-only file beside `config.yaml`, renews them
//! itself and calls the public Responses API with them. The browser returns to `127.0.0.1` on the
//! device that shows it, which is not always the device HQ runs on, so the address it lands on can
//! also be handed back by whoever caught it (the phone app, or the owner pasting it).
//!
//! The terms (<https://openai.com/policies/sign-in-with-chatgpt-terms/>) let only the owner use
//! their plan: HQ never lends or hands this sign-in to another person or device, and uses it for
//! work nobody asked for just now only when the owner agreed (`chatgpt.background`).

mod flow;
mod listen;
mod models;
mod provider;
pub mod store;
mod token;

pub use flow::{Callback, Pending, parse_callback};
pub use listen::Listener;
pub use models::{PlanModel, choose_model, list_models};
pub use provider::{ChatgptProvider, limit_reached};
pub use token::{access_token, sign_out};

use std::path::PathBuf;

/// The model HQ answers with when a plan is first connected, when the account lists it.
pub const DEFAULT_MODEL: &str = "gpt-6-luna";

/// The name the backend gets in the chain.
pub const BACKEND_NAME: &str = "chatgpt";

/// Where the owner sees and limits what HQ uses of the plan.
pub const USAGE_URL: &str = "https://chatgpt.com/settings/usage";

/// OpenAI's sign-in and API addresses. Tests stand in for them; nothing in a config file can.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoints {
    pub authorize: String,
    pub token: String,
    pub revoke: String,
    pub issuer: String,
    /// Also the OAuth `resource` the tokens are asked for.
    pub api: String,
}

impl Default for Endpoints {
    fn default() -> Self {
        Self {
            authorize: "https://auth.openai.com/api/accounts/authorize".into(),
            token: "https://auth.openai.com/api/accounts/oauth/token".into(),
            revoke: "https://auth.openai.com/api/accounts/oauth/revoke".into(),
            issuer: "https://auth.openai.com".into(),
            api: hq_core::config::CHATGPT_API_BASE.into(),
        }
    }
}

impl Endpoints {
    /// Everything on one stand-in server.
    pub fn custom(base: &str) -> Self {
        Self {
            authorize: format!("{base}/api/accounts/authorize"),
            token: format!("{base}/api/accounts/oauth/token"),
            revoke: format!("{base}/api/accounts/oauth/revoke"),
            issuer: base.to_string(),
            api: format!("{base}/v1"),
        }
    }
}

/// The endpoints and the sign-in file in use.
#[derive(Debug, Clone)]
pub struct Plan {
    pub endpoints: Endpoints,
    pub path: PathBuf,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            endpoints: Endpoints::default(),
            path: store::path(),
        }
    }
}

/// Why a sign-in or a plan call did not work, in words for the owner.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Failure {
    #[error("Sign-in was not finished.")]
    Declined,
    #[error("That is not the address ChatGPT sent you back to.")]
    NotOurs,
    #[error("This ChatGPT account did not allow HQ to use its plan.")]
    NoPlan,
    #[error("ChatGPT did not confirm who signed in.")]
    Identity,
    #[error("ChatGPT needs you to sign in again.")]
    SignInAgain,
    #[error("ChatGPT is not connected.")]
    NotConnected,
    #[error("Nobody finished signing in in time.")]
    Expired,
    #[error("Could not reach ChatGPT: {0}")]
    Unreachable(String),
    #[error("ChatGPT refused: {0}")]
    Refused(String),
    #[error("The sign-in could not be saved: {0}")]
    NotSaved(String),
}

impl Failure {
    /// One word the screens can switch on.
    pub fn word(&self) -> &'static str {
        match self {
            Self::Declined => "declined",
            Self::NotOurs => "not_ours",
            Self::NoPlan => "no_plan",
            Self::Identity => "identity",
            Self::SignInAgain => "sign_in_again",
            Self::NotConnected => "not_connected",
            Self::Expired => "expired",
            Self::Unreachable(_) => "unreachable",
            Self::Refused(_) => "refused",
            Self::NotSaved(_) => "not_saved",
        }
    }

    /// The one thing to do next.
    pub fn next(&self) -> &'static str {
        match self {
            Self::NotOurs => {
                "Copy the whole address from the browser, from http:// to the end, and paste it again."
            }
            Self::NoPlan => {
                "Use a ChatGPT Go, Plus or Pro account, or allow plan use when ChatGPT asks."
            }
            Self::Unreachable(_) => "Check the connection, then try again.",
            Self::NotSaved(_) => "Check the disk has room, then try again.",
            _ => "Start again.",
        }
    }
}

#[cfg(test)]
mod tests;
