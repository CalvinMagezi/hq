//! The status embed.

use super::*;

/// Build a rich status embed for the !status and /status commands.
pub fn build_status_embed(model: &str, message_count: usize) -> CreateEmbed {
    CreateEmbed::new()
        .title("HQ Status")
        .field("Model", model, true)
        .field("Messages", message_count.to_string(), true)
        .colour(serenity::model::Colour::from_rgb(53, 181, 68))
}
