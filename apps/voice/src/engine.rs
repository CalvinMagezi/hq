//! The one loop that hears, decides whose turn it is, and speaks.

use crate::ears::{Silero, Streaming};
use crate::playing::Note;
use crate::sound::{In, Shared, lock};
use crate::turn_check::SmartTurn;
use crate::voice::{Supertonic, Voice};
use anyhow::{Context, Result};
use hq_talk::timing::{FRAME, RATE};
use hq_talk::turns::{Turned, Turns};
use hq_talk::wire::{Command, Event, Listening, OWN_REPLIES_FROM, Start, Trouble, Waits};
use sherpa_onnx::LinearResampler;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};

pub const TURN_CHECK: &str = "smart-turn-v3.2-cpu.onnx";
/// On an open speaker the microphone hears the end of HQ's last word a moment after it was played.
const ECHO: Duration = Duration::from_millis(200);
/// A microphone that gives not one sound for this long is not allowed to listen.
const SILENT_FOR: Duration = Duration::from_secs(4);
/// Frames between two `level` events: about ten a second.
const FRAMES_A_LEVEL: u32 = 3;

/// A line for the voice, or the end of a reply.
enum Line {
    Say {
        reply: u64,
        text: String,
        epoch: u64,
    },
    End {
        reply: u64,
        epoch: u64,
    },
}

/// Where the time of the answer under way has gone so far.
struct Waiting {
    turn: u64,
    ended: Instant,
    known: Instant,
    words: Instant,
    first_part: Option<Instant>,
}

type Parts = Turns<Streaming, Silero, SmartTurn>;

pub struct Engine {
    turns: Parts,
    lines: Sender<Line>,
    playing: Shared,
    /// Goes up whenever everything still to be said is dropped, so a line being made knows.
    epoch: Arc<AtomicU64>,
    began: Instant,
    waiting: Option<Waiting>,
    /// The reply being made or heard.
    reply: Option<u64>,
    sounding: bool,
    refused: Option<u64>,
    listening: Listening,
    worn: bool,
    muted: bool,
    deaf_until: Option<Instant>,
    to_16k: Option<LinearResampler>,
    rest: Vec<f32>,
    loudest: f32,
    since_level: (u32, f32),
    heard_any: bool,
}

fn millis(from: Instant, to: Instant) -> u64 {
    to.saturating_duration_since(from).as_millis() as u64
}

impl Engine {
    /// Opens every part. `out_rate` is what the speaker takes, `mic_rate` what the microphone gives.
    pub fn open(
        start: &Start,
        mic_rate: u32,
        out_rate: u32,
        playing: Shared,
        events: Sender<In>,
    ) -> Result<Self> {
        let check = SmartTurn::open(&start.parts.join(TURN_CHECK))?;
        let speech = Silero::open(&start.parts, &start.timing)?;
        // The two large ones open side by side.
        let voice = std::thread::spawn({
            let (parts, voice, speed) = (start.parts.clone(), start.voice, start.speed);
            move || Supertonic::open(&parts, voice, speed)
        });
        let ears = Streaming::open(&start.parts, start.ears)?;
        let voice = voice
            .join()
            .map_err(|_| anyhow::anyhow!("the voice stopped while opening"))??;
        let epoch = Arc::new(AtomicU64::new(0));
        let (lines, todo) = channel();
        std::thread::Builder::new().name("voice".into()).spawn({
            let (playing, epoch) = (playing.clone(), epoch.clone());
            move || speak(voice, out_rate, &todo, &playing, &epoch, &events)
        })?;
        let to_16k = (mic_rate as usize != RATE)
            .then(|| {
                LinearResampler::create(mic_rate as i32, RATE as i32)
                    .context("the microphone's rate cannot be used")
            })
            .transpose()?;
        Ok(Self {
            turns: Turns::new(ears, speech, check, start.timing),
            lines,
            playing,
            epoch,
            began: Instant::now(),
            waiting: None,
            reply: None,
            sounding: false,
            refused: None,
            listening: start.listening,
            worn: false,
            muted: false,
            deaf_until: None,
            to_16k,
            rest: Vec::new(),
            loudest: 0.0,
            since_level: (0, 0.0),
            heard_any: false,
        })
    }

    /// Whether the person can talk over HQ.
    pub fn earbuds(&self) -> bool {
        match self.listening {
            Listening::Auto => self.worn,
            Listening::Earbuds => true,
            Listening::Speaker => false,
        }
    }

    pub fn worn(&mut self, worn: bool) {
        self.worn = worn;
        self.turns.hears_itself(!self.earbuds());
    }

    fn hush(&mut self) -> String {
        self.epoch.fetch_add(1, Ordering::Relaxed);
        self.reply = None;
        self.sounding = false;
        self.waiting = None;
        lock(&self.playing).clear()
    }

    pub fn command(&mut self, command: Command, tell: &mut dyn FnMut(Event)) {
        let epoch = self.epoch.load(Ordering::Relaxed);
        match command {
            Command::Say { reply, text } => {
                if !self.may_say(reply, tell) {
                    return;
                }
                if let Some(w) = self.waiting.as_mut().filter(|w| w.turn == reply) {
                    w.first_part.get_or_insert_with(Instant::now);
                }
                let _ = self.lines.send(Line::Say { reply, text, epoch });
            }
            Command::Said { reply } if self.reply == Some(reply) || self.answers(reply) => {
                let _ = self.lines.send(Line::End { reply, epoch });
            }
            Command::Said { .. } => {}
            Command::Hush => {
                self.hush();
                self.turns.hq_is_done();
                self.wait_out_the_echo();
            }
            Command::Mute { on } => {
                self.muted = on;
                self.turns.forget();
            }
            Command::Listening { how } => {
                self.listening = how;
                self.turns.hears_itself(!self.earbuds());
            }
            Command::Patient { on } => self.turns.patient(on),
            Command::Start(_) | Command::End => {}
        }
    }

    fn answers(&self, reply: u64) -> bool {
        self.waiting.as_ref().is_some_and(|w| w.turn == reply)
    }

    /// Whether a part of `reply` may be said: it is under way, it answers the turn that is waiting,
    /// or HQ brings it up while nobody is speaking.
    fn may_say(&mut self, reply: u64, tell: &mut dyn FnMut(Event)) -> bool {
        if self.reply == Some(reply) {
            return true;
        }
        let own = reply >= OWN_REPLIES_FROM;
        let now = if own {
            self.reply.is_none() && self.turns.is_free() && self.refused != Some(reply)
        } else {
            self.answers(reply)
        };
        if now {
            self.reply = Some(reply);
        } else if own && self.refused.replace(reply) != Some(reply) {
            tell(Event::NotNow { reply });
        }
        now
    }

    pub fn note(&mut self, note: Note, tell: &mut dyn FnMut(Event)) {
        match note {
            Note::First { reply, at } if self.reply == Some(reply) => {
                self.sounding = true;
                self.turns.hq_sounds();
                let waits = self.waiting.take().filter(|w| w.turn == reply).map(|w| {
                    let part = w.first_part.unwrap_or(at);
                    Waits {
                        turn: millis(w.ended, w.known),
                        words: millis(w.known, w.words),
                        think: millis(w.words, part),
                        voice: millis(part, at),
                    }
                });
                tell(Event::Sounding { reply, waits });
            }
            Note::Done { reply } if self.reply == Some(reply) || self.answers(reply) => {
                self.reply = None;
                self.sounding = false;
                self.waiting = None;
                self.turns.hq_is_done();
                self.wait_out_the_echo();
                tell(Event::Spoken { reply });
            }
            // Of a reply that was dropped in the meantime.
            Note::First { .. } | Note::Done { .. } => {}
        }
    }

    fn wait_out_the_echo(&mut self) {
        self.deaf_until = (!self.earbuds()).then(|| Instant::now() + ECHO);
    }

    /// Takes sound from the microphone. `Err` when it can only be a microphone HQ may not use.
    pub fn sound(
        &mut self,
        sound: &[f32],
        ended: Instant,
        tell: &mut dyn FnMut(Event),
    ) -> Result<(), Trouble> {
        self.heard_any |= sound.iter().any(|x| *x != 0.0);
        if !self.heard_any && self.began.elapsed() > SILENT_FOR {
            return Err(Trouble::Silent);
        }
        if self.muted {
            return Ok(());
        }
        let sound = match &self.to_16k {
            Some(r) => r.resample(sound, false),
            None => sound.to_vec(),
        };
        self.rest.extend(sound);
        let mut frames: Vec<Vec<f32>> = Vec::new();
        while self.rest.len() >= FRAME {
            frames.push(self.rest.drain(..FRAME).collect());
        }
        let count = frames.len();
        for (i, frame) in frames.into_iter().enumerate() {
            let later = (count - 1 - i) * FRAME + self.rest.len();
            let at = ended
                .checked_sub(Duration::from_secs_f64(later as f64 / RATE as f64))
                .unwrap_or(ended);
            if self.deaf_until.is_some_and(|until| at < until) {
                continue;
            }
            self.level(&frame, tell);
            self.frame(&frame, at, tell);
        }
        Ok(())
    }

    fn level(&mut self, frame: &[f32], tell: &mut dyn FnMut(Event)) {
        let loud = (frame.iter().map(|x| x * x).sum::<f32>() / frame.len() as f32).sqrt();
        self.loudest = self.loudest.max(loud);
        self.since_level.0 += 1;
        self.since_level.1 = self.since_level.1.max(loud);
        if self.since_level.0 >= FRAMES_A_LEVEL {
            // From a whisper (-55 dB) to a raised voice (-15 dB).
            let db = 20.0 * self.since_level.1.max(1e-6).log10();
            let value = ((db + 55.0) / 40.0 * 100.0).clamp(0.0, 100.0) as u8;
            self.since_level = (0, 0.0);
            tell(Event::Level { value });
        }
    }

    fn frame(&mut self, frame: &[f32], at: Instant, tell: &mut dyn FnMut(Event)) {
        let known = Instant::now();
        for turned in self.turns.frame(frame, millis(self.began, at)) {
            match turned {
                Turned::Partial(text) => tell(Event::Partial { text }),
                Turned::Heard {
                    turn,
                    text,
                    ended_ms,
                } => {
                    self.hush();
                    self.waiting = Some(Waiting {
                        turn,
                        ended: self.began + Duration::from_millis(ended_ms),
                        known,
                        words: Instant::now(),
                        first_part: None,
                    });
                    tell(Event::Heard { turn, text });
                }
                Turned::Resumed { turn } => {
                    self.hush();
                    tell(Event::Resumed { turn });
                }
                Turned::Hold => lock(&self.playing).hold(true),
                Turned::Release => lock(&self.playing).hold(false),
                Turned::CutIn => {
                    if let Some(reply) = self.reply {
                        let heard = self.hush();
                        tell(Event::CutIn { reply, heard });
                    }
                }
            }
        }
        // Somebody began to speak while HQ was about to bring something up: it waits.
        if let Some(reply) = self.reply
            && reply >= OWN_REPLIES_FROM
            && !self.sounding
            && !self.turns.is_free()
        {
            self.hush();
            self.refused = Some(reply);
            tell(Event::NotNow { reply });
        }
    }
}

/// Makes the sound of each line in turn and puts it where the speaker takes it from.
fn speak(
    mut voice: impl Voice,
    out_rate: u32,
    todo: &std::sync::mpsc::Receiver<Line>,
    playing: &Shared,
    epoch: &Arc<AtomicU64>,
    events: &Sender<In>,
) {
    let resample = (voice.rate() != out_rate)
        .then(|| LinearResampler::create(voice.rate() as i32, out_rate as i32))
        .flatten();
    let current = |e: u64| epoch.load(Ordering::Relaxed) == e;
    while let Ok(line) = todo.recv() {
        match line {
            Line::Say {
                reply,
                text,
                epoch: mine,
            } if current(mine) => match voice.say(&hq_talk::words::spoken(&text), epoch, mine) {
                Ok(sound) => {
                    let sound = match &resample {
                        Some(r) => {
                            let out = r.resample(&sound, true);
                            r.reset();
                            out
                        }
                        None => sound,
                    };
                    let mut playing = lock(playing);
                    // Checked again under the lock: it may have been hushed while it was made.
                    if current(mine) && !sound.is_empty() {
                        playing.add(reply, text, sound);
                    }
                }
                Err(e) if current(mine) => {
                    let _ = events.send(In::Lost(Trouble::Voice, format!("{e:#}")));
                }
                Err(_) => {}
            },
            Line::End { reply, epoch: mine } => {
                let mut playing = lock(playing);
                if current(mine) {
                    playing.end(reply);
                }
            }
            Line::Say { .. } => {}
        }
    }
}
