//! Per-turn caller awareness block for Telegram relay dispatch.

use hq_core::identity::RequestIdentity;

/// Runtime facts about this HQ instance.
#[derive(Debug, Clone)]
pub struct InstanceMeta {
    pub hostname: String,
    pub vault_path: String,
    pub relay_model: String,
}

/// Who is speaking on Telegram this turn.
#[derive(Debug, Clone)]
pub struct CallerContext {
    pub identity: RequestIdentity,
    pub display_name: String,
    pub owner_name: String,
    pub owner_chat_id: i64,
    pub caller_chat_id: i64,
    pub instance: InstanceMeta,
}

/// Markdown block prepended to the system prompt.
pub fn build_caller_block(ctx: &CallerContext) -> String {
    format!(
        r#"## HQ Instance (read first)

- **Instance**: Agent-HQ relay on {hostname}
- **Vault**: `{vault_path}`
- **Owner**: {owner_name} (telegram:{owner_chat_id}) — this is whose personal assistant you are
- **Caller**: {display_name} — role: owner, session: {session_key}
- **Channel**: Telegram DM, chat_id {caller_chat_id}
- **Relay model**: `{relay_model}`
"#,
        hostname = ctx.instance.hostname,
        vault_path = ctx.instance.vault_path,
        owner_name = ctx.owner_name,
        owner_chat_id = ctx.owner_chat_id,
        display_name = ctx.display_name,
        session_key = ctx.identity.session_key,
        caller_chat_id = ctx.caller_chat_id,
        relay_model = ctx.instance.relay_model,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_core::identity::RequestIdentity;

    #[test]
    fn the_block_names_the_owner_and_the_caller() {
        let mut identity = RequestIdentity::from_telegram(456);
        identity.user_name = "Alex".into();
        let block = build_caller_block(&CallerContext {
            identity,
            display_name: "Alex".into(),
            owner_name: "Alex".into(),
            owner_chat_id: 456,
            caller_chat_id: 456,
            instance: InstanceMeta {
                hostname: "testhost".into(),
                vault_path: "/vault".into(),
                relay_model: "qwen".into(),
            },
        });
        assert!(block.contains("Alex"));
        assert!(block.contains("role: owner"));
        assert!(!block.contains("Guest"));
    }
}
