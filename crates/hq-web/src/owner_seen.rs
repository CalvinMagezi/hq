//! "The owner was here": the writers of `hq_db::owner_presence`.
//!
//! A message, an answer to a card and a screen that shows the chat each say the owner is around.
//! Beacons arrive every 20 seconds, so a memory check in front of the database keeps this to one
//! write a minute per device, and never a write for a beacon that changes nothing.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::WsState;

const MAX_DEVICES: usize = 32;
const MAX_DEVICE_CHARS: usize = 64;

#[derive(Default)]
pub(crate) struct OwnerSeen {
    /// The last time each device was written (or tried), in unix seconds.
    stamps: Mutex<HashMap<String, i64>>,
}

impl OwnerSeen {
    /// Whether a write for `device` is due at `now`; remembers the attempt when it is.
    fn due(&self, device: &str, now: i64) -> bool {
        let device: String = device.chars().take(MAX_DEVICE_CHARS).collect();
        if device.is_empty() {
            return false;
        }
        let mut map = self.stamps.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(at) = map.get(&device)
            && now - *at < hq_db::owner_presence::MIN_GAP_SECS
        {
            return false;
        }
        if map.len() >= MAX_DEVICES && !map.contains_key(&device) {
            map.retain(|_, at| now - *at < hq_db::owner_presence::MIN_GAP_SECS);
            if map.len() >= MAX_DEVICES {
                return false;
            }
        }
        map.insert(device, now);
        true
    }
}

/// Notes that the owner was seen on `device` (a client id or a device-token id). Cheap when
/// nothing is due; the write runs off the async workers.
pub(crate) fn note(state: &Arc<WsState>, device: &str, kind: &'static str) {
    let now = chrono::Utc::now().timestamp();
    if !state.owner_seen.due(device, now) {
        return;
    }
    let (db, device) = (state.db.clone(), device.to_string());
    let write = move || {
        if let Err(e) = db.with_conn(|c| hq_db::owner_presence::touch(c, &device, kind, now)) {
            tracing::debug!("could not note the owner as seen: {e}");
        }
    };
    // Called from async handlers and from sync turn code alike.
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            handle.spawn_blocking(write);
        }
        Err(_) => write(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_written_once_a_minute_and_the_table_stays_small() {
        let seen = OwnerSeen::default();
        assert!(seen.due("phone", 1_000));
        assert!(!seen.due("phone", 1_059));
        assert!(seen.due("phone", 1_060));
        assert!(seen.due("laptop", 1_061));
        assert!(!seen.due("", 1_061));
        for i in 0..64 {
            seen.due(&format!("d{i}"), 2_000);
        }
        let len = seen.stamps.lock().unwrap().len();
        assert!(len <= MAX_DEVICES, "{len}");
    }

    #[tokio::test]
    async fn noting_the_owner_persists_the_newest_time() {
        let state = Arc::new(crate::WsState::new(
            std::env::temp_dir().join(format!("hq-seen-test-{}", uuid::Uuid::new_v4())),
            None,
        ));
        note(&state, "phone", hq_db::owner_presence::KIND_MESSAGE);
        // The write runs on a blocking worker: wait for it.
        for _ in 0..50 {
            if state
                .db
                .with_conn(hq_db::owner_presence::last_seen)
                .unwrap()
                .is_some()
            {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("the owner was never noted as seen");
    }
}
