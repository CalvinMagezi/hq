//! The kill switch, and whether a new agent may start.

use super::*;

impl Host {
    /// The lockdown in force, if any: the file, or the one held in memory when
    /// the file could not be written.
    pub fn lockdown_status(&self) -> Option<Lockdown> {
        let on_disk = self.lockdown_dir.as_deref().and_then(lockdown::read);
        on_disk.or_else(|| lock(&self.memory_lockdown).clone())
    }

    /// Never fails: a lockdown file that cannot be written still locks this
    /// process, which then needs a restart as well as `hq host unlock`.
    fn engage_lockdown(&self, wanted: Lockdown) -> Lockdown {
        let on_disk = self
            .lockdown_dir
            .as_deref()
            .map(|dir| lockdown::engage(dir, &wanted));
        let held = match on_disk {
            Some(Ok(held)) => held,
            Some(Err(e)) => {
                eprintln!("hq host: could not write the lockdown file ({e}); locked until restart");
                lock(&self.memory_lockdown).get_or_insert(wanted).clone()
            }
            None => lock(&self.memory_lockdown).get_or_insert(wanted).clone(),
        };
        self.events
            .push("", EventKind::Lockdown, None, Some(held.reason.clone()));
        held
    }

    /// The kill switch: no agent starts from now on, every running one is killed
    /// with its whole process group at once, and the host forgets them and any
    /// waiting ones, so unlocking brings none back by itself. Their transcripts
    /// stay with the agents, and HQ keeps what it needs to resume one on purpose.
    /// Only deleting the lockdown file (`hq host unlock`) lifts it.
    pub fn lockdown(&self, reason: &str, source: &str) -> Lockdown {
        let held = self.engage_lockdown(Lockdown::new(reason, source));
        let panes: Vec<Arc<Pane>> = lock(&self.panes).values().cloned().collect();
        for pane in panes {
            pane.kill_now();
        }
        for pane in lock(&self.acp).values() {
            pane.kill();
        }
        lock(&self.awaiting).clear();
        #[cfg(unix)]
        self.coder.stop_all();
        self.save();
        held
    }

    /// A start that raced a lockdown (admitted before it, inserted after the
    /// lockdown took its list of panes) is killed here rather than left running.
    pub(super) fn undo_if_locked(&self, name: &str) -> Result<(), HostError> {
        let Some(held) = self.lockdown_status() else {
            return Ok(());
        };
        if let Some(pane) = lock(&self.panes).remove(name) {
            pane.kill_now();
        }
        if let Some(pane) = lock(&self.acp).remove(name) {
            pane.kill();
        }
        lock(&self.pane_tokens).remove(name);
        self.save();
        self.forget_files(name);
        self.events.push(name, EventKind::Removed, None, None);
        Err(HostError::LockedDown(held.reason))
    }

    pub(super) fn refuse_if_locked(&self) -> Result<(), HostError> {
        match self.lockdown_status() {
            Some(held) => Err(HostError::LockedDown(held.reason)),
            None => Ok(()),
        }
    }

    /// Whether a new agent may start now: refused under lockdown, and a start
    /// past the burst limit locks the host instead of going ahead. An admitted
    /// start holds its slot so parallel callers cannot overshoot; one that fails
    /// gives it back (`release_start`), so retrying a bad request cannot trip it.
    pub(super) fn admit(&self) -> Result<(), HostError> {
        self.refuse_if_locked()?;
        let Some(limit) = self.burst_limit else {
            return Ok(());
        };
        let now = Instant::now();
        let mut starts = lock(&self.recent_starts);
        while starts
            .front()
            .is_some_and(|t| now.duration_since(*t) > limit.window)
        {
            starts.pop_front();
        }
        if starts.len() < limit.max {
            starts.push_back(now);
            return Ok(());
        }
        drop(starts);
        let reason = format!(
            "more than {} agents were started within {} minutes; the host locked itself",
            limit.max,
            limit.window.as_secs() / 60
        );
        let held = self.engage_lockdown(Lockdown::new(&reason, "breaker"));
        Err(HostError::LockedDown(held.reason))
    }

    pub(super) fn release_start(&self) {
        if self.burst_limit.is_some() {
            lock(&self.recent_starts).pop_back();
        }
    }
}
