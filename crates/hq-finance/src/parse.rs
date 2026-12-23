//! Label-based extraction of one mobile-money message into a draft. Nothing here is confirmed:
//! every result is a draft the owner reviews, with the confidence the parser has in it.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

pub const PARSER_VERSION: u32 = 1;

/// The senders whose messages are transactions. A phone reads only these: promotions, banks and
/// everyone else are never loaded, so there is nothing to forget. A sender name can be spoofed, so
/// this limits what is read, it does not prove who wrote it; the owner confirms every row.
pub const TRANSACTION_SENDERS: &[&str] = &["MTNMobMoney", "MTNMoMo", "AIRTELMONEY", "AirtelMoney"];
const CENTS_PER_UNIT: i64 = 100;
const EAT_OFFSET_SECS: i32 = 3 * 3600;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provider {
    Mtn,
    Airtel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Sent,
    Paid,
    Received,
    LoanDisbursed,
    LoanRepayment,
    Utility,
    Withdrawal,
    WithdrawalRequested,
    Purchase,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Confidence {
    High,
    Medium,
    Low,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewState {
    Draft,
    Confirmed,
    Rejected,
}

/// Amounts are hundredths of a shilling because fees carry decimals.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Draft {
    pub provider: Provider,
    pub kind: Kind,
    pub amount_cents: i64,
    pub fee_cents: Option<i64>,
    pub balance_cents: Option<i64>,
    pub txn_id: Option<String>,
    pub occurred_at: Option<String>,
    /// The day the phone received the message (East Africa Time), for messages that carry no time.
    pub received_on: Option<String>,
    pub confidence: Confidence,
    pub review: ReviewState,
    pub parser_version: u32,
    /// An opaque code for who was paid or paid. Never the name or number itself.
    #[serde(default)]
    pub payee_code: Option<String>,
}

impl Draft {
    /// The same transaction can arrive as two messages (payment and receipt), so the id alone is not
    /// enough: the kind keeps a loan disbursement and its fee apart.
    pub fn dedupe_key(&self) -> Option<String> {
        self.txn_id
            .as_ref()
            .map(|id| format!("{:?}|{id}|{:?}", self.provider, self.kind))
    }

    /// Folds in a second message about the same transaction. A payment arrives as a receipt with
    /// the time and a statement with the fee, each missing what the other has. A balance with cents
    /// beats one rounded down by the other message.
    pub fn merge(&mut self, other: &Draft) {
        self.fee_cents = self.fee_cents.or(other.fee_cents);
        self.occurred_at = self
            .occurred_at
            .take()
            .or_else(|| other.occurred_at.clone());
        self.balance_cents = preferred_balance(self.balance_cents, other.balance_cents);
        self.received_on = self
            .received_on
            .take()
            .or_else(|| other.received_on.clone());
        self.confidence = confidence_of(&self.txn_id, &self.occurred_at);
        self.payee_code = self.payee_code.take().or_else(|| other.payee_code.clone());
    }
}

pub(crate) fn preferred_balance(current: Option<i64>, other: Option<i64>) -> Option<i64> {
    let has_cents = |balance: Option<i64>| balance.is_some_and(|c| c % CENTS_PER_UNIT != 0);
    if current.is_none() || (!has_cents(current) && has_cents(other)) {
        other
    } else {
        current
    }
}

/// One draft per transaction: messages sharing a key are merged, in first-seen order. A draft with
/// no transaction id cannot be matched and is kept as it is.
pub fn dedupe(drafts: Vec<Draft>) -> Vec<Draft> {
    let mut out: Vec<Draft> = Vec::new();
    let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for d in drafts {
        match d.dedupe_key().and_then(|k| at.get(&k).copied()) {
            Some(i) => out[i].merge(&d),
            None => {
                if let Some(k) = d.dedupe_key() {
                    at.insert(k, out.len());
                }
                out.push(d);
            }
        }
    }
    out
}

const OTP_MARKER: &str = "<#>";

const NUM: &str = r"(?:UGX\s*)*(\d[\d,]*(?:\.\d+)?)";

static DATETIME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{4}-\d{2}-\d{2})[ T](\d{2}:\d{2}:\d{2})").unwrap());
static TXN_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:transaction id|txn id|\bid)\s*:?\s*(\d{6,})").unwrap());
static FEE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)(?:fee|charge)\s*(?:of\s*)?:?\s*{NUM}")).unwrap());
static BALANCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)(?:new balance|balance is now|balance)\s*(?:is)?\s*:?\s*{NUM}"
    ))
    .unwrap()
});
static LOAN_REPAY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i){NUM}\s*has been\s*\S*\s*to repay")).unwrap());
static UTILITY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)amount:\s*{NUM}\s*UGX")).unwrap());
static VERB: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)you have (sent|paid|received)\b").unwrap());
static VERB_AMOUNT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)you have (?:sent|paid|received)\s+{NUM}")).unwrap());
static PAID_MERCHANT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)you have paid .*?UGX\s+(\d[\d,]*(?:\.\d+)?)").unwrap());
static ADVANCE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)you have \S+\s+{NUM}\s+with .*from MOMOADVANCE"
    ))
    .unwrap()
});
static WITHDRAWN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?i)\bhas \S+\s+{NUM}\s+at a fee of .*from your mobile money account"
    ))
    .unwrap()
});
static WITHDRAW_REQUEST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)requested a withdrawal of\s+{NUM}")).unwrap());
static BUNDLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)^\s*(?:bundle|airtime)\b.*?{NUM}")).unwrap());
static GENERIC_SENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)you have \S+\s+{NUM}\s+to\b")).unwrap());
static GENERIC_RECEIVED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i)you have \S+\s+{NUM}\s+from\b")).unwrap());
static FAILED: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)has failed|payment of .* failed").unwrap());

fn confidence_of(txn_id: &Option<String>, occurred_at: &Option<String>) -> Confidence {
    match (txn_id, occurred_at) {
        (Some(_), Some(_)) => Confidence::High,
        (Some(_), None) => Confidence::Medium,
        _ => Confidence::Low,
    }
}

pub fn provider_for(sender: &str) -> Option<Provider> {
    let s = sender.to_ascii_lowercase();
    if s.contains("airtel") {
        Some(Provider::Airtel)
    } else if s.contains("mtn") || s.contains("momo") {
        Some(Provider::Mtn)
    } else {
        None
    }
}

fn cents(s: &str) -> Option<i64> {
    let clean: String = s.chars().filter(|c| *c != ',').collect();
    let (whole, frac) = clean.split_once('.').unwrap_or((&clean, ""));
    let frac2 = format!("{frac:0<2}");
    Some(whole.parse::<i64>().ok()? * CENTS_PER_UNIT + frac2.get(..2)?.parse::<i64>().ok()?)
}

fn grab(re: &Regex, body: &str) -> Option<i64> {
    cents(re.captures(body)?.get(1)?.as_str())
}

fn classify(body: &str) -> Option<(Kind, i64)> {
    if FAILED.is_match(body) {
        return Some((Kind::Failed, 0));
    }
    if let Some(a) = grab(&LOAN_REPAY, body) {
        return Some((Kind::LoanRepayment, a));
    }
    if let Some(a) = grab(&ADVANCE, body) {
        return Some((Kind::LoanDisbursed, a));
    }
    if let Some(a) = grab(&UTILITY, body) {
        return Some((Kind::Utility, a));
    }
    if let Some(a) = grab(&WITHDRAW_REQUEST, body) {
        return Some((Kind::WithdrawalRequested, a));
    }
    if let Some(a) = grab(&WITHDRAWN, body) {
        return Some((Kind::Withdrawal, a));
    }
    if let Some(a) = grab(&BUNDLE, body) {
        return Some((Kind::Purchase, a));
    }
    let Some(verb) = VERB.captures(body) else {
        if let Some(a) = grab(&GENERIC_RECEIVED, body) {
            return Some((Kind::Received, a));
        }
        return Some((Kind::Sent, grab(&GENERIC_SENT, body)?));
    };
    let kind = match verb[1].to_ascii_lowercase().as_str() {
        "sent" => Kind::Sent,
        "received" => Kind::Received,
        _ => Kind::Paid,
    };
    // "You have paid <merchant> 901368 UGX 25,771": the first number is a merchant code.
    let amount = grab(&VERB_AMOUNT, body).or_else(|| grab(&PAID_MERCHANT, body))?;
    Some((kind, amount))
}

static PAID_NAME_FIRST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)you have paid\s+(\D.*?)\s+UGX\b").unwrap());
static AFTER_AMOUNT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"(?i){NUM}\s+(?:to|from|for)\s+(.+)")).unwrap());
static PARTY_END: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s+on \d{4}-|[\s.]+(?:fee|charge|new balance|balance|reason|id|your|at a fee)\b|\s\.|\.\s*$")
        .unwrap()
});
static PHONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]{9,}").unwrap());
const PHONE_DIGITS: usize = 9;

/// Who the money went to or came from, normalised so the same party reads the same twice. Personal
/// data: the caller turns it into a code at once and never stores or prints it.
pub fn counterparty(kind: Kind, body: &str) -> Option<String> {
    if !matches!(
        kind,
        Kind::Sent | Kind::Paid | Kind::Received | Kind::Purchase
    ) {
        return None;
    }
    let party = PAID_NAME_FIRST
        .captures(body)
        .map(|c| c[1].to_string())
        // "paid UGX 900 to X ... UGX 0" is an amount first, not a name first.
        .filter(|p| !p.to_ascii_lowercase().starts_with("ugx"))
        .or_else(|| AFTER_AMOUNT.captures(body).map(|c| c[2].to_string()))?;
    let party = PARTY_END.split(&party).next().unwrap_or_default();
    // A number outlives a renamed contact; its last digits match with or without the country code.
    if let Some(number) = PHONE.find(party) {
        let n = number.as_str();
        return Some(n[n.len() - PHONE_DIGITS..].to_string());
    }
    let name = party
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    (!name.is_empty()).then_some(name)
}

/// One-time-code messages are never parsed or stored. Only the `<#>` app-hash marker at the very
/// start of the message is recognised, as the SMS Retriever format requires: a transaction that
/// carries the marker in text a sender controls is not a code. A code message without the marker is
/// not detected here, and is counted as unreadable because it carries no transaction.
pub fn is_one_time_code(body: &str) -> bool {
    body.trim_start().starts_with(OTP_MARKER)
}

/// True when the marker appears anywhere. The redactor uses this stricter test so that no message
/// containing the marker ever leaves the phone.
pub fn contains_one_time_marker(body: &str) -> bool {
    body.contains(OTP_MARKER)
}

/// None means "not a transaction message" (promotion, notice), which is not an error.
/// Like `parse`, and records the day the message arrived, which dates a message with no time in it.
pub fn parse_at(sender: &str, body: &str, received_ms: i64) -> Option<Draft> {
    if is_one_time_code(body) {
        return None;
    }
    let mut d = parse(sender, body)?;
    d.received_on = day_of(received_ms);
    Some(d)
}

fn day_of(ms: i64) -> Option<String> {
    let eat = chrono::FixedOffset::east_opt(EAT_OFFSET_SECS)?;
    let t = chrono::DateTime::from_timestamp_millis(ms)?.with_timezone(&eat);
    Some(t.format("%Y-%m-%d").to_string())
}

pub fn parse(sender: &str, body: &str) -> Option<Draft> {
    let provider = provider_for(sender)?;
    let (kind, amount_cents) = classify(body)?;
    let txn_id = TXN_ID.captures(body).map(|c| c[1].to_string());
    let occurred_at = DATETIME
        .captures(body)
        .map(|c| format!("{} {}", &c[1], &c[2]));
    let confidence = confidence_of(&txn_id, &occurred_at);
    Some(Draft {
        provider,
        kind,
        amount_cents,
        fee_cents: grab(&FEE, body),
        // An advance message reports the advance's own balance, not the wallet's.
        balance_cents: grab(&BALANCE, body).filter(|_| kind != Kind::LoanDisbursed),
        txn_id,
        occurred_at,
        received_on: None,
        confidence,
        review: ReviewState::Draft,
        parser_version: PARSER_VERSION,
        payee_code: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sent_message_fields() {
        let b = "You have sent UGX 32,000 to <NAME>, 0700000000 on 2026-03-04 10:11:12, fee: 218. Reason: . New balance: 80,455. ID :47152250553.";
        let d = parse("MTNMobMoney", b).unwrap();
        assert_eq!(
            (d.kind, d.amount_cents, d.fee_cents, d.balance_cents),
            (Kind::Sent, 3_200_000, Some(21_800), Some(8_045_500))
        );
        assert_eq!(d.txn_id.as_deref(), Some("47152250553"));
        assert_eq!(d.confidence, Confidence::High);
    }

    #[test]
    fn merchant_code_is_not_the_amount() {
        let b = "You have paid <NAME> 901368 UGX 25,771.  Fee: UGX 0.  New balance: UGX 605.10. ID: 19702351163.";
        let d = parse("MTNMobMoney", b).unwrap();
        assert_eq!(
            (d.amount_cents, d.fee_cents, d.balance_cents),
            (2_577_100, Some(0), Some(60_510))
        );
    }

    #[test]
    fn the_marker_is_the_only_code_rule_and_unmarked_codes_parse_to_nothing() {
        assert!(is_one_time_code("<#> Your code is 123456"));
        assert!(!is_one_time_code("You have sent UGX 1,000 to <NAME>"));
        for body in [
            "Your verification code is 123456. Never share your PIN.",
            "Use 482913 to confirm your MoMo login. Valid for 5 minutes.",
            "Your one time code: 556677",
        ] {
            assert!(!is_one_time_code(body));
            assert!(parse("MTNMobMoney", body).is_none(), "{body}");
        }
    }

    #[test]
    fn a_marker_inside_a_transaction_is_not_a_code() {
        let b = "You have received UGX 500,000 from <NAME>. Reason: <#> rent. ID: 1000000099.";
        assert!(!is_one_time_code(b));
        assert!(contains_one_time_marker(b));
        assert!(parse_at("MTNMobMoney", b, 0).is_some());
        assert!(is_one_time_code("  \n<#> code 1"));
        assert!(parse_at("MTNMobMoney", &format!("<#> {b}"), 0).is_none());
    }

    #[test]
    fn the_same_party_reads_the_same_whatever_the_message_shape() {
        let party = |b: &str| parse("MTNMobMoney", b).and_then(|d| counterparty(d.kind, b));
        let number = Some("700000000".to_string());
        assert_eq!(
            party(
                "You have sent UGX 32,000 to PAT DOE, 0700000000 on 2026-03-04 10:11:12, fee: 218. ID :47152250553."
            ),
            number
        );
        assert_eq!(
            party(
                "You have received UGX 5,000 from PAT DOE, 256700000000 on 2026-03-05 09:00:00. ID: 1000000002."
            ),
            number
        );
        assert_eq!(
            party("You have paid Corner Shop 901368 UGX 25,771.  Fee: UGX 0. ID: 19702351163."),
            Some("corner shop 901368".into())
        );
        assert_eq!(
            party(
                "You have paid UGX 900 to  CORNER  SHOP . on 2026-03-05 09:00:00. ID: 1000000003."
            ),
            Some("corner shop".into())
        );
        assert_eq!(
            party(
                "You have received UGX 5,000 from PAT DOE  on 2026-03-05 09:00:00. ID: 1000000004."
            ),
            Some("pat doe".into())
        );
        assert_eq!(
            counterparty(
                Kind::Paid,
                "PAID.TID 100. UGX 9,000 to CORNER SHOP Charge UGX 100. Bal UGX 9."
            ),
            Some("corner shop".into())
        );
    }

    #[test]
    fn an_amount_is_never_taken_for_the_payee() {
        let b = "You have paid UGX 123456789 to CORNER SHOP. Fee: UGX 0. New balance: UGX 9. ID: 1000000003.";
        assert_eq!(counterparty(Kind::Paid, b), Some("corner shop".into()));
        counterparty(
            Kind::Sent,
            "You have sent UGX 1,000 to PAT, ٠٧٠٠٠٠٠٠٠٠ on 2026-03-04 09:00:00.",
        );
    }

    #[test]
    fn promotions_are_not_transactions() {
        assert!(parse("MoMoGlobal", "Pay for <NAME> with MoMo! Dial *677#").is_none());
        assert!(parse("DFCUBANK", "You have paid UGX 5 ID: 1234567").is_none());
    }
}
