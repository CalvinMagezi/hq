//! Talking with HQ on this computer (`docs/LIVE_TALK.md`): what a talk needs, whether it is here,
//! and the one talk that may be going on. The talk itself is `hq_talk::session`; this gives it its
//! ears and voice (`voice.rs`), its quick model (`model.rs`) and HQ (`desk.rs`), and passes what
//! happens to the window.
//!
//! Nothing starts by itself. Parts are fetched and the microphone opens only on a press of a
//! button in the talk window, and the microphone is closed again when the talk ends.

pub mod desk;
mod lend;
pub mod model;
pub mod parts;
pub mod voice;

use crate::Desktop;
use crate::window_place::Rect;
use desk::{HubDesk, NoDesk};
use hq_talk::session::{self, FrontModel, Input, Setup};
pub use hq_talk::session::{Act, Shown};
use hq_talk::timing::Timing;
pub use hq_talk::wire::{EarsKind, Listening};
use hq_talk::wire::{Start, Waits};
use model::{Found, Ollama};
use parts::{Have, NoParts};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedSender, unbounded_channel};
use tokio::sync::watch;

/// The label of the talk window.
pub const LABEL: &str = "talk";
/// Its size in logical pixels.
pub const SIZE: (f64, f64) = (420.0, 520.0);
pub const MENU_ID: &str = "hq_talk";
/// Option-Shift-Space, also from other apps. It opens the window; the talk starts with its button.
pub const MENU_ACCELERATOR: &str = "Alt+Shift+Space";
/// Free space kept around the window, in logical pixels.
const EDGE: f64 = 24.0;
/// Room for the menu bar above it.
const MENU_BAR: f64 = 32.0;

/// Where the window goes on `screen` the first time: the top right corner, out of the way of what
/// the person works on, and wholly on the screen. All in physical pixels.
pub fn place_on(screen: Rect, scale: f64) -> Rect {
    let (w, h) = (SIZE.0 * scale, SIZE.1 * scale);
    let (w, h) = (w.min(screen.w), h.min(screen.h));
    Rect {
        x: (screen.x + screen.w - w - EDGE * scale).max(screen.x),
        y: (screen.y + (MENU_BAR + EDGE) * scale).min(screen.y + screen.h - h),
        w,
        h,
    }
}

/// The voices to choose from, by the number the voice model gives them. The first is the usual one.
pub const VOICES: [i32; 2] = [0, 5];
const SPEED: f32 = 1.05;
/// A talk nobody speaks in ends after this long.
const SILENT_FOR: Duration = Duration::from_secs(5 * 60);
/// Answers whose waits are kept, and how many of the latest are told about.
const WAITS_KEPT: usize = 200;
const WAITS_TOLD: usize = 50;
/// How long quitting the app waits for the talk to be saved.
const SAVE_ON_QUIT: Duration = Duration::from_secs(6);

/// What the person chose. A file from an older app is read as far as it goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Choices {
    pub voice: i32,
    pub ears: EarsKind,
    pub listening: Listening,
    /// A model of the person's own choice, by Ollama's name for it.
    pub model: Option<String>,
    /// The owner's phone may think with this computer's model while it is in a talk.
    pub lend: bool,
    /// Every wait of a talk. There is no screen for it: it is changed in the file.
    pub timing: Timing,
}

impl Default for Choices {
    fn default() -> Self {
        Self {
            voice: VOICES[0],
            ears: EarsKind::default(),
            listening: Listening::default(),
            model: None,
            lend: false,
            timing: Timing::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Thinks {
    With { model: String },
    NoModel { get: &'static str },
    NoServer,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Hub {
    Ready,
    SignIn,
    Away,
}

/// How long answers took lately, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Usual {
    pub answers: usize,
    pub half_within: u64,
    pub most_within: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Status {
    /// This build of the app has the program that hears and speaks.
    pub in_build: bool,
    pub parts: Have,
    /// Bytes still to fetch for each kind of ears.
    pub to_fetch: ToFetch,
    pub fetching: bool,
    pub no_parts: Option<NoParts>,
    pub thinks: Thinks,
    pub hub: Hub,
    pub going: bool,
    pub choices: Choices,
    pub usual: Option<Usual>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ToFetch {
    pub careful: u64,
    pub small: u64,
}

/// Why a talk did not begin. The window has words for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoTalk {
    Going,
    NotInBuild,
    Parts,
    NoModel,
    NoServer,
    SignIn,
    NoHq,
    OldHq,
    Voice,
}

/// What the window is told while it is open.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Push {
    Talk(Shown),
    Parts {
        parts: Have,
    },
    /// Something [`Status`] tells has changed.
    Look {
        look: bool,
    },
}

pub type Sink = Arc<dyn Fn(Push) + Send + Sync>;

#[derive(Default)]
struct Now {
    going: Option<UnboundedSender<Input>>,
    fetching: Option<tokio::task::AbortHandle>,
    no_parts: Option<NoParts>,
    /// The desk of the talk that ended last, to forget its words with.
    last: Option<Arc<HubDesk>>,
}

pub struct Talks {
    dir: PathBuf,
    app_dir: Option<PathBuf>,
    sink: Sink,
    choices: Mutex<Choices>,
    waits: Mutex<Vec<Waits>>,
    now: Mutex<Now>,
    /// Whether a talk is going on, for whoever waits for its end.
    on: watch::Sender<bool>,
    /// Open while the model may be lent.
    lending: Mutex<Option<lend::Lending>>,
}

fn read<T: for<'a> Deserialize<'a> + Default>(path: &Path) -> T {
    std::fs::read(path)
        .ok()
        .and_then(|text| serde_json::from_slice(&text).ok())
        .unwrap_or_default()
}

fn write(path: &Path, what: &impl Serialize) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let half = path.with_extension("half");
    std::fs::write(&half, serde_json::to_vec_pretty(what)?)?;
    std::fs::rename(half, path)
}

impl Talks {
    /// `dir` is the app's own folder; `app_dir` is where its programs live.
    pub fn new(dir: &Path, app_dir: Option<PathBuf>, sink: Sink) -> Self {
        let dir = dir.join("talk");
        Self {
            choices: Mutex::new(read(&dir.join("choices.json"))),
            waits: Mutex::new(read(&dir.join("waits.json"))),
            dir,
            app_dir,
            sink,
            now: Mutex::default(),
            on: watch::Sender::new(false),
            lending: Mutex::default(),
        }
    }

    fn parts_dir(&self) -> PathBuf {
        self.dir.join("parts")
    }

    pub fn choices(&self) -> Choices {
        self.choices.lock().unwrap().clone()
    }

    /// Keeps a choice of voice, ears or listening. What there is no screen for stays as it is.
    pub fn choose(&self, voice: i32, ears: EarsKind, listening: Listening) -> std::io::Result<()> {
        let next = {
            let mut now = self.choices.lock().unwrap();
            let next = Choices {
                voice: if VOICES.contains(&voice) {
                    voice
                } else {
                    now.voice
                },
                ears,
                listening,
                ..now.clone()
            };
            write(&self.dir.join("choices.json"), &next)?;
            *now = next.clone();
            next
        };
        if let Some(going) = &self.now.lock().unwrap().going {
            let how = next.listening;
            let _ = going.send(Input::Act(Act::Listening { how }));
        }
        Ok(())
    }

    /// Lets talks on the owner's phone think with this computer's model, or stops that at once,
    /// also for a talk that is going on. Kept for the next time the app opens.
    pub fn lend(self: &Arc<Self>, desktop: &Desktop, on: bool) -> std::io::Result<()> {
        let next = Choices {
            lend: on,
            ..self.choices()
        };
        if on {
            self.open_door(desktop)?;
        }
        write(&self.dir.join("choices.json"), &next)?;
        self.choices.lock().unwrap().lend = on;
        if !on {
            self.lending.lock().unwrap().take();
        }
        Ok(())
    }

    /// Opens the door again after the app was closed, if the owner had it open.
    pub fn lend_as_before(self: &Arc<Self>, desktop: &Desktop) {
        if self.choices().lend
            && let Err(e) = self.open_door(desktop)
        {
            tracing::warn!("this computer's model is not lent to talks: {e}");
        }
    }

    fn open_door(self: &Arc<Self>, desktop: &Desktop) -> std::io::Result<()> {
        let mut lending = self.lending.lock().unwrap();
        if lending.is_none() {
            let server = desktop.pairing.model_server();
            let dir = desktop.pairing.bridge_dir();
            *lending = Some(lend::open(self.clone(), &dir, server)?);
        }
        Ok(())
    }

    fn going(&self) -> bool {
        self.now.lock().unwrap().going.is_some()
    }

    fn left(&self, ears: EarsKind) -> u64 {
        let have = parts::have(&self.parts_dir(), &parts::needed(ears));
        have.total - have.fetched
    }

    pub async fn status(&self, desktop: &Desktop) -> Status {
        let choices = self.choices();
        let server = desktop.pairing.model_server();
        let (found, hub) = tokio::join!(
            model::find(&server, choices.model.as_deref()),
            desktop.talk_hub()
        );
        let now = self.now.lock().unwrap();
        Status {
            in_build: voice::program(self.app_dir.as_deref()).is_some(),
            parts: parts::have(&self.parts_dir(), &parts::needed(choices.ears)),
            to_fetch: ToFetch {
                careful: self.left(EarsKind::Nemotron),
                small: self.left(EarsKind::Kroko),
            },
            fetching: now.fetching.is_some(),
            no_parts: now.no_parts,
            thinks: match found {
                Found::Model(model) => Thinks::With { model },
                Found::None => Thinks::NoModel { get: model::TO_GET },
                Found::NoServer => Thinks::NoServer,
            },
            hub: match hub {
                Ok(_) => Hub::Ready,
                Err(NoDesk::SignIn) => Hub::SignIn,
                Err(_) => Hub::Away,
            },
            going: now.going.is_some(),
            choices,
            usual: usual(&self.waits.lock().unwrap()),
        }
    }

    /// Fetches the parts for the chosen ears in the background. Pressed again, it goes on.
    pub fn fetch(self: &Arc<Self>) {
        let mut now = self.now.lock().unwrap();
        if now.fetching.is_some() || now.going.is_some() {
            return;
        }
        now.no_parts = None;
        let me = self.clone();
        let ears = self.choices().ears;
        let task = tokio::spawn(async move {
            let told = me.sink.clone();
            let dir = me.parts_dir();
            let got = parts::fetch(&dir, &parts::needed(ears), move |parts| {
                told(Push::Parts { parts })
            })
            .await;
            if got.is_ok() {
                parts::tidy(&dir, ears);
            }
            {
                let mut now = me.now.lock().unwrap();
                now.fetching = None;
                now.no_parts = got.err();
            }
            (me.sink)(Push::Look { look: true });
        });
        now.fetching = Some(task.abort_handle());
    }

    /// Stops fetching. What came stays, and the next press goes on from there.
    pub fn stop_fetching(&self) {
        if let Some(task) = self.now.lock().unwrap().fetching.take() {
            task.abort();
        }
        (self.sink)(Push::Look { look: true });
    }

    /// Has the model ready before the first word: the window calls it when it opens.
    pub async fn warm(&self, desktop: &Desktop) {
        let server = desktop.pairing.model_server();
        let chosen = self.choices().model;
        if let Found::Model(name) = model::find(&server, chosen.as_deref()).await
            && let Ok(model) = Ollama::new(&server, name)
            && let Err(e) = model.warm("").await
        {
            tracing::debug!("the model of a talk was not loaded early: {e:#}");
        }
    }

    /// Begins a talk. What happens in it goes to the window as [`Push::Talk`].
    pub async fn begin(self: &Arc<Self>, desktop: &Desktop) -> Result<(), NoTalk> {
        let (say, inputs) = unbounded_channel();
        {
            let mut now = self.now.lock().unwrap();
            if now.going.is_some() {
                return Err(NoTalk::Going);
            }
            now.going = Some(say.clone());
            now.last = None;
        }
        let begun = self.open(desktop, say, inputs).await;
        if begun.is_err() {
            self.now.lock().unwrap().going = None;
        }
        begun
    }

    async fn open(
        self: &Arc<Self>,
        desktop: &Desktop,
        say: UnboundedSender<Input>,
        inputs: tokio::sync::mpsc::UnboundedReceiver<Input>,
    ) -> Result<(), NoTalk> {
        let program = voice::program(self.app_dir.as_deref()).ok_or(NoTalk::NotInBuild)?;
        let choices = self.choices();
        if !parts::have(&self.parts_dir(), &parts::needed(choices.ears)).ready {
            return Err(NoTalk::Parts);
        }
        let server = desktop.pairing.model_server();
        let model = match model::find(&server, choices.model.as_deref()).await {
            Found::Model(name) => Ollama::new(&server, name).map_err(|_| NoTalk::NoServer)?,
            Found::None => return Err(NoTalk::NoModel),
            Found::NoServer => return Err(NoTalk::NoServer),
        };
        let refused = |e: NoDesk| match e {
            NoDesk::SignIn => NoTalk::SignIn,
            NoDesk::NoHq => NoTalk::NoHq,
            NoDesk::TooOld => NoTalk::OldHq,
        };
        let (upstream, token) = desktop.talk_hub().await.map_err(refused)?;
        let begun = HubDesk::begin(upstream, token.clone()).await;
        if matches!(begun, Err(NoDesk::SignIn)) {
            desktop.hub_session().forget(&token);
        }
        let (hq, known) = begun.map_err(refused)?;
        let (hq, model) = (Arc::new(hq), Arc::new(model));
        let (orders, commands) = unbounded_channel();
        let start = Start {
            parts: self.parts_dir(),
            ears: choices.ears,
            voice: choices.voice,
            speed: SPEED,
            listening: choices.listening,
            timing: choices.timing,
        };
        let gone = voice::open(&program, start, commands, say).map_err(|e| {
            tracing::warn!("a talk did not begin: {e:#}");
            NoTalk::Voice
        })?;
        let (warm, knows) = (model.clone(), known.clone());
        tokio::spawn(async move {
            if let Err(e) = warm.warm(&knows).await {
                tracing::debug!("the model of a talk was not loaded early: {e:#}");
            }
        });
        let (show, mut shown) = unbounded_channel();
        let me = self.clone();
        tokio::spawn(async move {
            while let Some(what) = shown.recv().await {
                if let Shown::Waited { waits } = &what {
                    me.waited(*waits);
                }
                // The end is told below, once the microphone is closed too.
                if !matches!(what, Shown::Ended { .. }) {
                    (me.sink)(Push::Talk(what));
                }
            }
        });
        let setup = Setup {
            known,
            timing: choices.timing,
            silent_for: SILENT_FOR,
        };
        self.on.send_replace(true);
        let me = self.clone();
        tokio::spawn(async move {
            let how = session::run(setup, model, hq.clone(), inputs, orders, show).await;
            let _ = gone.await;
            {
                let mut now = me.now.lock().unwrap();
                now.going = None;
                now.last = (how == session::Ended::Saved).then_some(hq);
            }
            me.on.send_replace(false);
            (me.sink)(Push::Talk(Shown::Ended { how }));
        });
        Ok(())
    }

    /// What the person did in the window. False when no talk is going on.
    pub fn act(&self, act: Act) -> bool {
        let now = self.now.lock().unwrap();
        now.going
            .as_ref()
            .is_some_and(|going| going.send(Input::Act(act)).is_ok())
    }

    /// Has HQ forget the words of the talk that ended last. The card stays in the chat.
    pub async fn forget_last(&self) -> anyhow::Result<()> {
        let last = self.now.lock().unwrap().last.clone();
        let Some(last) = last else {
            anyhow::bail!("there is no talk to forget");
        };
        last.forget().await?;
        self.now.lock().unwrap().last = None;
        Ok(())
    }

    /// Ends a talk that is going on and waits, not for long, until HQ has it. For quitting.
    pub async fn finish(&self) {
        if !self.act(Act::End) {
            return;
        }
        let mut on = self.on.subscribe();
        let _ = tokio::time::timeout(SAVE_ON_QUIT, on.wait_for(|on| !on)).await;
    }

    /// Keeps the numbers of one answer, never its words.
    fn waited(&self, waits: Waits) {
        let mut all = self.waits.lock().unwrap();
        all.push(waits);
        let extra = all.len().saturating_sub(WAITS_KEPT);
        all.drain(..extra);
        if let Err(e) = write(&self.dir.join("waits.json"), &*all) {
            tracing::debug!("the waits of a talk were not kept: {e}");
        }
    }
}

fn usual(waits: &[Waits]) -> Option<Usual> {
    let skip = waits.len().saturating_sub(WAITS_TOLD);
    let mut totals: Vec<u64> = waits[skip..].iter().map(Waits::total).collect();
    totals.sort_unstable();
    // The smallest number that this share of the answers were within.
    let at = |share: usize| {
        totals
            .get((totals.len() * share).div_ceil(100).max(1) - 1)
            .copied()
    };
    Some(Usual {
        answers: totals.len(),
        half_within: at(50)?,
        most_within: at(90)?,
    })
}

#[cfg(test)]
mod tests;
