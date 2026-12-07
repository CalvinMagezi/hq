//! Small parts of a spawn request: how the agent is driven, HQ's MCP address for it, and what the
//! starter says about it (checked).

use crate::error::HostError;
use serde::Deserialize;
use std::collections::BTreeMap;

/// How the host talks to an agent: through a terminal it reads, or over the Agent Client
/// Protocol, where the agent reports its own state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Transport {
    #[default]
    Pty,
    Acp,
}

impl Transport {
    pub fn parse(name: Option<&str>) -> Result<Self, HostError> {
        match name {
            None | Some("pty") => Ok(Self::Pty),
            Some("acp") => Ok(Self::Acp),
            Some(_) => Err(HostError::Unsupported("transport must be 'pty' or 'acp'")),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct McpParams {
    pub(crate) url: String,
    pub(crate) token: String,
}

/// Most entries, longest key and longest value of an agent's `meta`.
pub const META_MAX_ENTRIES: usize = 8;
pub const META_MAX_KEY: usize = 24;
pub const META_MAX_VALUE: usize = 160;

/// What a starter says about an agent (who started it, for what), checked: a few short
/// entries with plain keys. Control characters are dropped from values, so a value is always
/// one line. It is shown to the owner and never acted on.
pub fn clean_meta(raw: BTreeMap<String, String>) -> Result<BTreeMap<String, String>, HostError> {
    if raw.len() > META_MAX_ENTRIES {
        return Err(HostError::TooLarge("meta"));
    }
    let mut out = BTreeMap::new();
    for (key, value) in raw {
        let plain = !key.is_empty() && key.chars().all(|c| c.is_ascii_lowercase() || c == '_');
        if !plain {
            return Err(HostError::Unsupported(
                "meta keys are lowercase letters and underscores",
            ));
        }
        if key.len() > META_MAX_KEY {
            return Err(HostError::TooLarge("meta"));
        }
        let value: String = value.chars().filter(|c| !c.is_control()).collect();
        if value.chars().count() > META_MAX_VALUE {
            return Err(HostError::TooLarge("meta"));
        }
        out.insert(key, value);
    }
    Ok(out)
}
