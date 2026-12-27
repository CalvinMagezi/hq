use serde::{Deserialize, Serialize};

/// Seconds an external work lease survives without a heartbeat.
pub const DEFAULT_LEASE_TTL_SECS: u64 = 900;

/// Hours of silence after which an in-progress task nobody holds is called stale.
pub const DEFAULT_STALE_AFTER_HOURS: u64 = 72;

/// The shortest ttl honoured, so a typo of 0 or 1 does not expire every lease at once.
pub const MIN_LEASE_TTL_SECS: u64 = 60;

/// The youngest finished work the daily sweep will archive, so a typo of 1 does not hide
/// yesterday's tasks from the owner.
pub const MIN_AUTO_ARCHIVE_DAYS: u32 = 7;

/// The oldest age the sweep accepts, ten years, which is also the most the database allows.
pub const MAX_AUTO_ARCHIVE_DAYS: u32 = 3650;

/// Whether an agent must hold a work lease to start a task. Never applies to the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseMode {
    /// Nothing is checked.
    Off,
    /// Starting a task without a lease succeeds and the reply carries a warning.
    Warn,
    /// Starting a task without a lease is refused with how to claim one. The default.
    #[default]
    Enforce,
}

/// How completion is verified (`tasks.verification.mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VerificationMode {
    /// Nothing changes. The default, so a fresh install needs no setup.
    #[default]
    Off,
    /// Tasks waiting for review get verdicts that move nothing, to measure the verifier first.
    Shadow,
    /// `complete` is reachable only through a passing verdict or the owner.
    Enforce,
}

/// What a release into review does when HQ cannot find what the task produced
/// (`tasks.verification.release_check`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseCheck {
    /// Nothing is looked up.
    Off,
    /// The release succeeds and the reply says what to link. The default.
    #[default]
    Warn,
    /// The release is refused, with what to link, for tasks whose completion is enforced.
    Enforce,
}

/// What measured trust does to auto-completion (`tasks.verification.autonomy_gate`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutonomyGate {
    /// Calibration is reported and nothing is held back by it.
    Off,
    /// A tier whose audits or canaries show the verifier cannot be trusted stops auto-completing
    /// and goes to the owner as exceptions. A tier without enough data yet keeps going, because
    /// the owner enabled it. The default.
    #[default]
    Demote,
    /// A tier auto-completes only once its calibration is earned. Needs a data source: audits of
    /// shadow verdicts, or canaries, before anything has completed.
    Require,
}

/// Risk tiers a task can sit in. The default is every tier, so `mode: enforce` means all of them
/// until `enforce_tiers` narrows it for a staged rollout.
pub const ALL_TIERS: [u8; 3] = [0, 1, 2];

/// Completion verification (`tasks.verification:`). See `docs/plans/task-verification.md`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VerificationConfig {
    pub mode: VerificationMode,
    /// Tiers whose completion is gated when `mode` is `enforce`. Others behave as before.
    pub enforce_tiers: Vec<u8>,
    /// Failed verifications after which a task goes to the owner as an exception.
    pub max_attempts: u32,
    /// What a release into review does for a code task with no pull request or commit HQ can find.
    pub release_check: ReleaseCheck,
    /// Tags that make a task tier 2 (irreversible or high blast radius).
    pub tier2_tags: Vec<String>,
    /// Path prefixes in a task's change that make it tier 2.
    pub tier2_paths: Vec<String>,
    /// Hours the owner may reverse a tier 2 completion.
    pub veto_hours: u32,
    /// Share of auto-completed tasks pushed to the owner as an audit sample.
    pub audit_rate: f64,
    /// Fewest audits pushed in a week, whatever the rate gives.
    pub audit_min_per_week: u32,
    /// Verifications run at once.
    pub concurrency: u32,
    /// A sweep over more tasks than this always needs the owner's confirmation to apply.
    pub sweep_confirm_over: u32,
    /// Items waiting on the owner past which the briefing offers a bulk policy, not a list.
    pub owner_queue_alert: u32,
    /// UTC hour (0 to 23) at which the "while you were away" briefing is posted once a day. Unset:
    /// it is built on demand only (`hq verify briefing`, the tasks page).
    pub briefing_hour_utc: Option<u8>,
    /// Days the oldest owner-waiting item may age before one alert is raised.
    pub owner_queue_age_days: u32,
    /// Tasks given a reviewer run in shadow mode, to price the rest.
    pub shadow_e2_sample: u32,
    /// Monthly spend allowed on reviewer (model) runs, in USD. Unset: no model is called and only
    /// deterministic checks run.
    pub reviewer_monthly_ceiling_usd: Option<f64>,
    /// Review with a helper session HQ starts on whichever coding-agent lane has quota left, not
    /// a model priced in USD. No ceiling is needed and none is applied; a lane over its limit is
    /// skipped and a task with no usable lane waits. Takes the place of the model reviewer when
    /// both are set. Off by default: a review uses the owner's lane quota.
    pub reviewer_helpers: bool,
    /// Model family of a coding-agent lane, for a lane HQ does not know (`cursor: anthropic`).
    /// A tier 2 review by helpers counts families: `claude-code` is anthropic, `codex` openai and
    /// `antigravity` google; every other lane counts as one unknown family unless named here.
    pub reviewer_lane_families: std::collections::BTreeMap<String, String>,
    /// Models that review, as router aliases or model ids. Empty means the `premium` alias. A
    /// tier 2 task needs reviewers from two different model families, so two entries that route
    /// to one family leave it undecided rather than pretending to be independent.
    pub reviewer_models: Vec<String>,
    /// Seconds one reviewer call may take.
    pub reviewer_timeout_secs: u64,
    /// Share of reviewer runs followed by a canary: a planted defect or a clean control that the
    /// reviewer must judge correctly. Unpredictable, so a reviewer cannot learn when it is tested.
    pub canary_rate: f64,
    /// What measured trust does to auto-completion.
    pub autonomy_gate: AutonomyGate,
    /// Audited verdicts a tier needs before its error rate means anything.
    pub autonomy_min_audits: u32,
    /// Canary runs a configuration needs before its catch rate means anything.
    pub autonomy_min_canaries: u32,
    /// Largest share of audits the owner disagreed with, as an upper bound at 95% confidence.
    pub autonomy_max_disagreement: f64,
    /// Smallest share of planted defects the reviewer must catch.
    pub autonomy_min_catch_rate: f64,
    /// Let a code task pass on an independent review alone when its pull request has no checks to
    /// read. Off by default: code needs machine evidence.
    pub peer_only_code: bool,
    /// An outside agent (an agent key, a connector) that worked a task cannot complete it: its
    /// request for `complete` becomes `ready_for_review`, and a different principal finishes it
    /// with `task_verify`. Works whatever `mode` is, and never holds back the owner or HQ's own
    /// helpers. Off by default.
    pub peer_review_for_agents: bool,
    /// With no reviewer budget, pass a tier 1 task on machine evidence alone: its pull request is
    /// merged, the required checks passed on the head commit, and the diff scan raised nothing.
    /// No model reads the work and no task text leaves the machine, so this proves the change
    /// landed and CI was green, not that it does what the task asked; the verdict says so and the
    /// audit sample still reaches the owner. Off by default.
    pub local_pass: bool,
}

impl Default for VerificationConfig {
    fn default() -> Self {
        Self {
            mode: VerificationMode::Off,
            enforce_tiers: ALL_TIERS.to_vec(),
            max_attempts: 3,
            release_check: ReleaseCheck::Warn,
            tier2_tags: [
                "security",
                "payments",
                "production",
                "deploy",
                "migration",
                "outbound",
                "deletion",
            ]
            .map(String::from)
            .to_vec(),
            tier2_paths: [".github/workflows/", "deploy/", "migrations/", "auth/"]
                .map(String::from)
                .to_vec(),
            veto_hours: 24,
            audit_rate: 0.05,
            audit_min_per_week: 10,
            concurrency: 2,
            sweep_confirm_over: 25,
            owner_queue_alert: 20,
            briefing_hour_utc: None,
            owner_queue_age_days: 3,
            shadow_e2_sample: 50,
            reviewer_monthly_ceiling_usd: None,
            reviewer_helpers: false,
            reviewer_lane_families: Default::default(),
            reviewer_models: Vec::new(),
            reviewer_timeout_secs: 120,
            canary_rate: 0.1,
            autonomy_gate: AutonomyGate::Demote,
            autonomy_min_audits: 30,
            autonomy_min_canaries: 20,
            autonomy_max_disagreement: 0.10,
            autonomy_min_catch_rate: 0.90,
            peer_only_code: false,
            peer_review_for_agents: false,
            local_pass: false,
        }
    }
}

impl VerificationConfig {
    /// Whether tier `tier` is gated by this configuration.
    pub fn enforces(&self, tier: u8) -> bool {
        self.mode == VerificationMode::Enforce && self.enforce_tiers.contains(&tier)
    }

    /// Whether a reviewer may be asked at all: a helper session, or a model with a ceiling above zero.
    pub fn reviewer_enabled(&self) -> bool {
        self.reviewer_helpers || self.reviewer_monthly_ceiling_usd.is_some_and(|c| c > 0.0)
    }

    /// The audit share, kept inside 0 to 1.
    pub fn audit_share(&self) -> f64 {
        if self.audit_rate.is_finite() {
            self.audit_rate.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// The models to review with: those configured, else the `premium` alias.
    pub fn reviewers(&self) -> Vec<String> {
        let configured: Vec<String> = self
            .reviewer_models
            .iter()
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .collect();
        if configured.is_empty() {
            vec!["premium".to_string()]
        } else {
            configured
        }
    }

    /// The canary share, kept inside 0 to 1.
    pub fn canary_share(&self) -> f64 {
        if self.canary_rate.is_finite() {
            self.canary_rate.clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// Verifications at once, at least one.
    pub fn parallelism(&self) -> usize {
        self.concurrency.max(1) as usize
    }
}

/// What the daily stale pass does (`tasks.stale_pass`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StalePassMode {
    /// The pass does not run.
    Off,
    /// It reads and reports what it would do, and changes nothing. The default.
    #[default]
    Report,
    /// It puts idle in-progress tasks nobody holds back to `to_do`. Backlog parking stays a
    /// report: age alone does not say a task is unwanted.
    Apply,
}

/// Days a `to_do` task goes without real activity before the tidy pass shelves it.
pub const DEFAULT_SHELVE_AFTER_DAYS: u32 = 60;
/// Days a task the pass shelved stays quiet before it is archived.
pub const DEFAULT_ARCHIVE_AFTER_DAYS: u32 = 90;
/// Hours a task may stay blocked with no reason, or blocked because a helper never started.
pub const DEFAULT_BLOCKED_AFTER_HOURS: u64 = 24;
/// Days a task may wait on the owner before the pass shelves it with a `needs-you` tag.
pub const DEFAULT_WAITING_PARK_DAYS: u32 = 30;

/// The daily queue tidy (`tasks.tidy:`): quiet to-dos, stuck blocked tasks, parents whose
/// sub-tasks are all done, and the weekly list of what waits on the owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TidyConfig {
    /// `off`, `report` (the default: says what it would do) or `apply`. Nothing is deleted or
    /// completed, and everything it does can be undone.
    pub mode: StalePassMode,
    /// Quiet days before a `to_do` task is shelved. 0 turns this rule off.
    pub shelve_after_days: u32,
    /// Quiet days after that before a task the pass shelved is archived. 0 turns it off.
    pub archive_after_days: u32,
    /// Hours before a blocked task with no reason, or with a failed helper start, goes back to
    /// `to_do`. 0 turns it off.
    pub blocked_after_hours: u64,
    /// Days a task may wait on the owner before it is shelved and tagged `needs-you`. 0 turns
    /// it off.
    pub waiting_park_days: u32,
}

impl Default for TidyConfig {
    fn default() -> Self {
        Self {
            mode: StalePassMode::Report,
            shelve_after_days: DEFAULT_SHELVE_AFTER_DAYS,
            archive_after_days: DEFAULT_ARCHIVE_AFTER_DAYS,
            blocked_after_hours: DEFAULT_BLOCKED_AFTER_HOURS,
            waiting_park_days: DEFAULT_WAITING_PARK_DAYS,
        }
    }
}

/// Task system settings (`tasks:` in the config).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TasksConfig {
    /// Whether an agent must hold a task's lease to change its status. Never applies to the owner:
    /// the web board, the CLI and a turn the owner typed are not asked for a lease.
    #[serde(default)]
    pub require_lease: LeaseMode,

    /// How long an external lease lives without a heartbeat before it counts
    /// as ended at its last heartbeat.
    #[serde(default = "default_lease_ttl_secs")]
    pub lease_ttl_secs: u64,

    /// Hours without a write, comment or heartbeat after which an in-progress task nobody
    /// holds is reported as stale. Only `stale_pass: apply` changes such a task.
    #[serde(default = "default_stale_after_hours")]
    pub stale_after_hours: u64,

    /// Verifying completion without a person reading each task.
    #[serde(default)]
    pub verification: VerificationConfig,

    /// Archive completed tasks that finished more than this many days ago, once a day.
    /// Absent or 0 turns it off, which is the default. Archiving only hides a task from the
    /// web lists: agents, the queue and the graph still see it, and it can be undone.
    #[serde(default)]
    pub auto_archive_after_days: Option<u32>,

    /// The daily pass over work nobody is doing: `off`, `report` (the default) or `apply`.
    /// It never deletes or completes anything.
    #[serde(default)]
    pub stale_pass: StalePassMode,

    /// Keeping the queue from refilling with work nobody will do.
    #[serde(default)]
    pub tidy: TidyConfig,
}

impl TasksConfig {
    /// The ttl in force: the configured value, never below `MIN_LEASE_TTL_SECS`.
    pub fn lease_ttl(&self) -> u64 {
        self.lease_ttl_secs.max(MIN_LEASE_TTL_SECS)
    }

    /// The staleness window in force, at least one hour.
    pub fn stale_hours(&self) -> u64 {
        self.stale_after_hours.max(1)
    }

    /// Days after which the daily sweep archives completed tasks, or `None` while it is off.
    /// A value below `MIN_AUTO_ARCHIVE_DAYS` is raised to it and one above the maximum lowered.
    pub fn auto_archive_days(&self) -> Option<u32> {
        self.auto_archive_after_days
            .filter(|days| *days > 0)
            .map(|days| days.clamp(MIN_AUTO_ARCHIVE_DAYS, MAX_AUTO_ARCHIVE_DAYS))
    }
}

fn default_stale_after_hours() -> u64 {
    DEFAULT_STALE_AFTER_HOURS
}

fn default_lease_ttl_secs() -> u64 {
    DEFAULT_LEASE_TTL_SECS
}

impl Default for TasksConfig {
    fn default() -> Self {
        Self {
            require_lease: LeaseMode::default(),
            lease_ttl_secs: default_lease_ttl_secs(),
            stale_after_hours: default_stale_after_hours(),
            verification: VerificationConfig::default(),
            auto_archive_after_days: None,
            stale_pass: StalePassMode::default(),
            tidy: TidyConfig::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_ask_for_nothing() {
        let cfg: TasksConfig = serde_yaml::from_str("{}").unwrap();
        assert_eq!(cfg.require_lease, LeaseMode::Enforce);
        assert_eq!(cfg.lease_ttl_secs, DEFAULT_LEASE_TTL_SECS);
        assert_eq!(cfg.stale_hours(), DEFAULT_STALE_AFTER_HOURS);
    }

    #[test]
    fn the_stale_window_is_at_least_an_hour() {
        let cfg: TasksConfig = serde_yaml::from_str("stale_after_hours: 0").unwrap();
        assert_eq!(cfg.stale_hours(), 1);
    }

    #[test]
    fn a_tiny_ttl_is_raised_to_the_floor() {
        let cfg: TasksConfig = serde_yaml::from_str("lease_ttl_secs: 0").unwrap();
        assert_eq!(cfg.lease_ttl(), MIN_LEASE_TTL_SECS);
        let cfg: TasksConfig = serde_yaml::from_str("lease_ttl_secs: 3600").unwrap();
        assert_eq!(cfg.lease_ttl(), 3600);
    }

    #[test]
    fn verification_is_off_and_asks_for_no_spend_by_default() {
        let cfg: TasksConfig = serde_yaml::from_str("{}").unwrap();
        let v = &cfg.verification;
        assert_eq!(v.mode, VerificationMode::Off);
        assert!(!v.enforces(0) && !v.enforces(1) && !v.enforces(2));
        assert!(
            !v.reviewer_enabled(),
            "no model is called without a ceiling"
        );
        assert_eq!(
            (v.max_attempts, v.veto_hours, v.sweep_confirm_over),
            (3, 24, 25)
        );
        assert_eq!(
            (
                v.owner_queue_alert,
                v.owner_queue_age_days,
                v.shadow_e2_sample
            ),
            (20, 3, 50)
        );
    }

    #[test]
    fn verification_reads_from_yaml_and_enforces_only_the_tiers_named() {
        let cfg: TasksConfig = serde_yaml::from_str(
            "verification:\n  mode: enforce\n  enforce_tiers: [0]\n  reviewer_monthly_ceiling_usd: 20\n",
        )
        .unwrap();
        let v = &cfg.verification;
        assert!(v.enforces(0));
        assert!(!v.enforces(1), "tier 1 is not staged in yet");
        assert!(v.reviewer_enabled());
        let shadow: TasksConfig = serde_yaml::from_str("verification:\n  mode: shadow\n").unwrap();
        assert!(!shadow.verification.enforces(0), "shadow gates nothing");
    }

    #[test]
    fn the_reviewer_defaults_to_the_premium_alias_and_reads_a_list() {
        let cfg: TasksConfig = serde_yaml::from_str("{}").unwrap();
        assert_eq!(cfg.verification.reviewers(), ["premium"]);
        assert!(!cfg.verification.peer_only_code);
        let cfg: TasksConfig = serde_yaml::from_str(
            "verification:\n  reviewer_models: [\" a/b \", \"\", c]\n  peer_only_code: true\n",
        )
        .unwrap();
        assert_eq!(cfg.verification.reviewers(), ["a/b", "c"]);
        assert!(cfg.verification.peer_only_code);
    }

    #[test]
    fn nonsense_numbers_are_kept_in_range() {
        let cfg: TasksConfig = serde_yaml::from_str(
            "verification:\n  audit_rate: 7\n  concurrency: 0\n  reviewer_monthly_ceiling_usd: 0\n",
        )
        .unwrap();
        assert_eq!(cfg.verification.audit_share(), 1.0);
        assert_eq!(cfg.verification.parallelism(), 1);
        assert!(
            !cfg.verification.reviewer_enabled(),
            "a zero ceiling is no ceiling"
        );
    }

    #[test]
    fn auto_archive_is_off_unless_asked_for() {
        let cfg: TasksConfig = serde_yaml::from_str("{}").unwrap();
        assert_eq!(cfg.auto_archive_days(), None);
        assert_eq!(TasksConfig::default().auto_archive_days(), None);
        let cfg: TasksConfig = serde_yaml::from_str("auto_archive_after_days: 0").unwrap();
        assert_eq!(
            cfg.auto_archive_days(),
            None,
            "0 reads as off, not as everything"
        );
    }

    #[test]
    fn auto_archive_days_stay_between_the_floor_and_the_ceiling() {
        let days = |text: &str| {
            serde_yaml::from_str::<TasksConfig>(text)
                .unwrap()
                .auto_archive_days()
        };
        assert_eq!(days("auto_archive_after_days: 90"), Some(90));
        assert_eq!(
            days("auto_archive_after_days: 1"),
            Some(MIN_AUTO_ARCHIVE_DAYS)
        );
        assert_eq!(
            days("auto_archive_after_days: 999999"),
            Some(MAX_AUTO_ARCHIVE_DAYS)
        );
        assert!(serde_yaml::from_str::<TasksConfig>("auto_archive_after_days: -5").is_err());
    }

    #[test]
    fn modes_read_as_lowercase_words() {
        let cfg: TasksConfig = serde_yaml::from_str("require_lease: enforce").unwrap();
        assert_eq!(cfg.require_lease, LeaseMode::Enforce);
        let cfg: TasksConfig = serde_yaml::from_str("require_lease: warn").unwrap();
        assert_eq!(cfg.require_lease, LeaseMode::Warn);
    }
}
