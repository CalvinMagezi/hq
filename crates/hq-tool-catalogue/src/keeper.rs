//! The owner's permission in front of a remote MCP server that is used with one of their sign-ins.
//! Whoever comes in over MCP is held to what `lockbox_call` and `google` hold them to: looking after
//! one yes, changing only with the owner's yes to exactly that call.

use anyhow::{Result, bail};
use async_trait::async_trait;
use hq_lockbox::{Access, Opened};
use hq_tools::lockbox::door::{Door, NOT_FROM_HERE};
use hq_tools::owner_attestation;
use hq_tools_web::remote_mcp::Keeper;
use serde_json::Value;

pub(crate) struct AtTheDoor(pub Door);

#[async_trait]
impl Keeper for AtTheDoor {
    async fn open(&self, item: &str, args: &Value, looks: bool, what: &str) -> Result<Opened> {
        let approved = owner_attestation::granted(args);
        if !looks && !approved {
            bail!(
                "{NOT_FROM_HERE} If this call only looks, list the server's tools first: HQ goes by what the server says of each."
            );
        }
        let access = if looks { Access::Read } else { Access::Change };
        let lockbox = hq_lockbox::installed()?;
        let item = lockbox.meta(item)?;
        self.0
            .open(&lockbox, args, &item, access, what, approved)
            .await
    }
}
