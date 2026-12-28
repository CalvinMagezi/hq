//! The owner's permission in front of a remote MCP server that is used with one of their sign-ins.
//! Whoever comes in over MCP is held to what `lockbox_call` and `google` hold them to: looking and saving
//! after one yes or as far as the owner's level goes, acting only with the owner's yes to exactly that call.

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
    async fn open(&self, item: &str, args: &Value, needs: Access, what: &str) -> Result<Opened> {
        let approved = owner_attestation::granted(args);
        if needs == Access::Act && !approved {
            if let Ok(lockbox) = hq_lockbox::installed() {
                self.0.refused_without_yes(&lockbox, args, item, what);
            }
            bail!(
                "{NOT_FROM_HERE} If this call only looks, list the server's tools first: HQ goes by what the server says of each."
            );
        }
        let lockbox = hq_lockbox::installed()?;
        let item = lockbox.meta(item)?;
        self.0
            .open(&lockbox, args, &item, needs, what, approved)
            .await
    }
}
