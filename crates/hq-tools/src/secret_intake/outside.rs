//! The pending store's share of a request from outside (`lockbox_request`): the same call finds the
//! same card instead of filing a second, a caller has only a few waiting at once, and a decline is
//! remembered for a day.

use std::collections::HashMap;

use tokio::sync::watch;

use super::{
    PendingSecretView, Phase, RESOLVED_KEEP_SECS, Record, SecretRequestStore, SecretResolution,
    SecretStatus, SecretStoreError,
};

/// How long a decline is remembered, so a caller that asks again hears no instead of filing a card.
const DECLINE_KEEP_SECS: i64 = 24 * 3600;

/// What names one request from outside.
pub struct Keyed {
    /// Who asks and what for: the same call makes the same key.
    pub key: String,
    /// What every key of this caller starts with, to count the cards that wait for them.
    pub caller: String,
    pub max_open: usize,
}

/// A request found or made.
pub struct Made {
    pub view: PendingSecretView,
    pub rx: watch::Receiver<Option<SecretResolution>>,
    /// False when it was already there.
    pub fresh: bool,
}

/// Seconds a finished request stays in memory.
pub(super) fn keep_secs(res: &SecretResolution, key: &Option<String>) -> i64 {
    if key.is_some() && res.status == SecretStatus::Cancelled {
        DECLINE_KEEP_SECS
    } else {
        RESOLVED_KEEP_SECS
    }
}

/// The card this call already has, open or declined, and an error when the caller has too many.
pub(super) fn find(
    map: &HashMap<String, Record>,
    keyed: &Keyed,
) -> Result<Option<Made>, SecretStoreError> {
    let same = map.values().find(|r| {
        r.key.as_deref() == Some(keyed.key.as_str())
            && match &r.phase {
                Phase::Pending | Phase::Delivering => true,
                Phase::Resolved(res, _) => res.status == SecretStatus::Cancelled,
            }
    });
    if let Some(r) = same {
        // A finished request's answer is read from its record: `send` keeps nothing once the caller's
        // first receiver has gone.
        let rx = match &r.phase {
            Phase::Resolved(res, _) => watch::channel(Some(res.clone())).1,
            _ => r.tx.subscribe(),
        };
        return Ok(Some(Made {
            view: r.view.clone(),
            rx,
            fresh: false,
        }));
    }
    let waiting = map
        .values()
        .filter(|r| matches!(r.phase, Phase::Pending | Phase::Delivering))
        .filter(|r| {
            r.key
                .as_deref()
                .is_some_and(|k| k.starts_with(&keyed.caller))
        })
        .count();
    if waiting >= keyed.max_open {
        return Err(SecretStoreError::Invalid(format!(
            "{} requests from this caller already wait for the owner",
            keyed.max_open
        )));
    }
    Ok(None)
}

impl SecretRequestStore {
    /// Files a request from outside, or finds the one this call already made.
    pub fn create_keyed(
        &self,
        req: super::SecretRequestCreate,
        keyed: &Keyed,
    ) -> Result<Made, SecretStoreError> {
        self.create_inner(req, Some(keyed))
    }

    /// The finished request this key made that the owner answered with their value.
    pub fn delivered(&self, key: &str) -> Option<SecretResolution> {
        let map = self.lock();
        map.values().find_map(|r| match (&r.key, &r.phase) {
            (Some(k), Phase::Resolved(res, _))
                if k == key && res.status == SecretStatus::Delivered =>
            {
                Some(res.clone())
            }
            _ => None,
        })
    }

    /// Cancels every card from outside that still waits, for the owner's "stop everything". Returns
    /// their ids.
    pub fn cancel_outside(&self) -> Vec<String> {
        let now = self.clock.now();
        let mut map = self.lock();
        let mut ended = Vec::new();
        for rec in map.values_mut() {
            if rec.key.is_none() || !matches!(rec.phase, Phase::Pending) {
                continue;
            }
            let res = SecretResolution {
                status: SecretStatus::Cancelled,
                request_id: rec.view.request_id.clone(),
                vars_delivered: Vec::new(),
                target_summary: super::target_summary(
                    &rec.view.host,
                    &rec.view.cwd,
                    &rec.view.env_file,
                ),
            };
            let _ = rec.tx.send(Some(res.clone()));
            rec.phase = Phase::Resolved(res, now);
            ended.push(rec.view.request_id.clone());
        }
        ended
    }
}
