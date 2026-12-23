//! What the app remembers between looks at the panes: which agent kind each pane's screen is read
//! as (so a change is sent to the host once, not every second), and how long each pane has been in
//! the state it is in, which the host does not say.

use crate::agents::Need;
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Watch {
    /// The kind each pane's host was last told to read it as, and the shell that was running in the
    /// pane then; absent means none. A pane started again (the host restarted) keeps its name but
    /// not its shell, and the new host was told nothing.
    told: HashMap<String, (Option<u32>, &'static str)>,
    state: HashMap<String, (Need, Instant)>,
}

impl Watch {
    /// The panes whose kind differs from what the host was last told, as `(pane, new kind)`, for
    /// the panes in `live`, each with the process of its shell. Panes that no longer exist are
    /// forgotten.
    pub fn changes(
        &mut self,
        live: &BTreeMap<String, Option<u32>>,
        kinds: &BTreeMap<String, &'static str>,
    ) -> Vec<(String, Option<&'static str>)> {
        self.told
            .retain(|pane, (shell, _)| live.get(pane) == Some(shell));
        self.state.retain(|pane, _| live.contains_key(pane));
        live.keys()
            .filter(|pane| self.told.get(*pane).map(|(_, k)| k) != kinds.get(*pane))
            .map(|pane| (pane.clone(), kinds.get(pane).copied()))
            .collect()
    }

    /// The host accepted the change for `pane`, whose shell is `shell`; do not send it again.
    pub fn told(&mut self, pane: &str, shell: Option<u32>, kind: Option<&'static str>) {
        match kind {
            Some(k) => self.told.insert(pane.to_string(), (shell, k)),
            None => self.told.remove(pane),
        };
    }

    /// Seconds `pane` has been in `need`. A pane seen for the first time that is idle or done
    /// counts from when it last made output, which is the best the host can say after a restart of
    /// the app; one that is working starts at zero.
    pub fn since(&mut self, pane: &str, need: Need, quiet_secs: u64, now: Instant) -> u64 {
        let entry = self.state.entry(pane.to_string());
        let (_, since) = entry
            .and_modify(|(was, at)| {
                if *was != need {
                    *was = need;
                    *at = now;
                }
            })
            .or_insert_with(|| {
                let back = match need {
                    Need::Idle | Need::Done => Duration::from_secs(quiet_secs),
                    _ => Duration::ZERO,
                };
                (need, now.checked_sub(back).unwrap_or(now))
            });
        now.saturating_duration_since(*since).as_secs()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panes(names: &[&str]) -> BTreeMap<String, Option<u32>> {
        names.iter().map(|n| (n.to_string(), Some(7))).collect()
    }

    #[test]
    fn a_kind_is_sent_once_and_again_only_when_it_changes() {
        let mut w = Watch::default();
        let live = panes(&["t1", "t2"]);
        let kinds = BTreeMap::from([("t1".to_string(), "claude")]);
        assert_eq!(
            w.changes(&live, &kinds),
            [("t1".to_string(), Some("claude"))]
        );
        // Not confirmed yet, so it is offered again.
        assert_eq!(w.changes(&live, &kinds).len(), 1);
        w.told("t1", Some(7), Some("claude"));
        assert!(w.changes(&live, &kinds).is_empty());
        // The agent ended.
        assert_eq!(
            w.changes(&live, &BTreeMap::new()),
            [("t1".to_string(), None)]
        );
        w.told("t1", Some(7), None);
        assert!(w.changes(&live, &BTreeMap::new()).is_empty());
    }

    #[test]
    fn a_pane_that_is_gone_is_forgotten_and_told_again_if_its_name_returns() {
        let mut w = Watch::default();
        let kinds = BTreeMap::from([("t1".to_string(), "claude")]);
        w.told("t1", Some(7), Some("claude"));
        assert!(w.changes(&panes(&["t1"]), &kinds).is_empty());
        w.changes(&panes(&[]), &kinds);
        assert_eq!(w.changes(&panes(&["t1"]), &kinds).len(), 1);
    }

    #[test]
    fn a_pane_whose_shell_was_started_again_is_told_again() {
        let mut w = Watch::default();
        let kinds = BTreeMap::from([("t1".to_string(), "claude")]);
        w.told("t1", Some(7), Some("claude"));
        let again = BTreeMap::from([("t1".to_string(), Some(8))]);
        assert_eq!(
            w.changes(&again, &kinds),
            [("t1".to_string(), Some("claude"))]
        );
    }

    #[test]
    fn time_in_a_state_restarts_when_the_state_changes() {
        let mut w = Watch::default();
        let start = Instant::now();
        assert_eq!(w.since("t1", Need::Working, 0, start), 0);
        assert_eq!(
            w.since("t1", Need::Working, 0, start + Duration::from_secs(125)),
            125
        );
        assert_eq!(
            w.since("t1", Need::Idle, 3, start + Duration::from_secs(130)),
            0
        );
        assert_eq!(
            w.since("t1", Need::Idle, 40, start + Duration::from_secs(190)),
            60
        );
    }

    #[test]
    fn a_pane_first_seen_idle_counts_from_its_last_output() {
        let mut w = Watch::default();
        let now = Instant::now() + Duration::from_secs(1000);
        assert_eq!(w.since("t1", Need::Idle, 90, now), 90);
        assert_eq!(w.since("t2", Need::Working, 90, now), 0);
    }
}
