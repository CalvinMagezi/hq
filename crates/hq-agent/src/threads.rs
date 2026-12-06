//! Text helpers for the chat overlay.

/// Strip a leading `<hq-context>…</hq-context>` block prepended by the web chat overlay.
pub fn strip_hq_context(s: &str) -> String {
    let trimmed = s.trim_start();
    if let Some(rest) = trimmed.strip_prefix("<hq-context>")
        && let Some(end) = rest.find("</hq-context>")
    {
        return rest[end + "</hq-context>".len()..].trim_start().to_string();
    }
    s.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strip_hq_context_removes_leading_block_only() {
        assert_eq!(
            strip_hq_context("<hq-context>{\"a\":1}</hq-context>\n\nhi"),
            "hi"
        );
        assert_eq!(
            strip_hq_context("plain <hq-context>x</hq-context>"),
            "plain <hq-context>x</hq-context>"
        );
    }
}
