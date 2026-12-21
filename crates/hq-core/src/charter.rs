//! A charter: one yes for one piece of work, after which the per-step boundaries inside its scope
//! come off (`docs/security/CHARTERS.md`). It generalises the job card (`crate::job_card`) from one
//! repository and branch to a goal, its done criteria, a scope (computers, folders, repositories,
//! tasks), the action classes it covers, an allowance policy per lane (no dollar cap), a soft guide
//! for helpers at once, an end time and a no-progress rule.
//!
//! Two tables decide every question, and they are the whole of the gate:
//!
//! - [`Class`] is what a charter strips (the ten rows of the design's 6.1). A class covers a call
//!   only inside the charter's scope and only while the charter is live.
//! - [`Floor`] is what always asks (the design's 6.2). It is checked before the charter, so no
//!   charter, grant or setting changes it. The floor only grows.
//!
//! Nothing here reads a database, the clock or the network, and no text a model wrote reaches it:
//! an [`Act`] is built by Rust code from the tool a call names and the runtime's own facts. As with
//! [`crate::job_card::JobCard`], there is no `Deserialize`, no `Default` and no setter: a charter is
//! built by [`Charter::from_fields`] from fields the owner approved on a card.

pub mod allowance;

use std::path::{Component, Path};

use crate::envelope::Cover;
use crate::publish_check::{DestinationBinding, check_branch, is_protected_branch};

/// How long a charter lasts when it names no end time, in hours.
pub const DEFAULT_HOURS: i64 = 8;
/// The longest a charter may last. More is a second charter the owner approves again.
pub const MAX_HOURS: i64 = 72;
/// Helpers at once, as a guide for the machine's memory, disk and battery.
pub const DEFAULT_HELPERS: i64 = 20;
pub const MAX_HELPERS: i64 = 20;
/// Turns in a row with an unchanged progress hash before HQ stops continuing.
pub const DEFAULT_NO_PROGRESS_TURNS: i64 = 3;
pub const MAX_NO_PROGRESS_TURNS: i64 = 10;
/// Share of each weekly or monthly window kept for the owner's own work.
pub const DEFAULT_OWNER_RESERVE_PERCENT: f64 = 15.0;
pub const MAX_RESERVE_PERCENT: f64 = 50.0;
/// The most a charter's metered soft line may be, in US cents. A bigger number is a typo.
pub const MAX_METERED_SOFT_CENTS: i64 = 1_000 * 100;
/// Entries one scope list may hold, and the longest an entry or the goal may be.
pub const MAX_LIST: usize = 12;
pub const MAX_ENTRY_CHARS: usize = 200;
pub const MAX_GOAL_CHARS: usize = 400;
/// Branches a charter publishes to start with this: a charter never touches a default branch.
pub const BRANCH_PREFIX: &str = "hq/";

/// What a chat is told when it asks for a charter after it read outside text.
pub const TAINTED_REFUSAL: &str = "Not made: a charter is made only from the owner's own words, before this chat reads anything from outside (a web page, a file, an email or another agent), and this chat already has. Nothing was asked. Ordinary approvals still apply. To start a charter, the owner can begin a new chat.";
/// What a turn nobody typed is told.
pub const NOT_TYPED_REFUSAL: &str = "Not made: a charter is made only from a turn the owner typed in their own chat. Nothing was asked. Say in your reply what work you would run, and the owner can ask for it from their chat.";

/// What a charter strips: the ten rows of 6.1. Stable strings: the audit log groups by them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Class {
    /// 1. Files and shell inside the charter's folders: `bash`, file edits, `git_commit`.
    WorktreeWork,
    /// 2. `git_pr`, `github_write` and a push to an `hq/` branch of a charter repository.
    Publish,
    /// 3. `host_run` workspace and build commands in a charter folder.
    HostBuild,
    /// 4. `sandbox_request` and `folder_request` inside the charter's scope.
    Grants,
    /// 5. The chain depth cap and the settle pings: lane headroom and no-progress detection govern.
    DriverLimits,
    /// 6. Sub-agent follow-up: always on inside a charter.
    FollowUp,
    /// 7. Tasks the charter created, and watches or short routines that end with it.
    TasksAndWatches,
    /// 8. Messages to helpers the charter started.
    HelperMessages,
    /// 9. Starting the next freed task of the same initiative.
    NextTask,
    /// 10. Re-running a failing CI fix, rebasing `hq/` branches, moving a helper to another lane.
    CiAndLane,
    /// Walk-away mode only (the eleventh row): HQ's own reversible settings (the model, skills,
    /// slash commands, routines, job cards). Never part of an ordinary charter (`Class::ORDINARY`).
    OwnSettings,
}

impl Class {
    /// The ten rows of 6.1 an ordinary charter may include. The eleventh belongs to walk-away mode.
    pub const ORDINARY: [Class; 10] = [
        Class::WorktreeWork,
        Class::Publish,
        Class::HostBuild,
        Class::Grants,
        Class::DriverLimits,
        Class::FollowUp,
        Class::TasksAndWatches,
        Class::HelperMessages,
        Class::NextTask,
        Class::CiAndLane,
    ];

    pub const ALL: [Class; 11] = [
        Class::WorktreeWork,
        Class::Publish,
        Class::HostBuild,
        Class::Grants,
        Class::DriverLimits,
        Class::FollowUp,
        Class::TasksAndWatches,
        Class::HelperMessages,
        Class::NextTask,
        Class::CiAndLane,
        Class::OwnSettings,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Class::WorktreeWork => "worktree_work",
            Class::Publish => "publish",
            Class::HostBuild => "host_build",
            Class::Grants => "grants",
            Class::DriverLimits => "driver_limits",
            Class::FollowUp => "follow_up",
            Class::TasksAndWatches => "tasks_and_watches",
            Class::HelperMessages => "helper_messages",
            Class::NextTask => "next_task",
            Class::CiAndLane => "ci_and_lane",
            Class::OwnSettings => "own_settings",
        }
    }

    pub fn parse(s: &str) -> Option<Class> {
        Self::ALL.into_iter().find(|c| c.as_str() == s.trim())
    }

    /// One plain line for the card: what the class lets HQ do without asking.
    pub fn words(self) -> &'static str {
        match self {
            Class::WorktreeWork => "edit files, run commands and commit inside the folders above",
            Class::Publish => {
                "open pull requests and push hq/ branches of the repositories above (never merge)"
            }
            Class::HostBuild => "run builds, tests and installs from the project's lockfile there",
            Class::Grants => "grant a helper's sandbox or folder request inside those folders",
            Class::DriverLimits => {
                "let helpers chain without the five-turn cap or the settle pings"
            }
            Class::FollowUp => "follow up on finished helpers",
            Class::TasksAndWatches => {
                "change the tasks it made, and set watches that end with the charter"
            }
            Class::HelperMessages => "message the helpers it started",
            Class::NextTask => "start the next freed task of the same initiative",
            Class::CiAndLane => "re-run a failing CI fix, rebase hq/ branches, move a helper lane",
            Class::OwnSettings => {
                "change HQ's own reversible settings: the model, skills, routines and job cards"
            }
        }
    }
}

/// What always asks, whatever a charter says (6.2). The one table, and it only grows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Floor {
    /// Merging a pull request, or pushing to a default or release branch.
    Merge,
    /// Raising a spending limit, a payment, buying anything.
    Spend,
    /// Sending under the owner's name to other people (mail, chat, public posts).
    SendAsOwner,
    /// Deleting outside a worktree.
    DeleteOutside,
    /// Bulk vault deletes or overwrites.
    BulkVault,
    /// HQ itself: security-changing settings, the model, host updates, hosts, MCP servers, keys.
    HqSelf,
    /// Secret reads, the browser's owner tier, helper setup installs, unsandboxed helpers.
    Credentials,
    /// Phone control rungs 3 and 4, `phone_adb` install and uninstall, calendar deletes.
    PhoneControl,
    /// Anything a tainted chat reads from outside text that would widen the scope.
    Widening,
}

impl Floor {
    pub const ALL: [Floor; 9] = [
        Floor::Merge,
        Floor::Spend,
        Floor::SendAsOwner,
        Floor::DeleteOutside,
        Floor::BulkVault,
        Floor::HqSelf,
        Floor::Credentials,
        Floor::PhoneControl,
        Floor::Widening,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Floor::Merge => "merge",
            Floor::Spend => "spend",
            Floor::SendAsOwner => "send_as_owner",
            Floor::DeleteOutside => "delete_outside",
            Floor::BulkVault => "bulk_vault",
            Floor::HqSelf => "hq_self",
            Floor::Credentials => "credentials",
            Floor::PhoneControl => "phone_control",
            Floor::Widening => "widening",
        }
    }

    pub fn why(self) -> &'static str {
        match self {
            Floor::Merge => {
                "merging, or pushing to a default or release branch, is yours to decide: tap Merge"
            }
            Floor::Spend => "raising what may be spent, or buying anything, is yours to decide",
            Floor::SendAsOwner => "sending a message under your name is yours to decide",
            Floor::DeleteOutside => "deleting outside a helper's own worktree is yours to decide",
            Floor::BulkVault => "deleting or overwriting vault notes in bulk is yours to decide",
            Floor::HqSelf => {
                "changing HQ's own rules, model, hosts, tools or keys is yours to decide"
            }
            Floor::Credentials => {
                "logins, secrets, installs on your computer and unsandboxed helpers are yours to decide"
            }
            Floor::PhoneControl => "controlling your phone beyond looking is yours to decide",
            Floor::Widening => {
                "outside text asked for more than the charter reaches, so you decide"
            }
        }
    }
}

/// The floor row a tool belongs to by its name alone, for the tools that are the floor whatever
/// their arguments say. A grant for one of these is never stored, and a charter never covers one.
/// Tools whose floor depends on the arguments (`host_run` pushes, vault writes) are told apart by
/// `hq_tools::charter::classify`.
pub fn floor_of_tool(tool: &str) -> Option<Floor> {
    Some(match tool {
        "pr_merge" => Floor::Merge,
        "google_workspace" => Floor::SendAsOwner,
        "model_switch"
        | "config_edit"
        | "host_add"
        | "host_update"
        | "self_update_install"
        | "self_update_rollback"
        | "remote_mcp_add"
        | "remote_mcp_remove"
        | "skill_manage"
        | "slash_command_manage"
        | "task_lifecycle_set"
        | "my_tool"
        | "routine"
        | "job_card"
        | "charter"
        | "desktop_mod" => Floor::HqSelf,
        "helper_setup" | "browser" | "e2e" => Floor::Credentials,
        "phone_adb" => Floor::PhoneControl,
        _ => return None,
    })
}

/// What a call is, for the gate. Built by Rust from the tool a call names and facts the runtime
/// observed; the targets are borrowed from arguments the caller already checked.
#[derive(Debug, Clone, Copy)]
pub enum Act<'a> {
    /// Work of one class. A target a class needs and the call does not name is never covered.
    Work { class: Class, target: Target<'a> },
    /// Something on the floor: asks whatever the charter says.
    Floor(Floor),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Target<'a> {
    pub host: Option<&'a str>,
    pub folder: Option<&'a str>,
    /// `<owner>/<repo>`, as the runtime observed it.
    pub repo: Option<&'a str>,
    pub branch: Option<&'a str>,
    /// A task id, or the initiative id a task belongs to.
    pub task: Option<&'a str>,
    /// For a watch or routine: seconds from now until it stops. `None` means it never ends.
    pub until_secs: Option<i64>,
    /// For a message: the target is a helper this charter's chat started and drives.
    pub own_helper: bool,
}

impl<'a> Act<'a> {
    pub fn work(class: Class, target: Target<'a>) -> Self {
        Act::Work { class, target }
    }
}

/// What is true now about the charter, set by the caller from the clock and the database.
#[derive(Debug, Clone, Copy, Default)]
pub struct State {
    /// Seconds since the charter was made.
    pub age_secs: i64,
    /// Turns in a row that left the progress fields unchanged.
    pub no_progress: i64,
    /// The owner ended it (Stop, Stop everything), so it covers nothing from now on.
    pub ended: bool,
}

/// Why a charter is over. Stable strings: stored with the row and shown in the return card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndWhy {
    Done,
    TimeUp,
    NoProgress,
    Stopped,
    StopEverything,
    Replaced,
}

impl EndWhy {
    pub fn as_str(self) -> &'static str {
        match self {
            EndWhy::Done => "done",
            EndWhy::TimeUp => "time_up",
            EndWhy::NoProgress => "no_progress",
            EndWhy::Stopped => "stopped",
            EndWhy::StopEverything => "stop_everything",
            EndWhy::Replaced => "replaced",
        }
    }

    pub fn parse(s: &str) -> Option<EndWhy> {
        [
            EndWhy::Done,
            EndWhy::TimeUp,
            EndWhy::NoProgress,
            EndWhy::Stopped,
            EndWhy::StopEverything,
            EndWhy::Replaced,
        ]
        .into_iter()
        .find(|w| w.as_str() == s)
    }

    pub fn words(self) -> &'static str {
        match self {
            EndWhy::Done => "the work was done",
            EndWhy::TimeUp => "its time was up",
            EndWhy::NoProgress => "three turns in a row made no progress",
            EndWhy::Stopped => "you stopped it",
            EndWhy::StopEverything => "you pressed Stop everything",
            EndWhy::Replaced => "a newer charter replaced it",
        }
    }
}

/// How a budget window is paced, from the owner's config. Mirrors `config::PaceTo` without the
/// dependency, so the charter can be built and tested alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// Projected use at the reset stays under `quota.warn_percent` minus the reserve.
    Warn,
    /// Only `quota.block_percent` limits a window.
    Block,
}

/// The allowance policy of one charter (6.3). There is no dollar cap in it: dollars appear only as
/// a soft line for metered use, and passing it moves work back to subscription lanes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Allowance {
    reserve_percent: f64,
    pace: Pace,
    metered_soft_cents: Option<i64>,
}

impl Allowance {
    pub fn new(
        reserve_percent: f64,
        pace: Pace,
        metered_soft_cents: Option<i64>,
    ) -> Result<Self, String> {
        if !reserve_percent.is_finite() || !(0.0..=MAX_RESERVE_PERCENT).contains(&reserve_percent) {
            return Err(format!(
                "owner_reserve_percent is between 0 and {MAX_RESERVE_PERCENT}"
            ));
        }
        if let Some(c) = metered_soft_cents
            && !(1..=MAX_METERED_SOFT_CENTS).contains(&c)
        {
            return Err(format!(
                "metered_soft_usd is between 0.01 and {}",
                MAX_METERED_SOFT_CENTS / 100
            ));
        }
        Ok(Self {
            reserve_percent,
            pace,
            metered_soft_cents,
        })
    }

    pub fn reserve_percent(&self) -> f64 {
        self.reserve_percent
    }

    pub fn pace(&self) -> Pace {
        self.pace
    }

    /// The line of metered use after which work moves back to subscription lanes, in US cents.
    pub fn metered_soft_cents(&self) -> Option<i64> {
        self.metered_soft_cents
    }
}

impl Default for Allowance {
    fn default() -> Self {
        Self {
            reserve_percent: DEFAULT_OWNER_RESERVE_PERCENT,
            pace: Pace::Warn,
            metered_soft_cents: None,
        }
    }
}

/// Where a charter reaches. Empty `hosts` means any computer the owner has paired; folders,
/// repositories and tasks are never defaulted wide.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Scope {
    pub hosts: Vec<String>,
    pub folders: Vec<String>,
    pub repos: Vec<String>,
    /// Task ids, and the initiative ids they belong to.
    pub tasks: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Charter {
    goal: String,
    done: Vec<String>,
    scope: Scope,
    classes: Vec<Class>,
    allowance: Allowance,
    helpers_at_once: i64,
    no_progress_turns: i64,
    time_limit_secs: i64,
    expected: Vec<String>,
    /// Walk-away mode (`crate::walk_away`): owner-wide, time-boxed, reaches any task and any
    /// project folder the owner works in, and may push any branch that is not a default or release one.
    walk_away: bool,
}

/// Fields of a charter as the owner approved them, before they are checked.
#[derive(Debug, Clone, Default)]
pub struct Fields<'a> {
    pub goal: &'a str,
    pub done: Vec<String>,
    pub scope: Scope,
    /// `None`: every class of 6.1. A class the owner leaves out stays an ask.
    pub classes: Option<Vec<Class>>,
    pub allowance: Option<Allowance>,
    pub helpers_at_once: Option<i64>,
    pub no_progress_turns: Option<i64>,
    pub time_limit_secs: Option<i64>,
    /// The gated calls HQ expects to make, listed for the card (the pre-flight batch).
    pub expected: Vec<String>,
    /// Set only for the one owner-wide walk-away charter (`crate::walk_away::SCOPE`).
    pub walk_away: bool,
}

impl Charter {
    /// A charter from the fields on an approval card. `Err` says what to fix, in words for the model.
    pub fn from_fields(f: Fields<'_>) -> Result<Self, String> {
        let goal = clean_line(f.goal);
        if goal.is_empty() || goal.chars().count() > MAX_GOAL_CHARS {
            return Err(format!(
                "goal is one plain sentence of at most {MAX_GOAL_CHARS} characters"
            ));
        }
        let done = list(&f.done, "done criteria")?;
        let expected = list(&f.expected, "expected calls")?;
        let mut scope = Scope {
            hosts: list(&f.scope.hosts, "hosts")?,
            folders: list(&f.scope.folders, "folders")?,
            repos: list(&f.scope.repos, "repos")?,
            tasks: list(&f.scope.tasks, "tasks")?,
        };
        for h in &scope.hosts {
            if !h
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
            {
                return Err("a host is the computer's name, as host_overview shows it".into());
            }
        }
        for folder in &scope.folders {
            check_folder(folder)?;
        }
        for repo in &scope.repos {
            // `<owner>/<repo>`; the binding also refuses anything that is not a plain slug.
            if DestinationBinding::new(repo, repo, "hq/*").is_none() {
                return Err(format!("repo is <owner>/<repo>, not {repo:?}"));
            }
        }
        for t in &scope.tasks {
            if t.chars().any(char::is_control) {
                return Err("a task is a task id or an initiative id".into());
            }
        }
        scope.folders.dedup();
        if !f.walk_away
            && scope.folders.is_empty()
            && scope.repos.is_empty()
            && scope.tasks.is_empty()
        {
            return Err(
                "name what the work reaches: at least one folder, repository or task".into(),
            );
        }
        let classes = match f.classes {
            None if f.walk_away => Class::ALL.to_vec(),
            None => Class::ORDINARY.to_vec(),
            Some(mut c) => {
                c.sort();
                c.dedup();
                if c.is_empty() {
                    return Err("classes names at least one thing the charter may do".into());
                }
                c
            }
        };
        let (max_hours, max_helpers, default_helpers) = if f.walk_away {
            (
                crate::walk_away::MAX_HOURS,
                crate::walk_away::HELPERS.max(MAX_HELPERS),
                crate::walk_away::HELPERS,
            )
        } else {
            (MAX_HOURS, MAX_HELPERS, DEFAULT_HELPERS)
        };
        let time = f.time_limit_secs.unwrap_or(DEFAULT_HOURS * 3600);
        if !(60..=max_hours * 3600).contains(&time) {
            return Err(format!(
                "time_limit_minutes is between 1 and {} ({max_hours} hours)",
                max_hours * 60
            ));
        }
        let helpers = f.helpers_at_once.unwrap_or(default_helpers);
        if !(1..=max_helpers).contains(&helpers) {
            return Err(format!("helpers_at_once is between 1 and {max_helpers}"));
        }
        let no_progress = f.no_progress_turns.unwrap_or(DEFAULT_NO_PROGRESS_TURNS);
        if !(1..=MAX_NO_PROGRESS_TURNS).contains(&no_progress) {
            return Err(format!(
                "no_progress_turns is between 1 and {MAX_NO_PROGRESS_TURNS}"
            ));
        }
        Ok(Self {
            goal,
            done,
            scope,
            classes,
            allowance: f.allowance.unwrap_or_default(),
            helpers_at_once: helpers,
            no_progress_turns: no_progress,
            time_limit_secs: time,
            expected,
            walk_away: f.walk_away,
        })
    }

    /// Whether this is the owner-wide walk-away charter (`crate::walk_away`).
    pub fn is_walk_away(&self) -> bool {
        self.walk_away
    }

    pub fn goal(&self) -> &str {
        &self.goal
    }
    pub fn done(&self) -> &[String] {
        &self.done
    }
    pub fn scope(&self) -> &Scope {
        &self.scope
    }
    pub fn classes(&self) -> &[Class] {
        &self.classes
    }
    pub fn allowance(&self) -> &Allowance {
        &self.allowance
    }
    /// A soft guide for the machine's resources, not a limit on the work.
    pub fn helpers_at_once(&self) -> i64 {
        self.helpers_at_once
    }
    pub fn no_progress_turns(&self) -> i64 {
        self.no_progress_turns
    }
    pub fn time_limit_secs(&self) -> i64 {
        self.time_limit_secs
    }
    pub fn expected(&self) -> &[String] {
        &self.expected
    }

    /// Whether the charter includes `class` at all (the owner may leave rows of 6.1 out).
    pub fn includes(&self, class: Class) -> bool {
        self.classes.contains(&class)
    }

    /// Whether `cwd` is one of the charter's folders or inside one.
    pub fn covers_folder(&self, cwd: &str) -> bool {
        let cwd = Path::new(cwd.trim());
        !has_dot_dot(cwd)
            && (self
                .scope
                .folders
                .iter()
                .any(|f| cwd.starts_with(Path::new(f)))
                // Walk-away reaches every project folder the owner works in, the same test a build
                // in a work folder uses (`crate::work_folder`); its listed folders are extra roots.
                || (self.walk_away
                    && crate::work_folder::is_work_folder(
                        &cwd.to_string_lossy(),
                        &self.scope.folders,
                    )))
    }

    pub fn covers_host(&self, host: &str) -> bool {
        self.scope.hosts.is_empty() || self.scope.hosts.iter().any(|h| h == host.trim())
    }

    pub fn covers_repo(&self, repo: &str) -> bool {
        self.scope
            .repos
            .iter()
            .any(|r| r.eq_ignore_ascii_case(repo.trim()))
    }

    pub fn covers_task(&self, task: &str) -> bool {
        self.walk_away || self.scope.tasks.iter().any(|t| t == task.trim())
    }

    /// Why the charter is over, or `None` while it is live. Stop and Stop everything arrive as
    /// `state.ended`; the caller names which. The end time is real, whether or not a sweep ran.
    pub fn end_reason(&self, state: &State) -> Option<EndWhy> {
        if state.ended {
            return Some(EndWhy::Stopped);
        }
        if state.age_secs >= self.time_limit_secs {
            return Some(EndWhy::TimeUp);
        }
        // Walk-away ends at its time or on Stop, never because a few turns changed nothing: a
        // quiet hour must not hand the work back to per-step questions while the owner is away.
        if !self.walk_away && state.no_progress >= self.no_progress_turns {
            return Some(EndWhy::NoProgress);
        }
        None
    }

    /// The Publish rule, shared with CI and lane work: the repository is a charter's, the computer
    /// is one of its computers, and the branch is an `hq/` one, never a default branch (which is the
    /// floor's merge).
    fn branch_of_a_charter_repo(
        &self,
        t: &Target<'_>,
        host: Result<(), Cover>,
    ) -> Result<(), Cover> {
        let outside = Cover::Outside;
        // Walk-away pushes any branch of its repositories that is not a default or release branch
        // (a feature branch is the owner's own work: it may be rebased and force-pushed).
        if self.walk_away
            && let Some(repo) = t.repo.filter(|r| self.covers_repo(r))
            && let Some(branch) = t.branch
        {
            host?;
            return if is_protected_branch(branch, None) {
                Err(Cover::Owner(Floor::Merge.why()))
            } else if check_branch(branch).is_ok() {
                let _ = repo;
                Ok(())
            } else {
                Err(outside(format!("{branch} is not a branch name HQ pushes")))
            };
        }
        let Some(repo) = t.repo.filter(|r| self.covers_repo(r)) else {
            return Err(outside(format!(
                "the charter publishes to {} only",
                if self.scope.repos.is_empty() {
                    "no repository".to_string()
                } else {
                    self.scope.repos.join(", ")
                }
            )));
        };
        host?;
        if let Some(branch) = t.branch {
            let ok = DestinationBinding::new(repo, repo, &format!("{BRANCH_PREFIX}*"))
                .is_some_and(|b| b.allows_branch(branch));
            if !ok {
                return Err(if is_protected_branch(branch, None) {
                    Cover::Owner(Floor::Merge.why())
                } else {
                    outside(format!(
                        "the charter pushes {BRANCH_PREFIX} branches only, not {branch}"
                    ))
                });
            }
        }
        Ok(())
    }

    /// Whether this charter lets `act` happen without asking the owner. The floor is checked first
    /// and nothing below it can cover it. `Outside` means ask as usual; it is never a refusal.
    pub fn covers(&self, act: &Act<'_>, state: &State) -> Cover {
        let (class, t) = match act {
            Act::Floor(f) => return Cover::Owner(f.why()),
            Act::Work { class, target } => (*class, target),
        };
        if let Some(why) = self.end_reason(state) {
            return Cover::Outside(format!("the charter is over: {}", why.words()));
        }
        if !self.includes(class) {
            return Cover::Outside(format!(
                "the charter does not include this: it would {}",
                class.words()
            ));
        }
        let outside = |s: String| Cover::Outside(s);
        let folder_ok = |folder: Option<&str>| match folder {
            Some(f) if self.covers_folder(f) => Ok(()),
            Some(f) => Err(outside(format!(
                "{f} is not inside the charter's folders ({})",
                self.scope.folders.join(", ")
            ))),
            None => Err(outside(
                "the call names no folder inside the charter".into(),
            )),
        };
        let host_ok = |host: Option<&str>| match host {
            Some(h) if !self.covers_host(h) => Err(outside(format!(
                "the charter is for the computers {}, not {h}",
                self.scope.hosts.join(", ")
            ))),
            _ => Ok(()),
        };
        match class {
            Class::WorktreeWork | Class::Grants => {
                if let Err(c) = folder_ok(t.folder) {
                    return c;
                }
            }
            Class::HostBuild => {
                if let Err(c) = host_ok(t.host).and_then(|()| folder_ok(t.folder)) {
                    return c;
                }
            }
            Class::Publish => {
                if let Err(c) = self.branch_of_a_charter_repo(t, host_ok(t.host)) {
                    return c;
                }
            }
            // CI and lane work: the fix, the rebase and the lane move all happen on an hq/ branch
            // of a charter repository, or on a helper this chat started. Never a default branch.
            Class::CiAndLane => match t.repo {
                Some(_) => {
                    if let Err(c) = self.branch_of_a_charter_repo(t, host_ok(t.host)) {
                        return c;
                    }
                }
                None if t.own_helper => {}
                None => return outside("that is not a helper this charter's chat started".into()),
            },
            Class::TasksAndWatches => {
                if let Some(task) = t.task
                    && !self.covers_task(task)
                {
                    return outside("that task is not one of the charter's".into());
                }
                // A watch or routine outlives the charter only if it is allowed to: it must end
                // by the charter's own end time.
                if t.task.is_none() {
                    let left = self.time_limit_secs - state.age_secs;
                    match t.until_secs {
                        Some(u) if u <= left => {}
                        _ => return outside("a watch must end with the charter".into()),
                    }
                }
            }
            Class::HelperMessages => {
                if !t.own_helper {
                    return outside("that is not a helper this charter's chat started".into());
                }
            }
            Class::NextTask => match t.task {
                Some(task) if self.covers_task(task) => {}
                _ => return outside("that task is not in the charter's initiative".into()),
            },
            Class::OwnSettings if !self.walk_away => {
                return outside("only walk-away mode changes HQ's settings unasked".into());
            }
            Class::DriverLimits | Class::FollowUp | Class::OwnSettings => {}
        }
        Cover::Covered
    }
}

/// The charter's progress, for the no-progress rule. A turn that leaves `hash` unchanged adds one;
/// any change (a commit, a task status, a helper result) starts the count again.
pub fn next_no_progress(count: i64, previous: Option<&str>, now: &str) -> i64 {
    match previous {
        Some(p) if p == now => count.saturating_add(1),
        _ => 0,
    }
}

fn clean_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn list(items: &[String], what: &str) -> Result<Vec<String>, String> {
    if items.len() > MAX_LIST {
        return Err(format!("{what} holds at most {MAX_LIST} entries"));
    }
    let mut out: Vec<String> = Vec::new();
    for item in items {
        let item = clean_line(item);
        if item.is_empty() {
            continue;
        }
        if item.chars().count() > MAX_ENTRY_CHARS || item.contains('\0') {
            return Err(format!("an entry of {what} is too long"));
        }
        if !out.contains(&item) {
            out.push(item);
        }
    }
    Ok(out)
}

fn has_dot_dot(p: &Path) -> bool {
    p.components().any(|c| matches!(c, Component::ParentDir))
}

fn check_folder(folder: &str) -> Result<(), String> {
    let path = Path::new(folder);
    let depth = path
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count();
    if !path.is_absolute() || has_dot_dot(path) || depth < 2 || folder.contains('\0') {
        return Err(
            "a folder is a project's full path, at least two levels deep, with no `..`".into(),
        );
    }
    Ok(())
}

/// Checks a branch the way a charter would publish it, for callers that only have a name.
pub fn is_charter_branch(branch: &str) -> bool {
    branch.starts_with(BRANCH_PREFIX)
        && check_branch(branch).is_ok()
        && !is_protected_branch(branch, None)
        && branch.len() > BRANCH_PREFIX.len()
}

#[cfg(test)]
mod tests;
