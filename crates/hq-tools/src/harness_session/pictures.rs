//! Where a helper's picture comes from: the host that runs the helper reads one image file from
//! the helper's own working folder (`agent.image`), and HQ puts it into a document through
//! `office_part picture`. The helper never sends bytes through a tool call, which is why this is a
//! host call and not an argument: a picture is far too big for a model to carry.
//!
//! The session is the one the gateway proved (`_hq_caller_session`), so a helper can ask only for a
//! file in its own folder, and the host refuses a path that leaves it or a link out of it.

use std::sync::Arc;

use anyhow::{Context, Result};
use hq_db::Database;
use hq_db::harness_sessions_registry as registry;
use hq_tool_api::office::PictureSource;

use crate::agent_host;

pub struct SessionPictures {
    pub db: Arc<Database>,
}

/// The source `office_part picture` reads through.
pub fn picture_source(db: Arc<Database>) -> hq_tool_api::office::SharedPictures {
    Arc::new(SessionPictures { db })
}

impl PictureSource for SessionPictures {
    fn fetch(&self, session: &str, file: &str) -> Result<(String, Vec<u8>)> {
        let id = session.to_string();
        let row = self
            .db
            .with_conn(move |c| registry::get(c, &id))?
            .context("that helper session is not known")?;
        let host = agent_host::host(Some(&row.host)).map_err(|e| {
            anyhow::anyhow!(
                "the helper's computer cannot be reached ({e}); check it is online, then try again"
            )
        })?;
        let pic = host.image(&row.agent_name, file).map_err(|e| {
            anyhow::anyhow!("the picture could not be read from the helper's folder: {e}")
        })?;
        Ok((pic.mime, pic.bytes))
    }
}
