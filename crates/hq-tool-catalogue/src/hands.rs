//! Puts `hq_tools::connected_work` around the calls of the connected tools
//! (`hq_tools_web::remote_mcp::Around`).

use anyhow::Result;
use async_trait::async_trait;
use hq_tools::connected_work;
use hq_tools_web::remote_mcp::{self, SendCall};
use serde_json::{Value, json};

pub(crate) struct Hands(pub connected_work::Around);

#[async_trait]
impl remote_mcp::Around for Hands {
    fn check(&self, args: &Value) -> Result<(), String> {
        self.0.check(args)
    }

    async fn run(&self, name: &str, args: &Value, send: SendCall<'_>) -> Result<Value> {
        let outgoing = self.0.outgoing(name, args)?;
        let given = match &outgoing.args {
            Value::Null => json!({}),
            args => args.clone(),
        };
        let result = send(given).await;
        self.0
            .after(name, remote_mcp::item_of(name), args, outgoing, result)
    }
}
