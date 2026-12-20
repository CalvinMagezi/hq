//! The hub's term on an order. A hub that is part of a lease cluster puts `_hq_term` in the params
//! of the orders that start or steer work; this host keeps the highest term it has seen (on disk,
//! so a restart does not forget) and refuses such an order from a lower one. A stale leader (a
//! phone that slept through its own replacement) can therefore not start an agent, type into one,
//! run a command or touch the owner's phone. See the `hq-lease` crate.

use crate::proto::ErrorBody;
use hq_lease::{TERM_PARAM, TermFence, is_fenced_method};
use serde_json::Value;

/// The file in the host's directory that holds the highest term seen.
pub(crate) const TERM_FILE: &str = "hub-term";

/// Takes the term off `params` (it is never a parameter of a method) and holds the order to it.
/// Returns the refusal when the order is fenced and its term is stale. An order with no term passes:
/// a single hub, an older hub and a person at the command line send none.
pub(crate) fn check(fence: &TermFence, method: &str, params: &mut Value) -> Result<(), ErrorBody> {
    let Some(map) = params.as_object_mut() else {
        return Ok(());
    };
    let Some(raw) = map.remove(TERM_PARAM) else {
        return Ok(());
    };
    let Some(term) = raw.as_u64().filter(|t| *t > 0) else {
        return Err(ErrorBody {
            code: "invalid_params".into(),
            message: format!("{TERM_PARAM} must be a whole number above 0"),
        });
    };
    match fence.admit(Some(term)) {
        Err(stale) if is_fenced_method(method) => Err(ErrorBody {
            code: "stale_term".into(),
            message: format!("{stale}; {method} was not run"),
        }),
        // A read from an old leader is harmless and stays allowed; its term changed nothing.
        Err(_) | Ok(()) => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_lower_term_cannot_start_or_steer_but_can_still_read() {
        let fence = TermFence::in_memory();
        let mut new = json!({ "_hq_term": 5, "name": "a" });
        check(&fence, "agent.spawn", &mut new).unwrap();
        assert_eq!(new, json!({ "name": "a" }), "the term is not a parameter");

        let mut old = json!({ "_hq_term": 4, "name": "a" });
        let refused = check(&fence, "agent.spawn", &mut old).unwrap_err();
        assert_eq!(refused.code, "stale_term");
        assert!(refused.message.contains("term 5"), "{}", refused.message);

        let mut read = json!({ "_hq_term": 4, "name": "a" });
        check(&fence, "agent.read", &mut read).unwrap();
        assert_eq!(fence.highest(), 5);
    }

    #[test]
    fn an_order_with_no_term_passes_and_a_bad_term_is_refused() {
        let fence = TermFence::in_memory();
        fence.admit(Some(9)).unwrap();
        let mut plain = json!({ "name": "a" });
        check(&fence, "host.exec", &mut plain).unwrap();
        for bad in [json!("5"), json!(0), json!(-1), json!(null)] {
            let mut p = json!({ "_hq_term": bad });
            assert_eq!(
                check(&fence, "host.exec", &mut p).unwrap_err().code,
                "invalid_params"
            );
        }
    }

    #[test]
    fn the_same_or_a_newer_term_is_always_let_through_and_raises_the_bar() {
        let fence = TermFence::in_memory();
        for term in [3, 3, 8] {
            let mut p = json!({ "_hq_term": term });
            check(&fence, "phone.run", &mut p).unwrap();
        }
        let mut p = json!({ "_hq_term": 7 });
        assert!(check(&fence, "phone.run", &mut p).is_err());
    }
}
