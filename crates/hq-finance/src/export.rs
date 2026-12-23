//! The message export format: a JSON array of `{ "sender", "date", "body" }`, where `date` is the
//! time the phone received the message in milliseconds, as Android stores it. One file the owner
//! chose to hand over; nothing here reads an inbox.

use crate::parse::{Draft, counterparty, parse_at};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Message {
    sender: String,
    date: i64,
    body: String,
}

/// Drafts for every message that is a mobile-money transaction, oldest first. Notices that are not
/// transactions are skipped without being kept. Each item is `(sender, received_ms, body)`.
pub fn drafts_from_messages<'a>(
    messages: impl IntoIterator<Item = (&'a str, i64, &'a str)>,
) -> Vec<Draft> {
    let mut msgs: Vec<(&str, i64, &str)> = messages.into_iter().collect();
    msgs.sort_by_key(|m| m.1);
    msgs.iter()
        .filter_map(|(sender, date, body)| parse_at(sender, body, *date))
        .collect()
}

/// Drafts that also carry a code for the other party, made by `code` from the name or number. The
/// name is dropped here and goes nowhere else.
pub fn drafts_with_payees<'a>(
    messages: impl IntoIterator<Item = (&'a str, i64, &'a str)>,
    code: &dyn Fn(&str) -> String,
) -> Vec<Draft> {
    let mut msgs: Vec<(&str, i64, &str)> = messages.into_iter().collect();
    msgs.sort_by_key(|m| m.1);
    msgs.iter()
        .filter_map(|(sender, date, body)| {
            let mut d = parse_at(sender, body, *date)?;
            d.payee_code = counterparty(d.kind, body)
                .map(|p| code(&p))
                .filter(|c| !c.is_empty());
            Some(d)
        })
        .collect()
}

/// The same for an export file: a JSON array of `{ sender, date, body }`.
pub fn drafts_from_export(json: &str) -> Result<Vec<Draft>, serde_json::Error> {
    export_with_payees(json, &|_| String::new())
}

pub fn export_with_payees(
    json: &str,
    code: &dyn Fn(&str) -> String,
) -> Result<Vec<Draft>, serde_json::Error> {
    let msgs: Vec<Message> = serde_json::from_str(json)?;
    Ok(drafts_with_payees(
        msgs.iter()
            .map(|m| (m.sender.as_str(), m.date, m.body.as_str())),
        code,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_transactions_in_time_order_and_drops_the_rest() {
        let json = r#"[
          {"sender":"MTNMobMoney","date":2000,"body":"You have received UGX 5,000 from <NAME> on 2026-03-05 09:00:00. fee:0. New balance: UGX 9,000. ID: 1000000002."},
          {"sender":"MTNMobMoney","date":1000,"body":"You have sent UGX 1,000 to <NAME>, 0700000000 on 2026-03-04 09:00:00, fee: 0. New balance: 4,000. ID :1000000001."},
          {"sender":"SOMEBANK","date":1500,"body":"You have paid UGX 5 ID: 1234567"},
          {"sender":"MoMoGlobal","date":1600,"body":"Pay for stuff with MoMo! Dial *677#"}
        ]"#;
        let drafts = drafts_from_export(json).unwrap();
        assert_eq!(drafts.len(), 2);
        assert_eq!(drafts[0].txn_id.as_deref(), Some("1000000001"));
    }

    #[test]
    fn a_one_time_code_in_an_export_gives_no_draft() {
        let json = r#"[{"sender":"MTNMobMoney","date":1,"body":"<#> You have sent UGX 1,000 to <NAME> on 2026-03-04 09:00:00, fee: 0. ID :1000000001."}]"#;
        assert!(drafts_from_export(json).unwrap().is_empty());
    }

    #[test]
    fn a_malformed_export_is_an_error_not_an_empty_ledger() {
        assert!(drafts_from_export("{}").is_err());
    }
}
