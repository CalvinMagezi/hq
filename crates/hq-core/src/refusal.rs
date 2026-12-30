//! A tool saying no on purpose: a rule, a claim someone else holds, a change made meanwhile or a
//! call that asks for something impossible. The tool worked, so this is not counted as it failing
//! (`hq_db::tool_usage::classify_failure`). A bug, a database error or a service that does not
//! answer is never one of these.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

impl Refused {
    /// The refusal as the error a tool returns.
    pub fn error(why: impl Into<String>) -> anyhow::Error {
        anyhow::Error::new(Self(why.into()))
    }
}

/// `bail!` for a refusal: returns [`Refused`] with the formatted reason.
#[macro_export]
macro_rules! refuse {
    ($($reason:tt)*) => {
        return Err($crate::refusal::Refused::error(format!($($reason)*)))
    };
}
