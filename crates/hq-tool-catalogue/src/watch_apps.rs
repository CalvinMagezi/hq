//! How a watch reads a connected app (`hq_core::watch::WatchApps`): one call that lists items, the
//! same one the chat could make without asking. A call that sends, changes or would raise a card is
//! refused on every look, not only when the watch is made.

use std::path::PathBuf;
use std::sync::Arc;

use hq_core::config::{HqConfig, RemoteMcpServer};
use hq_core::watch::WatchApps;
use hq_tool_api::registry::HqTool;
use hq_tools::lockbox::door::Door;
use hq_tools_web::remote_mcp::{self, RemoteMcpCaller};
use serde_json::{Value, json};

/// The `remote_mcp` servers as they are now: a watch outlives any one reading of the config.
type Servers = fn() -> anyhow::Result<Vec<RemoteMcpServer>>;

fn configured() -> anyhow::Result<Vec<RemoteMcpServer>> {
    Ok(hq_db::bridge_setup::resolve_remote_mcp(
        &HqConfig::load_cached()?,
    ))
}

struct Apps {
    vault: PathBuf,
    servers: Servers,
}

/// The connected apps of a running HQ: its `remote_mcp` servers and the owner's Google sign-in.
pub fn watch_apps(vault: PathBuf) -> Arc<dyn WatchApps> {
    Arc::new(Apps {
        vault,
        servers: configured,
    })
}

impl Apps {
    async fn ask(&self, server: &str, tool: &str, input: &Value) -> anyhow::Result<Value> {
        let input = match input {
            Value::Null => json!({}),
            other => other.clone(),
        };
        if server == "google" {
            let call = json!({ "method": tool, "params": input });
            if !hq_tools::google::only_looks(&call) {
                anyhow::bail!("`{tool}` changes something at Google; a watch only reads");
            }
            return hq_tools::google::GoogleTool::new(self.vault.clone(), Door::Chat)
                .execute(call)
                .await;
        }
        let servers = (self.servers)()?;
        let Some(found) = servers.iter().find(|s| s.name == server) else {
            let names: Vec<&str> = servers.iter().map(|s| s.name.as_str()).collect();
            anyhow::bail!(
                "no connected app is called `{server}`; there are: google, {}",
                names.join(", ")
            );
        };
        let gateway = format!("{server}_call");
        let call = json!({ "tool": tool, "args": input });
        if remote_mcp::asks_owner(RemoteMcpCaller::Agent, &gateway, &call) {
            anyhow::bail!(
                "`{tool}` would ask the owner first, so it cannot be repeated on its own: a watch \
                 only reads"
            );
        }
        remote_mcp::call_named_server(found, tool, input).await
    }
}

impl WatchApps for Apps {
    fn read(&self, server: &str, tool: &str, input: &Value) -> Result<Value, String> {
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|_| "connected apps cannot be read from here".to_string())?;
        runtime
            .block_on(self.ask(server, tool, input))
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_partial_json, method};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    static URL: std::sync::OnceLock<String> = std::sync::OnceLock::new();

    fn fake() -> anyhow::Result<Vec<RemoteMcpServer>> {
        Ok(serde_json::from_value(json!([
            { "name": "hq_zoho", "url": URL.get().cloned().unwrap_or_default() }
        ]))?)
    }

    fn mail(tool: &str) -> Value {
        json!({ "body": { "service_name": "ZohoMail", "tool_name": tool, "arguments": {} } })
    }

    /// A look runs on a blocking thread, reaches the server, and can only read.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_look_lists_from_the_server_and_never_sends() {
        let server = MockServer::start().await;
        let answer = |v: Value| {
            ResponseTemplate::new(200)
                .set_body_json(json!({ "jsonrpc": "2.0", "id": "x", "result": v }))
        };
        Mock::given(method("POST"))
            .and(body_partial_json(json!({ "method": "tools/list" })))
            .respond_with(answer(json!({ "tools": [] })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(body_partial_json(json!({ "method": "tools/call" })))
            .respond_with(answer(json!({ "content": [
                { "type": "text", "text": "{\"data\":[{\"messageId\":\"1\"}]}" }
            ]})))
            .expect(1)
            .mount(&server)
            .await;
        URL.set(server.uri()).unwrap();
        let apps = Apps {
            vault: PathBuf::new(),
            servers: fake,
        };

        let (read, sent, gone) = tokio::task::spawn_blocking(move || {
            let run = |app: &str, tool: &str| apps.read(app, "ZohoMCP_executeTool", &mail(tool));
            (
                run("hq_zoho", "ZohoMail_listEmails"),
                run("hq_zoho", "ZohoMail_sendEmail"),
                run("hq_nothing", "ZohoMail_listEmails"),
            )
        })
        .await
        .unwrap();

        assert_eq!(read.unwrap()["data"][0]["messageId"], "1");
        assert!(sent.unwrap_err().contains("only reads"));
        assert!(gone.unwrap_err().contains("hq_zoho"));
    }
}
