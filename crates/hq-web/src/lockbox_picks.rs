//! What the owner picked under "Who may use it" on the sheet that begins a sign-in, kept until the tool has
//! answered. A sign-in that is never finished gives nobody anything.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use hq_lockbox::Lockbox;

use crate::lockbox_api::{Chosen, give};

pub(crate) static PICKS: LazyLock<Picks> = LazyLock::new(Picks::default);

#[derive(Default)]
pub(crate) struct Picks(Mutex<HashMap<String, Vec<Chosen>>>);

impl Picks {
    /// The newest sheet for an item is the one that counts, also when it picked nothing.
    pub(crate) fn wait(&self, item: &str, chosen: &[Chosen]) {
        let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
        all.insert(item.to_string(), chosen.to_vec());
    }

    /// Writes them once the item is in the Lockbox.
    pub(crate) fn give(&self, lockbox: &Lockbox, item: &str) -> hq_lockbox::Result<()> {
        let chosen = {
            let mut all = self.0.lock().unwrap_or_else(|e| e.into_inner());
            all.remove(item).unwrap_or_default()
        };
        give(lockbox, item, &chosen, None)
    }
}
