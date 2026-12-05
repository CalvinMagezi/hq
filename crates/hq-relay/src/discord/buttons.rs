//! Status embed and parsers for buttons on older messages.

use super::*;

/// Build a rich status embed for the !status and /status commands.
pub fn build_status_embed(model: &str, message_count: usize) -> CreateEmbed {
    CreateEmbed::new()
        .title("HQ Status")
        .field("Model", model, true)
        .field("Messages", message_count.to_string(), true)
        .colour(serenity::model::Colour::from_rgb(53, 181, 68))
}

const EMAIL_SEND_PREFIX: &str = "email_send_";
const EMAIL_SKIP_PREFIX: &str = "email_skip_";
const VALUE_APPROVE_PREFIX: &str = "value_approve_";
const VALUE_DISMISS_PREFIX: &str = "value_dismiss_";

/// Parse an email-triage button custom_id back to (action, token).
pub(crate) fn parse_email_button_id(custom_id: &str) -> Option<(&str, &str)> {
    if let Some(id) = custom_id.strip_prefix(EMAIL_SEND_PREFIX) {
        Some(("send", id))
    } else if let Some(id) = custom_id.strip_prefix(EMAIL_SKIP_PREFIX) {
        Some(("skip", id))
    } else {
        None
    }
}

/// Parse a value-bus button custom_id back to (action, token).
pub(crate) fn parse_value_button_id(custom_id: &str) -> Option<(&str, &str)> {
    if let Some(id) = custom_id.strip_prefix(VALUE_APPROVE_PREFIX) {
        Some(("approve", id))
    } else if let Some(id) = custom_id.strip_prefix(VALUE_DISMISS_PREFIX) {
        Some(("dismiss", id))
    } else {
        None
    }
}

/// Bounds and character-class validation for tokens embedded in Discord button
/// custom_ids (email token, value-bus token). Shared by all
/// interaction-dispatch branches to prevent custom_id injection into downstream
/// vault/db lookups.
pub(super) fn is_valid_button_token(id: &str) -> bool {
    id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn email_button_id_round_trips() {
        assert_eq!(
            parse_email_button_id("email_send_a1b2c3"),
            Some(("send", "a1b2c3"))
        );
        assert_eq!(
            parse_email_button_id("email_skip_a1b2c3"),
            Some(("skip", "a1b2c3"))
        );
        assert_eq!(parse_email_button_id("value_approve_a1b2c3"), None);
        assert_eq!(parse_email_button_id("approve_prop-1"), None);
    }

    #[test]
    fn value_button_id_round_trips() {
        assert_eq!(
            parse_value_button_id("value_approve_a1b2c3d4"),
            Some(("approve", "a1b2c3d4"))
        );
        assert_eq!(
            parse_value_button_id("value_dismiss_a1b2c3d4"),
            Some(("dismiss", "a1b2c3d4"))
        );
        assert_eq!(parse_value_button_id("email_send_a1b2c3d4"), None);
        assert_eq!(parse_value_button_id("skip_prop-1"), None);
    }

    #[test]
    fn button_token_validation_matches_existing_proposal_id_rigor() {
        assert!(is_valid_button_token("abc-123_XYZ"));
        assert!(is_valid_button_token(&"a".repeat(64)));
        assert!(!is_valid_button_token(&"a".repeat(65)));
        assert!(!is_valid_button_token("tok;rm -rf"));
        assert!(!is_valid_button_token("tok/with/slash"));
    }
}
