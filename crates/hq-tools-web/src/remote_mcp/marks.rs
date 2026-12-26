//! What a caller from outside is held to for a connected tool: the Lockbox item it opens, and how far a
//! call goes in the Lockbox's own levels.

use std::collections::HashMap;
use std::sync::{LazyLock, RwLock};

use hq_lockbox::Access;
use hq_tool_api::connected::{self, CALL_TOOL_SUFFIX, Reach};
use serde_json::Value;

use super::{DISCOVER_TOOL_SUFFIX, reach};

/// The Lockbox item of each server a caller from outside is held to, by server name.
static ITEMS: LazyLock<RwLock<HashMap<String, String>>> = LazyLock::new(Default::default);

/// Whether HQ has read this server's list since it started, so its labels are known.
pub fn is_listed(gateway_tool: &str) -> bool {
    server_of(gateway_tool).is_some_and(connected::is_listed)
}

fn server_of(gateway_tool: &str) -> Option<&str> {
    gateway_tool
        .strip_suffix(CALL_TOOL_SUFFIX)
        .or_else(|| gateway_tool.strip_suffix(DISCOVER_TOOL_SUFFIX))
}

/// The level a call to `gateway_tool` needs, by the same judgement HQ's own chat goes by.
pub fn needs(gateway_tool: &str, args: &Value) -> Access {
    match reach(gateway_tool, args) {
        Reach::Looks => Access::Read,
        Reach::Saves => Access::Change,
        Reach::Acts => Access::Act,
    }
}

pub(super) fn keep_item(server: &str, item: Option<&str>) {
    if let Ok(mut all) = ITEMS.write() {
        match item {
            Some(item) => all.insert(server.to_string(), item.to_string()),
            None => all.remove(server),
        };
    }
}

/// The Lockbox item behind `<server>_call` or `<server>_discover`, for a caller from outside.
pub fn item_of(gateway_tool: &str) -> Option<String> {
    ITEMS.read().ok()?.get(server_of(gateway_tool)?).cloned()
}

/// The tools one item gives to a caller from outside.
pub fn tools_of(item: &str) -> Vec<String> {
    let Ok(all) = ITEMS.read() else {
        return Vec::new();
    };
    all.iter()
        .filter(|(_, i)| *i == item)
        .flat_map(|(s, _)| {
            [
                format!("{s}{DISCOVER_TOOL_SUFFIX}"),
                format!("{s}{CALL_TOOL_SUFFIX}"),
            ]
        })
        .collect()
}
