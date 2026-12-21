//! What a voter and a candidate say to each other: one JSON line each way, on one stream.

use serde::{Deserialize, Serialize};

/// A term: bumped every time leadership changes hands. Zero means "none yet".
pub type Term = u64;

/// Longest request or reply line. The messages are a few dozen bytes; the cap only stops a peer
/// that never ends a line.
pub const MAX_LINE: usize = 1024;
/// Longest node id. A node id is the device's bridge id (an iroh endpoint id, 64 hex characters).
pub const MAX_NODE_LEN: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Claim `term` for `node`. A voter grants it when `term` is newer than any it promised and no
    /// other node holds a live lease.
    Acquire { term: Term, node: String },
    /// Extend the lease `node` already holds at `term`.
    Renew { term: Term, node: String },
    /// Give the lease up before it runs out (a planned switch, or a candidate that got too few
    /// votes handing back the ones it did get).
    Release { term: Term, node: String },
    /// Ask what this voter last promised.
    Peek,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Reply {
    /// The vote is given: the lease runs `lease_ms` from now, by the voter's own clock.
    Granted {
        term: Term,
        lease_ms: u64,
    },
    Released,
    /// No vote. `term` is the newest term this voter promised, `holder` who holds it and `held_ms`
    /// how much of that lease is left (0 when it has run out or was released).
    Denied {
        term: Term,
        holder: Option<String>,
        held_ms: u64,
    },
    /// The answer to a peek.
    State {
        term: Term,
        holder: Option<String>,
        held_ms: u64,
    },
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProtoError {
    #[error("the node id must be 1 to {MAX_NODE_LEN} visible ASCII characters")]
    BadNode,
    #[error("a term starts at 1")]
    ZeroTerm,
}

impl Request {
    /// Refuses a request no honest peer sends, before any state is looked at.
    pub fn validate(&self) -> Result<(), ProtoError> {
        let (term, node) = match self {
            Request::Acquire { term, node }
            | Request::Renew { term, node }
            | Request::Release { term, node } => (*term, node),
            Request::Peek => return Ok(()),
        };
        if node.is_empty()
            || node.len() > MAX_NODE_LEN
            || !node.bytes().all(|b| b.is_ascii_graphic())
        {
            return Err(ProtoError::BadNode);
        }
        if term == 0 {
            return Err(ProtoError::ZeroTerm);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_is_one_small_json_line() {
        let line = serde_json::to_string(&Request::Acquire {
            term: 3,
            node: "ab12".into(),
        })
        .unwrap();
        assert_eq!(line, r#"{"op":"acquire","term":3,"node":"ab12"}"#);
        assert_eq!(
            serde_json::from_str::<Request>(&line).unwrap(),
            Request::Acquire {
                term: 3,
                node: "ab12".into()
            }
        );
    }

    #[test]
    fn nonsense_requests_are_refused_before_any_state_is_read() {
        let acquire = |term, node: &str| Request::Acquire {
            term,
            node: node.into(),
        };
        assert_eq!(acquire(0, "a").validate(), Err(ProtoError::ZeroTerm));
        assert_eq!(acquire(1, "").validate(), Err(ProtoError::BadNode));
        assert_eq!(acquire(1, "a b").validate(), Err(ProtoError::BadNode));
        assert_eq!(
            acquire(1, &"a".repeat(MAX_NODE_LEN + 1)).validate(),
            Err(ProtoError::BadNode)
        );
        assert!(acquire(1, &"a".repeat(MAX_NODE_LEN)).validate().is_ok());
        assert!(Request::Peek.validate().is_ok());
    }
}
