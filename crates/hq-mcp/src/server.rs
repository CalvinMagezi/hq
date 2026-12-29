//! MCP stdio server — implements the rmcp `ServerHandler` trait.

use hq_tool_api::registry::ToolRegistry;
use rmcp::ErrorData;
use rmcp::handler::server::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, Implementation, ListResourcesResult, ListToolsResult,
    PaginatedRequestParams, ProtocolVersion, ReadResourceRequestParams, ReadResourceResponse,
    ReadResourceResult, ServerCapabilities, ServerConfig,
};
use rmcp::service::{RequestContext, RoleServer};
use std::borrow::Cow;
use std::sync::Arc;

use crate::gateway;

/// The MCP server handler. Holds a shared reference to the tool registry.
#[derive(Clone)]
pub struct HqMcpServer {
    registry: Arc<ToolRegistry>,
    /// Opened once at construction and reused for gateway telemetry on every
    /// `hq_call` invocation. `Database` wraps an r2d2 pool and is cheap to clone.
    db: hq_db::Database,
    /// `Some` narrows the connection to these tools (a scoped key's allowlist).
    /// A scoped server also sends no catalog in `instructions`, like the HTTP
    /// transport, so it does not advertise tools the client cannot call.
    allowed: Option<&'static [&'static str]>,
}

/// Clients negotiate down to this, so the wire format stays what existing clients were built against.
const PROTOCOL_VERSIONS: &[ProtocolVersion] = &[ProtocolVersion::V_2024_11_05];

impl HqMcpServer {
    pub fn new(registry: Arc<ToolRegistry>, db: hq_db::Database) -> Self {
        Self {
            registry,
            db,
            allowed: None,
        }
    }

    /// Limit this server to `allowed` (for example [`gateway::tasks_allowlist()`]).
    pub fn with_allowlist(mut self, allowed: &'static [&'static str]) -> Self {
        self.allowed = Some(allowed);
        self
    }

    /// Start serving over stdin/stdout using the rmcp transport.
    pub async fn serve_stdio(self) -> anyhow::Result<()> {
        let transport = rmcp::transport::stdio();
        let server = rmcp::serve_server(self, transport).await?;
        server.waiting().await?;
        Ok(())
    }
}

impl ServerHandler for HqMcpServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_resources()
                .build(),
        )
        .with_protocol_version(ProtocolVersion::V_2024_11_05)
        .with_server_info(Implementation::new("agent-hq", env!("CARGO_PKG_VERSION")))
        .with_instructions(match self.allowed {
            None => gateway::server_instructions(&self.registry),
            Some(allowed) if allowed == gateway::tasks_allowlist() => {
                gateway::tasks_scope_instructions()
            }
            Some(_) => gateway::SCOPED_INSTRUCTIONS.to_string(),
        })
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(PROTOCOL_VERSIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        Ok(ListToolsResult::with_all_items(
            gateway::create_gateway_tools_scoped(&self.registry, self.allowed),
        ))
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        let shown = crate::show::available(&self.registry, self.allowed, &Default::default());
        from_value(crate::show::resources(shown))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        let page = crate::show::read_resource(&request.uri)
            .ok_or_else(|| ErrorData::resource_not_found("Resource not found", None))?;
        from_value::<ReadResourceResult>(page).map(ReadResourceResponse::from)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        // A pane HQ launched carries its session id, so what it calls is marked as spawned.
        let marked = std::env::var(hq_tools::harness_session::SESSION_ENV)
            .ok()
            .filter(|id| !id.trim().is_empty())
            .and_then(|id| gateway::mark_spawned_session(request.arguments.as_ref(), &id));
        // The client's own name, which the folder rules (`egress.rules`) match on.
        let client = context.peer.peer_info().map(|i| i.client_info.name.clone());
        gateway::dispatch_for(
            &self.registry,
            request.name.as_ref(),
            marked.as_ref().or(request.arguments.as_ref()),
            &self.db,
            self.allowed,
            gateway::Caller {
                client_name: client.as_deref(),
                ..Default::default()
            },
        )
        .await
        .map(CallToolResponse::from)
    }
}

/// One of the answers `show` writes as JSON, as the type the stdio transport sends.
fn from_value<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> Result<T, ErrorData> {
    serde_json::from_value(value).map_err(|e| ErrorData::internal_error(e.to_string(), None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hq_tool_api::registry::HqTool;

    struct Stub {
        name: String,
        description: String,
        category: String,
    }

    #[async_trait::async_trait]
    impl HqTool for Stub {
        fn name(&self) -> &str {
            &self.name
        }
        fn description(&self) -> &str {
            &self.description
        }
        fn category(&self) -> &str {
            &self.category
        }
        fn parameters(&self) -> serde_json::Value {
            serde_json::json!({})
        }
        async fn execute(&self, _: serde_json::Value) -> anyhow::Result<serde_json::Value> {
            Ok(serde_json::json!("ok"))
        }
    }

    fn server_with_stub_registry() -> HqMcpServer {
        let mut registry = ToolRegistry::new();
        for i in 0..208 {
            registry.register(Box::new(Stub {
                name: format!("tool_number_{i:03}"),
                description:
                    "Performs a representative operation against the configured backend and \
                     returns the resulting payload for the caller to inspect"
                        .into(),
                category: format!("category_{}", i % 43),
            }));
        }
        // Instructions never touch the database; in-memory keeps the test
        // free of filesystem setup.
        let db = hq_db::Database::open_memory().unwrap();
        HqMcpServer::new(Arc::new(registry), db)
    }

    /// A scoped stdio server must not advertise the catalog: the client cannot call
    /// most of it, and the names alone tell it what a wider key would reach.
    #[test]
    fn a_scoped_server_sends_no_catalog() {
        let server = server_with_stub_registry().with_allowlist(gateway::tasks_allowlist());
        let info = server.get_info();
        let text = info.instructions.clone().unwrap_or_default();
        assert_eq!(text, gateway::tasks_scope_instructions());
        assert!(text.starts_with(gateway::SCOPED_INSTRUCTIONS));
        assert!(!text.contains("tool_number_"));

        let open = server_with_stub_registry()
            .get_info()
            .instructions
            .unwrap_or_default();
        assert!(
            open.contains("Categories: "),
            "the unscoped server names the categories"
        );
    }

    /// Instructions ship on every MCP handshake, and a client cuts a long block: the old catalog
    /// ran to 24 KB and was cut after a few categories. Mutation: the catalog comes back.
    #[test]
    fn instructions_stay_short_and_name_the_categories() {
        let server = server_with_stub_registry();
        let instructions = gateway::server_instructions(&server.registry);
        assert!(
            instructions.len() < 2048,
            "instructions are {} bytes",
            instructions.len()
        );
        assert!(!instructions.contains("tool_number_000"), "no tool lines");
        assert!(instructions.contains("Categories: "));
    }

    #[test]
    fn the_task_protocol_is_in_the_instructions_exactly_when_tasks_are() {
        let without = gateway::server_instructions(&server_with_stub_registry().registry);
        assert!(
            !without.contains("Working on tasks"),
            "no task tools, no task protocol"
        );

        let mut registry = ToolRegistry::new();
        registry.register(Box::new(Stub {
            name: "task_claim".into(),
            description: "claim".into(),
            category: "tasks".into(),
        }));
        for name in ["work_board", "trail_marks"] {
            registry.register(Box::new(Stub {
                name: name.into(),
                description: name.into(),
                category: "tasks".into(),
            }));
        }
        let with = gateway::server_instructions(&registry);
        assert!(with.contains("## Working on tasks"));
        for needed in [
            "task_next",
            "task_claim",
            "lease",
            "task_heartbeat",
            "checkpoint",
            "task_release",
            "ready_for_review",
            "blocked",
            "work_board",
            "trail_marks",
        ] {
            assert!(with.contains(needed), "the protocol must mention {needed}");
        }
        assert!(
            with.len() < 2048,
            "the protocol and the rest fit under 2 KB: {} bytes",
            with.len()
        );
    }

    #[test]
    fn instructions_name_both_gateway_tools() {
        let server = server_with_stub_registry();
        let instructions = gateway::server_instructions(&server.registry);
        assert!(instructions.contains("hq_discover("));
        assert!(instructions.contains("hq_call(tool, args)"));
    }
}
