//! The one list of HQ's tools.
//!
//! HQ has two places that hand tools to a model: the MCP server (`hq-mcp`, for outside agents and
//! helpers) and the native chat session (`hq-agent`, the owner's own chat). Each used to keep its
//! own hand-written list of constructor calls, and the two drifted: a tool wired into one was
//! missing from the other and a comment explained why. This crate is the single list.
//!
//! A [`ToolSpec`] is one group of tools: the surfaces that carry it, whether it needs the
//! database, whether the self-management table can withhold it from a turn, and the function that
//! builds it from [`ToolServices`]. [`build_tools`] walks the list for one surface. Both registries
//! call it and nothing else, and `tests/wiring.rs` fails if either of them names a tool factory
//! again.
//!
//! A surface difference is written once, in the group's own factory (the chat gets its origin and
//! its thread, the MCP server gets none), instead of as two call sites that must be kept alike.

mod chat;
mod explain;
mod groups;
mod hands;
mod keeper;
mod services;
mod watch_apps;

pub use chat::run_origin;

/// The one tool outside the `remote_mcp` category that is built by its group. A server whose
/// connected tools change adds and drops it with them.
pub const WITH_THE_CONNECTED: &str = hq_tools::connected_work::sent::TOOL;
pub use services::{ChatTurn, FileState, SecretIntake, Surface, ToolServices};
pub use watch_apps::watch_apps;

use hq_tool_api::registry::HqTool;

/// Which surfaces carry a group of tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surfaces {
    /// The MCP server only (outside agents and helpers).
    Mcp,
    /// The owner's native chat only.
    Chat,
    /// Both.
    Both,
}

impl Surfaces {
    /// Whether `surface` carries the group.
    pub fn includes(self, surface: Surface) -> bool {
        matches!(
            (self, surface),
            (Surfaces::Both, _) | (Surfaces::Mcp, Surface::Mcp) | (Surfaces::Chat, Surface::Chat)
        )
    }
}

/// One group of tools and how to build it.
pub struct ToolSpec {
    /// A short stable name for the group, used in tests and in `explain` output.
    pub id: &'static str,
    pub surfaces: Surfaces,
    /// The group is left out when there is no database (a chat started without one).
    pub needs_db: bool,
    /// On the chat, drop the tools `hq_core::self_management` withholds from this turn's
    /// provenance (a turn nobody typed has no tool that changes HQ itself).
    pub gated: bool,
    pub build: fn(&ToolServices) -> Vec<Box<dyn HqTool>>,
}

/// Every group, in the order the chat has always listed them. Add a tool by adding it to a group
/// (or a group here), never to a registry.
pub fn catalogue() -> &'static [ToolSpec] {
    groups::CATALOGUE
}

/// Build every tool the surface in `services` carries, in catalogue order.
pub fn build_tools(services: &ToolServices) -> Vec<Box<dyn HqTool>> {
    apply_process_settings(services);
    let mut out: Vec<Box<dyn HqTool>> = Vec::new();
    for spec in catalogue() {
        if !spec.surfaces.includes(services.surface) {
            continue;
        }
        if spec.needs_db && services.db.is_none() {
            continue;
        }
        let mut tools = (spec.build)(services);
        if let (true, Some(chat)) = (spec.gated, &services.chat) {
            tools.retain(|t| {
                !hq_core::self_management::is_withheld(t.name(), chat.provenance)
                    || chat.allowed.iter().any(|a| a == t.name())
            });
        }
        out.extend(tools);
    }
    out
}

/// The tools of the group `id` alone, for a server that rebuilds one group while it runs.
pub fn build_group(id: &str, services: &ToolServices) -> Vec<Box<dyn HqTool>> {
    catalogue()
        .iter()
        .filter(|s| s.id == id && s.surfaces.includes(services.surface))
        .filter(|s| !s.needs_db || services.db.is_some())
        .flat_map(|s| (s.build)(services))
        .collect()
}

/// Which group builds `tool` for the surface in `services`, and the tool's category. It builds
/// every group to find out, so it is for tests and the `explain_tool_visibility` call, not a hot
/// path.
pub fn find_tool(services: &ToolServices, tool: &str) -> Option<(&'static str, String)> {
    apply_process_settings(services);
    catalogue()
        .iter()
        .filter(|s| s.surfaces.includes(services.surface))
        .filter(|s| !s.needs_db || services.db.is_some())
        .find_map(|s| {
            (s.build)(services)
                .iter()
                .find(|t| t.name() == tool)
                .map(|t| (s.id, t.category().to_string()))
        })
}

/// The few settings a tool reads from a process-wide cell rather than from its own fields. They
/// are set here, once per build and for either surface, instead of in each registry. The cells are
/// listed in `docs/techdebt/tool-services-globals.md` with what it takes to retire them.
fn apply_process_settings(services: &ToolServices) {
    // Search through another HQ when this machine's engines are blocked (`web_search_peer`).
    let remotes = services.config.map(hq_db::bridge_setup::resolve_remote_mcp);
    hq_tools_web::web::set_search_peer(
        services
            .config
            .zip(remotes.as_deref())
            .and_then(|(c, r)| c.web_search_peer_in(r))
            .cloned(),
    );
}
