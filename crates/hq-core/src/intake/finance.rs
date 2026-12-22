//! Is a piece of mail about money? Decided on this device, from sender, subject and preview,
//! before anything about it can reach a model. A false positive only means no model reads that
//! mail, so the rules lean wide.

use regex::Regex;
use std::sync::LazyLock;

static WORDS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?ix)\b(
            invoices?|receipts?|statements?|payslips?|salary|salaries|payments?|paid|
            transactions?|remittance|tax(es)?|ura|paye|vat|banks?|banking|loans?|
            balances?\sdue|amount\sdue|bills?|billing|mobile\smoney|momo|airtel\smoney|
            refunds?|overdraft|deposits?|withdraw(al|als|n)?|payout
        )\b",
    )
    .expect("finance words")
});

/// An amount of money: a currency beside a number, either way round.
static AMOUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)((\b(ugx|ush|usd|kes|tzs|rwf|eur|gbp)|[$€£])\s?\d)|(\d[\d,.]*\s?(ugx|usd|kes|/=))",
    )
    .expect("finance amount")
});

/// Whether any of the parts reads like money.
pub fn is_finance(parts: &[&str]) -> bool {
    parts.iter().any(|part| {
        // An address such as `no-reply@ura.go.ug` or `billing@example.com` counts by its words.
        let spaced = part.replace(['@', '.', '_', '-'], " ");
        WORDS.is_match(&spaced) || AMOUNT.is_match(part)
    })
}

/// Whether the text names a sum of money.
pub fn has_amount(text: &str) -> bool {
    AMOUNT.is_match(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_mail_is_finance() {
        for parts in [
            ["billing@example.com", "Your account", ""],
            ["noreply@ura.go.ug", "Notice", ""],
            ["A Shop <hello@example.com>", "Invoice 104", ""],
            [
                "x@example.com",
                "Hello",
                "You have received UGX 50,000 from",
            ],
            ["x@example.com", "Order", "Total $12 was charged"],
            ["x@example.com", "Order", "45,000/= due Friday"],
            ["MTN Mobile Money <x@example.com>", "Alert", ""],
        ] {
            assert!(is_finance(&parts), "{parts:?}");
        }
    }

    #[test]
    fn ordinary_mail_is_not() {
        for parts in [
            [
                "Sam <sam@example.com>",
                "Tomorrow's sync",
                "Can we move it to 3?",
            ],
            [
                "pm@example.com",
                "Partnership proposal",
                "Draft attached for review",
            ],
            ["news@example.com", "Taxonomy of birds", "A billion stars"],
        ] {
            assert!(!is_finance(&parts), "{parts:?}");
        }
    }
}
