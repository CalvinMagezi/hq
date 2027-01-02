//! The Terminals window's whole behaviour behind a few calls: edit the layout, keep it on disk,
//! start and view panes, and describe what the sidebar shows. The Tauri shell turns these calls
//! into commands and carries pane output to the window; nothing here knows about a window.

use super::branches::Branches;
use super::desk::{self, DeskError, InstalledAgent};
use super::draft::Drafts;
use super::git::{self, GitInfo};
use super::handover::{self, Gate, Moved};
use super::layout::{Dir, Layout, LayoutError, Side};
use super::notice_prefs::{self, Prefs};
use super::notices::{Notices, Round};
use super::opened;
use super::own_host::{self, Ensured, OwnHostError};
use super::presence_out::{PROGRAM_META, PresenceOut};
use super::session::{SessionError, Sessions, ShellSpec, Sink};
use super::watch::Watch;
use super::{procs, store};
use crate::agents::AgentView;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long the list of installed coding helpers is reused before PATH is scanned again.
const AGENTS_FRESH: Duration = Duration::from_secs(30);
/// How long a `ps` result is reused. Under the notice loop's 3 s, so each notice look still sees a fresh list.
const PS_FRESH: Duration = Duration::from_millis(2500);
/// Most folders offered while someone types a path.
const MAX_SUGGESTIONS: usize = 12;

/// One change to the layout, as the window sends it.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    /// A new space for a folder, typed or chosen. `~` stands for the home folder.
    NewSpace {
        folder: String,
    },
    /// A new tab (a new terminal) in a space, where the terminal `pane` is now, else in the space's folder.
    NewTab {
        space: String,
        #[serde(default)]
        pane: Option<String>,
        /// Filled by [`App::act`], never by the window.
        #[serde(skip)]
        folder: Option<PathBuf>,
    },
    /// A new desk in a space: creates a git worktree for `branch` and starts `agent` with `job`.
    NewDesk {
        space: String,
        agent: String,
        job: String,
        branch: String,
        /// Filled by [`App::act`], never by the window.
        #[serde(skip)]
        desk: Option<Desk>,
    },
    Split {
        pane: String,
        dir: Dir,
    },
    ClosePane {
        pane: String,
    },
    CloseTab {
        tab: String,
    },
    CloseSpace {
        space: String,
    },
    Focus {
        pane: String,
    },
    ShowSpace {
        space: String,
    },
    ShowTab {
        tab: String,
    },
    SetRatio {
        split: String,
        ratio: f32,
    },
    RenameSpace {
        space: String,
        name: Option<String>,
    },
    RenameTab {
        tab: String,
        name: Option<String>,
    },
    MoveSpace {
        space: String,
        to: usize,
    },
    MoveTab {
        tab: String,
        to: usize,
    },
    /// Trades places with the pane on this side of `pane`, when there is one.
    MovePane {
        pane: String,
        side: Side,
    },
    /// Takes a pane out of a split terminal into a terminal of its own.
    BreakPane {
        pane: String,
    },
    /// Puts terminal `tab` inside terminal `into`, beside it or under it.
    MergeTab {
        tab: String,
        into: String,
        dir: Dir,
    },
}

/// A desk's worktree, made and ready, and what starts its agent there.
#[derive(Debug, Clone)]
pub struct Desk {
    worktree: PathBuf,
    argv: Vec<String>,
}

/// Everything the window draws, in one read.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub layout: Layout,
    /// The branch of each space's folder, by space id.
    pub git: BTreeMap<String, GitInfo>,
    /// False when the terminal host does not answer.
    pub reachable: bool,
    /// What the host knows of each pane, by pane id.
    pub panes: BTreeMap<String, AgentView>,
    /// The helpers HQ started on this machine's own host (not the terminals of this window), with
    /// who started each. Empty when that host is not running.
    pub helpers: Vec<AgentView>,
    /// The browser lanes running or lately ended on this computer (`lanes.rs`), newest first.
    pub lanes: Vec<super::lanes::Lane>,
    /// Coding helpers from `helpers::SPECS` found installed on this computer.
    pub agents: Vec<InstalledAgent>,
    pub home: PathBuf,
}

#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("{0}")]
    Layout(#[from] LayoutError),
    #[error("{0}")]
    Session(#[from] SessionError),
    #[error("{0}")]
    Desk(#[from] DeskError),
    #[error("{0} is not a folder on this computer")]
    NotAFolder(String),
    #[error("could not save the layout: {0}")]
    Save(String),
    /// Typing into a helper nobody took over. Its view is for watching.
    #[error("this helper is only being watched: take over to type into it")]
    ReadOnly,
}

/// Panes of the helper view carry this in front of the helper's name, so one set of terminal
/// commands serves both the window's own shells and the helpers.
pub const HELPER_PREFIX: &str = "h:";

pub struct App {
    desktop_dir: PathBuf,
    home: PathBuf,
    layout_path: PathBuf,
    layout: Mutex<Layout>,
    sessions: Sessions,
    /// Views of the helpers on the machine's own host: watched, and typed into only after a take
    /// over. Their pane ids reach the sink with `HELPER_PREFIX` in front.
    helper_sessions: Sessions,
    /// Helpers (by name) the person took over.
    taken: Mutex<HashSet<String>>,
    branches: Branches,
    agents: Mutex<Option<(Instant, Vec<InstalledAgent>)>>,
    watch: Mutex<Watch>,
    /// What the last full look found, so an edit can answer without looking again.
    seen: Mutex<(bool, Vec<AgentView>)>,
    seen_at: Mutex<Instant>,
    /// The process list of the last `ps`, so the window's look and the notice look, which both
    /// ask, share one. An agent started by hand shows up at the next look after it expires.
    procs: Mutex<Option<(Instant, Vec<procs::Proc>)>>,
    presence: PresenceOut,
    /// The panes with words of the person's in them that are not sent yet.
    drafts: Mutex<Drafts>,
    /// Where the machine's helpers live, and what the last look found there.
    helper_dir: PathBuf,
    seen_helpers: Mutex<Vec<AgentView>>,
    notices: Mutex<Notices>,
    /// Holds callers back while the terminal host is being moved onto a new build.
    moving: Arc<Gate>,
    /// The `hq` that started the host last, so a host that ended can be started again from here.
    program: Mutex<Option<PathBuf>>,
    notice_prefs: Mutex<Prefs>,
    notice_prefs_path: PathBuf,
}

impl App {
    pub fn new(desktop_dir: PathBuf, home: PathBuf, sink: Sink) -> Self {
        let layout_path = store::path_in(&desktop_dir);
        let layout = store::load(&layout_path);
        let presence_dir = desktop_dir.join("presence");
        let notice_prefs_path = notice_prefs::path_in(&desktop_dir);
        let helper_dir = hq_core::config::native_host_dir();
        // The folders shown are ones agents write to, and what git runs there is theirs.
        #[cfg(unix)]
        {
            let run_dir = helper_dir.clone();
            hq_host::guard_git(move || {
                let config = hq_core::config::HqConfig::load().ok()?;
                Some(hq_host::Guarded {
                    run_dir: run_dir.clone(),
                    hq: hq_host::HqPaths::of_config(&config),
                })
            });
        }
        let helper_sink: Sink = {
            let sink = sink.clone();
            std::sync::Arc::new(move |pane, event| sink(&format!("{HELPER_PREFIX}{pane}"), event))
        };
        let helper_sessions = Sessions::new(helper_dir.clone(), ShellSpec::from_env(), helper_sink);
        let sessions = Sessions::new(
            own_host::host_dir(&desktop_dir),
            ShellSpec::from_env().with_env("HQ_PRESENCE_DIR", &presence_dir.to_string_lossy()),
            sink,
        );
        Self {
            desktop_dir,
            home,
            layout_path,
            layout: Mutex::new(layout),
            sessions,
            helper_sessions,
            taken: Mutex::default(),
            branches: Branches::default(),
            agents: Mutex::new(None),
            watch: Mutex::default(),
            seen: Mutex::new((true, Vec::new())),
            seen_at: Mutex::new(Instant::now() - Duration::from_secs(3600)),
            procs: Mutex::new(None),
            presence: PresenceOut::new(presence_dir),
            drafts: Mutex::default(),
            helper_dir,
            seen_helpers: Mutex::default(),
            notices: Mutex::default(),
            moving: Arc::default(),
            program: Mutex::new(None),
            notice_prefs: Mutex::new(notice_prefs::load(&notice_prefs_path)),
            notice_prefs_path,
        }
    }

    /// Makes sure the terminal host runs. Blocking.
    pub fn start(&self, hq_program: &Path) -> Result<Ensured, OwnHostError> {
        *self.program.lock().unwrap() = Some(hq_program.to_path_buf());
        // A move in progress starts the new host itself; starting one now would race it.
        self.moving.wait();
        own_host::ensure(hq_program, &self.desktop_dir)
    }

    /// Starts the host again when it has ended and the app knows which `hq` to start. Quiet when
    /// it already runs. This is what turns "no such file" into a pane that simply attaches.
    fn revive(&self) -> bool {
        let program = self.program.lock().unwrap().clone();
        match program {
            Some(p) => own_host::ensure(&p, &self.desktop_dir).is_ok(),
            None => false,
        }
    }

    /// Whether the terminal host is on an older build than this app with terminals open, and how
    /// many are open.
    pub fn host_behind(&self, build: &crate::update::channel::Build) -> Option<u64> {
        let s = crate::update::host_status(&own_host::host_dir(&self.desktop_dir))?;
        let open = s["agents"].as_u64().unwrap_or(0);
        let line = crate::update::versions::host_mark(&s, build);
        (open > 0 && line != crate::update::versions::Mark::Same).then_some(open)
    }

    /// Moves the terminal host onto the installed build and brings every shell back, resuming each
    /// agent that was running. Blocking, and one at a time: panes that open meanwhile wait for the
    /// new host.
    pub fn move_host(&self, hq_program: &Path) -> Result<Moved, String> {
        *self.program.lock().unwrap() = Some(hq_program.to_path_buf());
        let _held = self.moving.begin();
        match self.reload_in_place() {
            Some(moved) => Ok(moved),
            None => self.run_move(hq_program),
        }
    }

    /// A host that can take the new build with its shells running does, and nothing ends.
    fn reload_in_place(&self) -> Option<Moved> {
        let kept = crate::update::reload_host(&own_host::host_dir(&self.desktop_dir))?;
        Some(Moved {
            ended: 0,
            restored: kept,
            resumed: Vec::new(),
            failed: Vec::new(),
        })
    }

    fn run_move(&self, hq_program: &Path) -> Result<Moved, String> {
        let folders: BTreeMap<String, PathBuf> = self
            .layout
            .lock()
            .unwrap()
            .panes()
            .into_iter()
            .map(|p| (p.id.clone(), p.folder.clone()))
            .collect();
        handover::run(
            &self.sessions,
            &self.desktop_dir,
            &folders,
            || handover::end_host(&self.sessions),
            || {
                own_host::ensure(hq_program, &self.desktop_dir)
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            },
        )
    }

    /// At launch: finishes a move an earlier run began and did not end, or, right after an update,
    /// moves a host that is still on the old build. Call with the gate already held (`begin_move`),
    /// so the window's panes wait for the outcome instead of attaching to a host about to go.
    pub fn startup_handover(
        &self,
        hq_program: &Path,
        after_update: bool,
        build: &crate::update::channel::Build,
    ) -> Option<Moved> {
        *self.program.lock().unwrap() = Some(hq_program.to_path_buf());
        if handover::load_plan(&self.desktop_dir).is_some() {
            own_host::ensure(hq_program, &self.desktop_dir).ok()?;
            return handover::finish(&self.sessions, &self.desktop_dir, 0).ok();
        }
        if after_update && self.host_behind(build).is_some() {
            return self
                .reload_in_place()
                .or_else(|| self.run_move(hq_program).ok());
        }
        None
    }

    /// Holds every pane open back until the returned guard is dropped. The app takes it before the
    /// window shows its panes when it has just been updated.
    pub fn begin_move(&self) -> handover::GateGuard {
        self.moving.begin()
    }

    /// Whether any space is saved, so the app can open the window at launch.
    pub fn has_spaces(&self) -> bool {
        !self.layout.lock().unwrap().spaces.is_empty()
    }

    /// A full look: asks the host and the process list what each pane runs. Takes a moment (the
    /// process list is the slow part), so the window asks for it on a timer, not on every click.
    pub fn view(&self) -> View {
        self.adopt_opened();
        let (reachable, agents) = self.panes();
        *self.seen.lock().unwrap() = (reachable, agents.clone());
        self.write_presence(reachable, &agents);
        *self.seen_helpers.lock().unwrap() = self.helpers();
        self.refresh_branches();
        *self.seen_at.lock().unwrap() = Instant::now();
        self.compose(reachable, agents)
    }

    /// Gives a tab to each shell opened for an agent from elsewhere (`opened`). A note stays while
    /// the host does not answer or the window is full, and goes once its shell is shown or gone.
    fn adopt_opened(&self) {
        let notes = opened::notes(&self.desktop_dir);
        if notes.is_empty() {
            return;
        }
        let status = self.sessions.status();
        if !status.reachable {
            return;
        }
        let mut layout = self.layout.lock().unwrap();
        for note in notes {
            let runs = status
                .agents
                .iter()
                .any(|a| a.name == note.pane && a.need != crate::agents::Need::Exited);
            if runs {
                let mut next = layout.clone();
                if next
                    .adopt(&note.pane, note.folder, "Opened by an agent")
                    .is_err()
                    || store::save(&self.layout_path, &next).is_err()
                {
                    continue;
                }
                *layout = next;
            }
            let _ = std::fs::remove_file(&note.file);
        }
    }

    /// What to tell the person about their agents now. Uses the window's own last look when it is
    /// recent, and looks itself otherwise (the window may be closed while the agents work).
    /// `watching` is whether the person has the terminals in front of them.
    pub fn notices(&self, watching: bool) -> Round {
        let fresh = self.seen_at.lock().unwrap().elapsed() < Duration::from_secs(2);
        let view = if fresh {
            self.view_cached()
        } else {
            self.view()
        };
        let front = watching.then(|| self.focused_pane()).flatten();
        let level = self.notice_prefs().level;
        self.notices
            .lock()
            .unwrap()
            .observe(&view, front.as_deref(), level, Instant::now())
    }

    /// What the person chose about notices.
    pub fn notice_prefs(&self) -> Prefs {
        *self.notice_prefs.lock().unwrap()
    }

    /// What the This computer tab shows about notices: the choices, what the system says, and how
    /// many terminals wait for the person (read from the last look, without making a new one).
    pub fn notice_view(&self, permission: notice_prefs::Permission) -> notice_prefs::View {
        let waiting = super::notices::blocked(&self.view_cached());
        notice_prefs::view(self.notice_prefs(), permission, waiting)
    }

    pub fn set_notice_prefs(&self, prefs: Prefs) -> std::io::Result<()> {
        *self.notice_prefs.lock().unwrap() = prefs;
        notice_prefs::save(&self.notice_prefs_path, &prefs)
    }

    /// The pane the keyboard is in: the focused pane of the space and tab on show.
    pub fn focused_pane(&self) -> Option<String> {
        let layout = self.layout.lock().unwrap();
        let space = layout
            .spaces
            .iter()
            .find(|s| layout.active.as_deref() == Some(s.id.as_str()))
            .or(layout.spaces.first())?;
        let tab = space
            .tabs
            .iter()
            .find(|t| t.id == space.active_tab)
            .or(space.tabs.first())?;
        Some(tab.focus.clone())
    }

    /// The layout as it is now with what the last full look found about the panes. Instant.
    fn view_cached(&self) -> View {
        let (reachable, agents) = self.seen.lock().unwrap().clone();
        self.compose(reachable, agents)
    }

    fn compose(&self, reachable: bool, agents: Vec<AgentView>) -> View {
        let layout = self.layout.lock().unwrap().clone();
        let git = layout
            .spaces
            .iter()
            .map(|s| (s.id.clone(), self.branches.known(&s.folder)))
            .collect();
        View {
            layout,
            git,
            reachable,
            panes: agents.into_iter().map(|a| (a.name.clone(), a)).collect(),
            helpers: self.seen_helpers.lock().unwrap().clone(),
            lanes: super::lanes::read(&self.desktop_dir.join("lanes")),
            agents: self.installed_agents(),
            home: self.home.clone(),
        }
    }

    fn installed_agents(&self) -> Vec<InstalledAgent> {
        let mut cached = self.agents.lock().unwrap();
        if let Some((at, list)) = cached.as_ref()
            && at.elapsed() < AGENTS_FRESH
        {
            return list.clone();
        }
        let dirs =
            crate::helpers::search_dirs(Some(&self.home), std::env::var_os("PATH").as_deref());
        let list = desk::installed_agents(&dirs);
        *cached = Some((Instant::now(), list.clone()));
        list
    }

    /// What the host knows of every pane, with the agent found in each shell. A pane whose shell
    /// runs a known agent is read with that agent's rules from then on, which is where Working,
    /// Needs you and Idle come from.
    fn panes(&self) -> (bool, Vec<AgentView>) {
        let mut status = self.sessions.status();
        let roots: BTreeMap<String, u32> = status
            .agents
            .iter()
            .filter_map(|a| Some((a.name.clone(), a.pid?)))
            .collect();
        let kinds = if roots.is_empty() {
            BTreeMap::new()
        } else {
            procs::kinds(&self.process_list(), &roots)
        };
        let live: BTreeMap<String, Option<u32>> = status
            .agents
            .iter()
            .map(|a| (a.name.clone(), a.pid))
            .collect();
        let changes = self.watch.lock().unwrap().changes(&live, &kinds);
        let mut changed = false;
        for (pane, kind) in changes {
            if self.sessions.set_detect(&pane, kind).is_ok() {
                let shell = live.get(&pane).copied().flatten();
                self.watch.lock().unwrap().told(&pane, shell, kind);
                changed = true;
            }
        }
        if changed {
            status = self.sessions.status();
        }
        let mut programs = match roots.is_empty() {
            true => BTreeMap::new(),
            false => procs::programs(&self.process_list(), &roots),
        };
        let now = Instant::now();
        let mut watch = self.watch.lock().unwrap();
        for a in &mut status.agents {
            a.agent = kinds.get(&a.name).map(|k| (*k).to_string());
            if let Some(program) = programs.remove(&a.name).filter(|_| a.agent.is_none()) {
                a.meta.insert(PROGRAM_META.into(), program);
            }
            a.since_secs = watch.since(&a.name, a.need, a.quiet_secs, now);
        }
        (status.reachable, status.agents)
    }

    /// The running processes, from `ps` at most once per `PS_FRESH`. A look costs a process
    /// spawn and a parse of every command line on the machine, and the window asks every 1.5 s.
    fn process_list(&self) -> Vec<procs::Proc> {
        let mut cached = self.procs.lock().unwrap();
        if let Some((at, list)) = cached.as_ref()
            && at.elapsed() < PS_FRESH
        {
            return list.clone();
        }
        let list = procs::scan();
        *cached = Some((Instant::now(), list.clone()));
        list
    }

    /// Tells `hq space` who is in each space. Nothing is written for a host that did not answer:
    /// a note built from nothing would claim every agent had gone.
    fn write_presence(&self, reachable: bool, agents: &[AgentView]) {
        if !reachable {
            return;
        }
        let by_pane: BTreeMap<String, AgentView> =
            agents.iter().map(|a| (a.name.clone(), a.clone())).collect();
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let layout = self.layout.lock().unwrap().clone();
        let hooked = crate::awareness::status_all(&self.home).agents;
        self.presence
            .set_hooked(hooked.iter().filter(|a| a.on).map(|a| a.agent).collect());
        self.drafts
            .lock()
            .unwrap()
            .keep(|pane| by_pane.contains_key(pane));
        self.presence
            .update_with_typer(&layout, &by_pane, now, |pane, line| {
                // Not into a prompt the person is still writing. It is said once that is sent.
                !self.drafts.lock().unwrap().has(pane) && self.sessions.prompt(pane, line).is_ok()
            });
    }

    /// Brings the spaces' branches up to date, for the timed look only: git can take a moment.
    fn refresh_branches(&self) {
        let layout = self.layout.lock().unwrap().clone();
        let folders: Vec<&Path> = layout.spaces.iter().map(|s| s.folder.as_path()).collect();
        self.branches.refresh(&folders);
    }

    /// The helpers HQ runs on this machine, those that need the person first. The ones that
    /// ended are left out.
    fn helpers(&self) -> Vec<AgentView> {
        let mut found = crate::agents::read(&self.helper_dir).agents;
        found.retain(|a| a.need != crate::agents::Need::Exited);
        found
    }

    /// Where the pane's process is now, which `cd` moves away from where it started.
    fn live_folder(&self, pane: &str) -> Option<PathBuf> {
        let agents = self.sessions.status().agents;
        let pid = agents.iter().find(|a| a.name == pane)?.pid?;
        super::procs::cwd_of(pid).filter(|dir| dir.is_dir())
    }

    /// Applies one edit, saves, stops the shells of whatever was closed, and returns the new view.
    pub fn act(&self, mut action: Action) -> Result<View, AppError> {
        if let Action::NewTab {
            pane: Some(pane),
            folder,
            ..
        } = &mut action
        {
            *folder = self.live_folder(pane);
        }
        if let Action::NewDesk {
            space,
            agent,
            job,
            branch,
            desk,
        } = &mut action
        {
            // Before the layout is locked: a checkout of a large repository takes a while, and every
            // click and look waits for that lock.
            let repo = {
                let layout = self.layout.lock().unwrap();
                let found = layout.spaces.iter().find(|s| s.id == *space);
                found
                    .map(|s| s.folder.clone())
                    .ok_or_else(|| LayoutError::Missing(space.clone()))?
            };
            let dirs =
                crate::helpers::search_dirs(Some(&self.home), std::env::var_os("PATH").as_deref());
            *desk = Some(make_desk(&repo, agent, job, branch, &dirs)?);
        }
        let closed = {
            let mut layout = self.layout.lock().unwrap();
            let closed = apply(&mut layout, action, &self.home)?;
            store::save(&self.layout_path, &layout)
                .map_err(|e| AppError::Save(crate::plain::io_words(&e)))?;
            closed
        };
        for pane in closed {
            // A shell that is already gone is the state asked for.
            let _ = self.sessions.remove(&pane);
        }
        Ok(self.view_cached())
    }

    /// Shows a pane: starts its shell if the host has none, then attaches. Blocking.
    ///
    /// A helper's pane (`h:` and its name) is only attached: with no size (0 by 0) it is watched
    /// and keeps its own size, with a size the person has taken it over.
    pub fn open(&self, pane: &str, rows: u16, cols: u16) -> Result<(), AppError> {
        if let Some(helper) = pane.strip_prefix(HELPER_PREFIX) {
            let size = (rows > 0 && cols > 0).then_some((rows, cols));
            {
                let mut taken = self.taken.lock().unwrap();
                if size.is_some() {
                    taken.insert(helper.to_string());
                } else {
                    taken.remove(helper);
                }
            }
            return Ok(self.helper_sessions.watch(helper, size)?);
        }
        let spec = self
            .layout
            .lock()
            .unwrap()
            .pane(pane)
            .cloned()
            .ok_or_else(|| LayoutError::Missing(pane.to_string()))?;
        self.moving.wait();
        match self.sessions.open(&spec, rows, cols) {
            Ok(()) => Ok(()),
            // The host ended (an update moved it, or it was stopped): start it again and attach
            // instead of showing a socket error.
            Err(first) if self.sessions.host_pid().is_none() && self.revive() => self
                .sessions
                .open(&spec, rows, cols)
                .map_err(|_| AppError::from(first)),
            Err(e) => Err(e.into()),
        }
    }

    pub fn input(&self, pane: &str, bytes: &[u8]) -> Result<(), AppError> {
        if let Some(helper) = pane.strip_prefix(HELPER_PREFIX) {
            self.may_type(helper)?;
            return Ok(self.helper_sessions.input(helper, bytes)?);
        }
        self.sessions.input(pane, bytes)?;
        self.drafts.lock().unwrap().typed(pane, bytes);
        Ok(())
    }

    pub fn resize(&self, pane: &str, rows: u16, cols: u16) -> Result<(), AppError> {
        if let Some(helper) = pane.strip_prefix(HELPER_PREFIX) {
            self.may_type(helper)?;
            return Ok(self.helper_sessions.resize(helper, rows, cols)?);
        }
        Ok(self.sessions.resize(pane, rows, cols)?)
    }

    pub fn detach(&self, pane: &str) {
        if let Some(helper) = pane.strip_prefix(HELPER_PREFIX) {
            self.taken.lock().unwrap().remove(helper);
            self.helper_sessions.detach(helper);
            return;
        }
        self.sessions.detach(pane);
    }

    fn may_type(&self, helper: &str) -> Result<(), AppError> {
        if self.taken.lock().unwrap().contains(helper) {
            Ok(())
        } else {
            Err(AppError::ReadOnly)
        }
    }

    /// Ends every view, as when the window closes. The shells keep running.
    pub fn detach_all(&self) {
        self.taken.lock().unwrap().clear();
        self.helper_sessions.detach_all();
        self.sessions.detach_all();
    }

    /// The Mac's folder panel, opened beside the active space's folder (else in the home folder).
    /// Blocks until it is closed. `None` is a cancel.
    pub fn choose_folder(&self) -> Result<Option<String>, String> {
        // The panel opens beside the folder you are in, so a sibling is one click away.
        let start = {
            let layout = self.layout.lock().unwrap();
            layout
                .spaces
                .iter()
                .find(|s| layout.active.as_deref() == Some(s.id.as_str()))
                .and_then(|s| s.folder.parent().map(Path::to_path_buf))
        }
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| self.home.clone());
        Ok(super::chooser::choose_folder(&start)?.map(|p| p.display().to_string()))
    }

    /// Shows a space's folder in Finder (the file manager elsewhere). Only the folder of a space the
    /// window holds can be shown, so the page cannot ask for any other path.
    pub fn reveal(&self, space: &str) -> Result<(), String> {
        let folder = {
            let layout = self.layout.lock().unwrap();
            layout
                .spaces
                .iter()
                .find(|s| s.id == space)
                .map(|s| s.folder.clone())
        }
        .ok_or_else(|| format!("space {space} is not open"))?;
        super::reveal::show_folder(&folder)
    }

    /// Opens a web link that was clicked in a terminal (see `links`).
    pub fn open_url(&self, url: &str) -> Result<(), String> {
        super::links::open_url(url)
    }

    /// Uncommitted changes in a pane's folder, for the End desk dialog.
    pub fn desk_changes(&self, pane: &str) -> Result<git::DeskChanges, String> {
        let folder = {
            let layout = self.layout.lock().unwrap();
            layout.pane(pane).map(|p| p.folder.clone())
        }
        .ok_or_else(|| format!("pane {pane} is not open"))?;
        git::read_changes(&folder)
    }

    /// What is left of the allowance of the agent in a pane (`usage`). `agent` is the kind the
    /// window shows for that pane; one with no reader is refused, so the window asks only about
    /// the agents this computer's host can read.
    pub fn agent_usage(&self, agent: &str) -> Result<serde_json::Value, String> {
        let lane = super::usage::lane_of(agent).ok_or("this agent has no allowance to read")?;
        let quotas = self.sessions.quota(lane).map_err(|e| e.to_string())?;
        Ok(super::usage::reading(lane, &quotas))
    }

    /// Folders that start with what has been typed, for the new-space field.
    pub fn complete(&self, typed: &str) -> Vec<String> {
        complete(typed, &self.home)
    }
}

/// Applies `action` to `layout`; returns the panes whose shells must stop.
fn apply(layout: &mut Layout, action: Action, home: &Path) -> Result<Vec<String>, AppError> {
    Ok(match action {
        Action::NewSpace { folder } => {
            let folder = resolve_folder(&folder, home)?;
            // A folder that already is a floor is shown, not opened a second time: two floors of
            // one folder read the same everywhere. More terminals in it are tabs and splits.
            let open = layout.spaces.iter().find(|s| s.folder == folder);
            match open.map(|s| s.id.clone()) {
                Some(space) => layout.show_space(&space)?,
                None => drop(layout.new_space(folder, None, None)?),
            }
            vec![]
        }
        Action::NewTab {
            space,
            pane,
            folder,
        } => {
            let folder = folder.or_else(|| Some(layout.pane(&pane?)?.folder.clone()));
            layout.new_tab(&space, folder, None)?;
            vec![]
        }
        Action::NewDesk {
            space, job, desk, ..
        } => {
            // `act` has made it by now.
            let desk = desk.ok_or_else(|| DeskError::Git("no worktree was made".into()))?;
            open_desk(layout, &space, &job, desk)?;
            vec![]
        }
        Action::Split { pane, dir } => {
            layout.split(&pane, dir, None)?;
            vec![]
        }
        Action::ClosePane { pane } => {
            layout.close_pane(&pane)?;
            vec![pane]
        }
        Action::CloseTab { tab } => layout.close_tab(&tab)?,
        Action::CloseSpace { space } => layout.close_space(&space)?,
        Action::Focus { pane } => {
            layout.focus(&pane)?;
            vec![]
        }
        Action::ShowSpace { space } => {
            layout.show_space(&space)?;
            vec![]
        }
        Action::ShowTab { tab } => {
            layout.show_tab(&tab)?;
            vec![]
        }
        Action::SetRatio { split, ratio } => {
            layout.set_ratio(&split, ratio)?;
            vec![]
        }
        Action::RenameSpace { space, name } => {
            layout.rename_space(&space, name)?;
            vec![]
        }
        Action::RenameTab { tab, name } => {
            layout.rename_tab(&tab, name)?;
            vec![]
        }
        Action::MoveSpace { space, to } => {
            layout.move_space(&space, to)?;
            vec![]
        }
        Action::MoveTab { tab, to } => {
            layout.move_tab(&tab, to)?;
            vec![]
        }
        Action::MovePane { pane, side } => {
            layout.move_pane(&pane, side)?;
            vec![]
        }
        Action::BreakPane { pane } => {
            layout.break_pane(&pane)?;
            vec![]
        }
        Action::MergeTab { tab, into, dir } => {
            layout.merge_tab(&tab, &into, dir)?;
            vec![]
        }
    })
}

/// Makes a new desk's worktree. Checks what was typed and finds the agent before touching git, so a
/// mistake leaves no worktree behind.
fn make_desk(
    repo: &Path,
    agent: &str,
    job: &str,
    branch: &str,
    helper_dirs: &[PathBuf],
) -> Result<Desk, AppError> {
    let argv = desk::agent_argv(agent, helper_dirs, job)?;
    let worktree = desk::create_worktree(repo, branch)?;
    Ok(Desk { worktree, argv })
}

fn open_desk(layout: &mut Layout, space: &str, job: &str, desk: Desk) -> Result<(), AppError> {
    layout.new_tab(space, Some(desk.worktree), Some(desk.argv))?;
    if let Some(title) = desk::tab_title(job)
        && let Some(tab_id) = layout
            .spaces
            .iter()
            .find(|s| s.id == space)
            .map(|s| s.active_tab.clone())
    {
        let _ = layout.rename_tab(&tab_id, Some(title));
    }
    Ok(())
}

/// `~` and `~/x` mean the home folder; the rest must be an absolute folder that exists.
pub fn resolve_folder(typed: &str, home: &Path) -> Result<PathBuf, AppError> {
    let typed = typed.trim();
    let path = if typed == "~" {
        home.to_path_buf()
    } else if let Some(rest) = typed.strip_prefix("~/") {
        home.join(rest)
    } else {
        PathBuf::from(typed)
    };
    if typed.is_empty() || !path.is_absolute() || !path.is_dir() {
        return Err(AppError::NotAFolder(typed.to_string()));
    }
    // A folder is kept as typed, tidied of a trailing slash.
    Ok(path.components().collect())
}

/// The folders whose names start with the last part of `typed`, inside the part before it. Hidden
/// folders only when the typed part starts with a dot.
pub fn complete(typed: &str, home: &Path) -> Vec<String> {
    let expanded = if typed == "~" {
        format!("{}/", home.display())
    } else if let Some(rest) = typed.strip_prefix("~/") {
        format!("{}/{rest}", home.display())
    } else {
        typed.to_string()
    };
    if !expanded.starts_with('/') {
        return Vec::new();
    }
    let (parent, prefix) = match expanded.rfind('/') {
        Some(0) => ("/", &expanded[1..]),
        Some(i) => (&expanded[..i], &expanded[i + 1..]),
        None => return Vec::new(),
    };
    let Ok(read) = std::fs::read_dir(parent) else {
        return Vec::new();
    };
    let lower = prefix.to_lowercase();
    let mut names: Vec<String> = read
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| prefix.starts_with('.') || !n.starts_with('.'))
        .filter(|n| n.to_lowercase().starts_with(&lower))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.truncate(MAX_SUGGESTIONS);
    names
        .into_iter()
        .map(|n| Path::new(parent).join(n).display().to_string())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn a_helper_that_was_not_taken_over_refuses_typing() {
        let dir = tempfile::tempdir().unwrap();
        let app = App::new(
            dir.path().to_path_buf(),
            dir.path().to_path_buf(),
            std::sync::Arc::new(|_, _| {}),
        );
        assert!(matches!(
            app.input("h:helper-1", b"x"),
            Err(AppError::ReadOnly)
        ));
        assert!(matches!(
            app.resize("h:helper-1", 24, 80),
            Err(AppError::ReadOnly)
        ));
        // Once taken over, the refusal is gone: what is left is "not open", as for any pane.
        app.taken.lock().unwrap().insert("helper-1".to_string());
        assert!(matches!(
            app.input("h:helper-1", b"x"),
            Err(AppError::Session(SessionError::NotOpen(_)))
        ));
        app.detach("h:helper-1");
        assert!(matches!(
            app.input("h:helper-1", b"x"),
            Err(AppError::ReadOnly)
        ));
    }

    #[test]
    fn a_typed_folder_must_exist_and_may_start_with_a_tilde() {
        let home = tempfile::tempdir().unwrap();
        folder(home.path(), "work");
        assert_eq!(
            resolve_folder("~/work", home.path()).unwrap(),
            home.path().join("work")
        );
        assert_eq!(resolve_folder("~", home.path()).unwrap(), home.path());
        assert!(resolve_folder("~/nothing", home.path()).is_err());
        assert!(resolve_folder("relative/path", home.path()).is_err());
        assert!(resolve_folder("  ", home.path()).is_err());
    }

    #[test]
    fn completing_lists_matching_folders_and_hides_dot_folders() {
        let home = tempfile::tempdir().unwrap();
        folder(home.path(), "Documents");
        folder(home.path(), "docs-old");
        folder(home.path(), ".config");
        std::fs::write(home.path().join("doc.txt"), "x").unwrap();
        let got = complete("~/Do", home.path());
        assert_eq!(
            got,
            [
                home.path().join("docs-old").display().to_string(),
                home.path().join("Documents").display().to_string()
            ]
        );
        assert_eq!(complete("~/.c", home.path()).len(), 1);
        let all = complete("~", home.path());
        assert_eq!(all.len(), 2, "{all:?}");
        assert!(complete("work", home.path()).is_empty());
    }

    #[test]
    fn closing_a_tab_hands_back_its_panes_to_stop() {
        let home = tempfile::tempdir().unwrap();
        let work = folder(home.path(), "work");
        let mut layout = Layout::default();
        apply(
            &mut layout,
            Action::NewSpace {
                folder: work.display().to_string(),
            },
            home.path(),
        )
        .unwrap();
        let space = layout.spaces[0].id.clone();
        let tab = Action::NewTab {
            space,
            pane: None,
            folder: None,
        };
        apply(&mut layout, tab, home.path()).unwrap();
        let tab = layout.spaces[0].tabs[1].id.clone();
        let pane = layout.spaces[0].tabs[1].focus.clone();
        let closed = apply(&mut layout, Action::CloseTab { tab }, home.path()).unwrap();
        assert_eq!(closed, [pane]);
        assert_eq!(layout.spaces[0].tabs.len(), 1);
    }

    #[test]
    fn a_folder_that_is_already_a_floor_is_shown_instead() {
        let home = tempfile::tempdir().unwrap();
        let (work, other) = (folder(home.path(), "work"), folder(home.path(), "other"));
        let mut layout = Layout::default();
        let open = |layout: &mut Layout, typed: String| {
            apply(layout, Action::NewSpace { folder: typed }, home.path()).unwrap();
        };
        open(&mut layout, work.display().to_string());
        open(&mut layout, other.display().to_string());
        let first = layout.spaces[0].id.clone();
        // Typed another way, it is still the same folder.
        open(&mut layout, "~/work/".to_string());
        assert_eq!(layout.spaces.len(), 2);
        assert_eq!(layout.active.as_deref(), Some(first.as_str()));
    }

    #[test]
    fn a_new_tab_opens_where_the_named_pane_is() {
        let home = tempfile::tempdir().unwrap();
        let sub = home.path().join("sub");
        let mut layout = Layout::default();
        let pane = layout.new_space(sub.clone(), None, None).unwrap().id;
        let space = layout.spaces[0].id.clone();
        layout.spaces[0].folder = home.path().to_path_buf();
        let at_pane = Action::NewTab {
            space: space.clone(),
            pane: Some(pane.clone()),
            folder: None,
        };
        apply(&mut layout, at_pane, home.path()).unwrap();
        let opened = |l: &Layout| {
            l.pane(&l.spaces[0].tabs.last().unwrap().focus)
                .unwrap()
                .folder
                .clone()
        };
        assert_eq!(opened(&layout), sub);
        // A folder read from the running shell wins over where the pane started.
        let moved = home.path().join("moved");
        let after_cd = Action::NewTab {
            space,
            pane: Some(pane),
            folder: Some(moved.clone()),
        };
        apply(&mut layout, after_cd, home.path()).unwrap();
        assert_eq!(opened(&layout), moved);
    }

    #[cfg(unix)]
    #[test]
    fn new_desk_creates_worktree_and_opens_tab_with_agent_argv() {
        #[cfg(unix)]
        use std::os::unix::fs::PermissionsExt;
        use std::process::{Command, Stdio};

        let root = crate::chooser::private_test_dir();
        let repo = folder(root.path(), "sample-repo");
        let bin = folder(root.path(), "bin");
        let exe = bin.join("claude");
        std::fs::write(&exe, "#!/bin/sh\nexit 0\n").unwrap();
        let mut perms = std::fs::metadata(&exe).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&exe, perms).unwrap();

        for args in [
            &["init", "-b", "main"][..],
            &["commit", "--allow-empty", "-m", "init"][..],
        ] {
            let ok = Command::new("git")
                .arg("-C")
                .arg(&repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?} failed");
        }

        let mut layout = Layout::default();
        let dirs = vec![bin];
        apply(
            &mut layout,
            Action::NewSpace {
                folder: repo.display().to_string(),
            },
            root.path(),
        )
        .unwrap();
        let space = layout.spaces[0].id.clone();
        let (agent, job) = ("claude-code", "Keep next value on empty login");
        let branch = "hq/login-empty-next";
        let made = make_desk(&repo, agent, job, branch, &dirs).unwrap();
        apply(
            &mut layout,
            Action::NewDesk {
                space: space.clone(),
                agent: agent.to_string(),
                job: job.to_string(),
                branch: branch.to_string(),
                desk: Some(made),
            },
            root.path(),
        )
        .unwrap();

        assert_eq!(layout.spaces[0].tabs.len(), 2);
        let tab = &layout.spaces[0].tabs[1];
        assert_eq!(tab.name.as_deref(), Some("Keep next value on empty login"));
        let pane = layout.pane(&tab.focus).unwrap();
        let expected_dir = root
            .path()
            .join(desk::DESKS_DIR)
            .join("sample-repo")
            .join("hq-login-empty-next");
        assert_eq!(pane.folder, expected_dir);
        assert!(pane.folder.is_dir());
        assert_eq!(
            pane.argv.as_deref(),
            Some(
                [
                    exe.to_string_lossy().into_owned(),
                    "Keep next value on empty login".to_string()
                ]
                .as_slice()
            )
        );
    }

    #[test]
    fn an_action_arrives_as_the_window_writes_it() {
        let a: Action =
            serde_json::from_str(r#"{"type":"split","pane":"t1","dir":"right"}"#).unwrap();
        assert!(matches!(
            a,
            Action::Split {
                dir: Dir::Right,
                ..
            }
        ));
        let b: Action =
            serde_json::from_str(r#"{"type":"rename_tab","tab":"b1","name":null}"#).unwrap();
        assert!(matches!(b, Action::RenameTab { name: None, .. }));
        let c: Action =
            serde_json::from_str(r#"{"type":"move_pane","pane":"t1","side":"left"}"#).unwrap();
        assert!(matches!(
            c,
            Action::MovePane {
                side: Side::Left,
                ..
            }
        ));
        let d: Action =
            serde_json::from_str(r#"{"type":"merge_tab","tab":"b2","into":"b1","dir":"down"}"#)
                .unwrap();
        assert!(matches!(d, Action::MergeTab { dir: Dir::Down, .. }));
        assert!(serde_json::from_str::<Action>(r#"{"type":"explode"}"#).is_err());
    }
}
