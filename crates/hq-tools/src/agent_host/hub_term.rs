//! The hub's term on the orders it gives a host. A hub that is part of a lease cluster (see the
//! `hq-lease` crate) stamps every order that starts or steers work with the term it leads at, and
//! a hub that is on standby gives no such order at all: a stale leader is stopped here, on its own
//! side, and again by the host, which refuses a term lower than the highest it has seen.

use super::AgentHostError;
use hq_lease::{Stance, TERM_PARAM, Term, is_fenced_method};
use serde_json::Value;

/// Adds the term to `params` for a fenced method, or refuses when this hub is not the leader.
pub(super) fn stamp(method: &str, params: Value) -> Result<Value, AgentHostError> {
    stamp_as(hq_lease::stance(), method, params)
}

fn stamp_as(stance: Stance, method: &str, params: Value) -> Result<Value, AgentHostError> {
    if !is_fenced_method(method) {
        return Ok(params);
    }
    match stance {
        Stance::Unclustered => Ok(params),
        Stance::Standby => Err(AgentHostError::Api {
            code: "not_leader".into(),
            message: format!(
                "this hub is on standby: another device leads HQ now, so {method} is not sent from here"
            ),
        }),
        Stance::Leading(term) => Ok(with_term(params, term)),
    }
}

fn with_term(params: Value, term: Term) -> Value {
    match params {
        Value::Object(mut map) => {
            map.insert(TERM_PARAM.into(), term.into());
            Value::Object(map)
        }
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_single_hub_sends_orders_exactly_as_before() {
        let p = json!({ "name": "a" });
        assert_eq!(
            stamp_as(Stance::Unclustered, "agent.spawn", p.clone()).unwrap(),
            p
        );
    }

    #[test]
    fn the_leader_stamps_the_orders_that_start_or_steer_work_and_only_those() {
        let p = json!({ "name": "a" });
        assert_eq!(
            stamp_as(Stance::Leading(7), "agent.spawn", p.clone()).unwrap(),
            json!({ "name": "a", "_hq_term": 7 })
        );
        assert_eq!(
            stamp_as(Stance::Leading(7), "agent.list", p.clone()).unwrap(),
            p
        );
    }

    #[test]
    fn a_standby_hub_reads_but_does_not_start_or_steer() {
        let p = json!({ "name": "a" });
        assert!(stamp_as(Stance::Standby, "agent.read", p.clone()).is_ok());
        for method in ["agent.spawn", "agent.send_text", "host.exec", "phone.run"] {
            let err = stamp_as(Stance::Standby, method, p.clone()).unwrap_err();
            assert!(
                matches!(&err, AgentHostError::Api { code, .. } if code == "not_leader"),
                "{method}"
            );
        }
    }
}
