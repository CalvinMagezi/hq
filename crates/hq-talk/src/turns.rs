//! When the person has started, paused, finished or cut in.
//!
//! Fed one frame of sound at a time. A turn is over when they are quiet for a moment and a check
//! that listens to how the sentence ended says so, or when they are quiet for long enough whatever
//! it says. Somebody who goes on before HQ is heard was not finished: their words are joined and
//! the answer on its way is dropped. Somebody who talks over HQ stops it, but only once there are
//! words: a cough holds the sound for a moment and it goes on.

use crate::timing::{FRAME, RATE, Timing};
use crate::words::has_words;
use std::collections::VecDeque;

/// Turns sound into words as it comes.
pub trait Ears {
    /// Takes the next sound and gives the words so far.
    fn hear(&mut self, sound: &[f32]) -> String;
    /// No more sound is coming: the last words too.
    fn finish(&mut self) -> String;
    /// Forgets everything heard, ready for a new turn.
    fn fresh(&mut self);
}

/// Tells speech from everything else.
pub trait SpeechDetector {
    /// Takes one frame. True while somebody is speaking; false once they have been quiet for
    /// [`Timing::pause_ms`].
    fn speech(&mut self, frame: &[f32]) -> bool;
    fn fresh(&mut self);
}

/// Tells a finished sentence from a pause for thought.
pub trait TurnCheck {
    /// `sound` is the latest speech, at most [`Timing::check_window_ms`] of it.
    fn finished(&mut self, sound: &[f32]) -> bool;
}

/// What came of a frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Turned {
    Partial(String),
    /// A turn is over. The person stopped speaking at `ended_ms`.
    Heard {
        turn: u64,
        text: String,
        ended_ms: u64,
    },
    /// They were not finished after all: `turn` is to be forgotten.
    Resumed {
        turn: u64,
    },
    /// Somebody spoke while HQ did: hold its sound until it is clear whether these are words.
    Hold,
    /// They were not words. Go on.
    Release,
    /// The person cut in.
    CutIn,
}

/// What HQ is doing, as the ears need to know it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Hq {
    Quiet,
    /// Turn `0` is over and nothing of its answer has been heard yet.
    Thinking(u64),
    Sounding,
    /// Its sound is held while somebody may be cutting in.
    Held,
}

pub struct Turns<E, S, C> {
    ears: E,
    speech: S,
    check: C,
    timing: Timing,
    /// The latest sound, a little more than the check looks at.
    recent: VecDeque<f32>,
    /// Words of an earlier part of this turn, said before a pause HQ took for its end.
    kept: String,
    /// The words of the last turn, in case the person goes on.
    last: String,
    talking: bool,
    /// Somebody spoke since the last turn ended.
    spoke: bool,
    quiet_from: Option<u64>,
    checked: bool,
    shown: String,
    hq: Hq,
    turn: u64,
    hears_itself: bool,
    patient: bool,
}

/// Sound kept beyond what the check looks at, so a long pause does not push speech out of it.
const RECENT: usize = 12 * RATE;

impl<E: Ears, S: SpeechDetector, C: TurnCheck> Turns<E, S, C> {
    pub fn new(ears: E, speech: S, check: C, timing: Timing) -> Self {
        Self {
            ears,
            speech,
            check,
            timing,
            recent: VecDeque::with_capacity(RECENT + FRAME),
            kept: String::new(),
            last: String::new(),
            talking: false,
            spoke: false,
            quiet_from: None,
            checked: false,
            shown: String::new(),
            hq: Hq::Quiet,
            turn: 0,
            hears_itself: true,
            patient: false,
        }
    }

    /// Whether the microphone hears HQ's own voice (an open speaker). Then nothing is listened to
    /// while HQ talks.
    pub fn hears_itself(&mut self, yes: bool) {
        self.hears_itself = yes;
    }

    /// Gives somebody who thinks aloud longer before a pause is the end of a turn.
    pub fn patient(&mut self, on: bool) {
        self.patient = on;
    }

    /// Whether HQ may start to speak by itself: nobody is speaking, or half way through a turn.
    pub fn is_free(&self) -> bool {
        self.hq == Hq::Quiet && !self.talking && !self.spoke
    }

    /// The first sound of a reply has left the speaker.
    pub fn hq_sounds(&mut self) {
        self.hq = Hq::Sounding;
        self.last.clear();
    }

    /// HQ has said all it had to say, or was told to be quiet.
    pub fn hq_is_done(&mut self) {
        let was_sounding = matches!(self.hq, Hq::Sounding | Hq::Held);
        self.hq = Hq::Quiet;
        if was_sounding {
            // What the microphone caught of HQ's own last words is not the person's turn.
            self.start_over();
            self.speech.fresh();
            self.talking = false;
            self.recent.clear();
        }
    }

    /// Forgets the turn under way, for a microphone that is muted.
    pub fn forget(&mut self) {
        self.start_over();
        self.speech.fresh();
        self.talking = false;
        self.recent.clear();
    }

    fn start_over(&mut self) {
        self.ears.fresh();
        self.kept.clear();
        self.shown.clear();
        self.spoke = false;
        self.quiet_from = None;
        self.checked = false;
    }

    /// Starts hearing again from just before now, so the word that made us notice is whole.
    fn hear_from_lead(&mut self) {
        self.ears.fresh();
        let lead = self.timing.lead_ms as usize * RATE / 1000;
        let skip = self.recent.len().saturating_sub(lead);
        let sound: Vec<f32> = self.recent.iter().skip(skip).copied().collect();
        self.ears.hear(&sound);
    }

    fn joined(&self, words: &str) -> String {
        format!("{} {}", self.kept, words.trim()).trim().to_string()
    }

    /// Takes the next frame, whose last sample was caught at `at_ms`.
    pub fn frame(&mut self, frame: &[f32], at_ms: u64) -> Vec<Turned> {
        let mut out = Vec::new();
        if self.hears_itself && matches!(self.hq, Hq::Sounding | Hq::Held) {
            return out;
        }
        self.recent.extend(frame);
        while self.recent.len() > RECENT {
            self.recent.pop_front();
        }
        let speaking = self.speech.speech(frame);
        // The lead already holds this frame, so it is not heard twice.
        let mut heard_already = false;
        if speaking && !self.talking {
            self.talking = true;
            self.checked = false;
            self.spoke = true;
            self.quiet_from = None;
            match self.hq {
                Hq::Thinking(turn) => {
                    self.kept = std::mem::take(&mut self.last);
                    self.hq = Hq::Quiet;
                    self.hear_from_lead();
                    heard_already = true;
                    out.push(Turned::Resumed { turn });
                }
                Hq::Sounding => {
                    self.hq = Hq::Held;
                    self.hear_from_lead();
                    heard_already = true;
                    out.push(Turned::Hold);
                }
                Hq::Quiet | Hq::Held => {}
            }
        }
        if matches!(self.hq, Hq::Thinking(_) | Hq::Sounding) {
            return out;
        }
        let sound: &[f32] = if heard_already { &[] } else { frame };
        let words = self.ears.hear(sound);
        if self.hq == Hq::Held && has_words(&words) {
            self.hq = Hq::Quiet;
            out.push(Turned::CutIn);
        }
        let so_far = self.joined(&words);
        if self.hq == Hq::Quiet && so_far != self.shown {
            self.shown.clone_from(&so_far);
            out.push(Turned::Partial(so_far));
        }
        if !speaking && self.talking {
            self.talking = false;
            self.quiet_from = Some(at_ms.saturating_sub(self.quiet_for()));
        }
        let Some(quiet_from) = self.quiet_from.filter(|_| !speaking && self.spoke) else {
            return out;
        };
        let (check_at, give_up_at) = if self.patient {
            let t = &self.timing;
            (t.patient_pause_ms, t.patient_give_up_ms)
        } else {
            (0, self.timing.give_up_ms)
        };
        let quiet = at_ms.saturating_sub(quiet_from);
        let finished = quiet >= give_up_at
            || (quiet >= check_at && !std::mem::replace(&mut self.checked, true) && self.is_over());
        if finished {
            self.close(quiet_from, &mut out);
        }
        out
    }

    fn is_over(&mut self) -> bool {
        let window = self.timing.check_window_ms as usize * RATE / 1000;
        let skip = self.recent.len().saturating_sub(window);
        let sound: Vec<f32> = self.recent.iter().skip(skip).copied().collect();
        self.check.finished(&sound)
    }

    fn close(&mut self, ended_ms: u64, out: &mut Vec<Turned>) {
        let last = self.ears.finish();
        let text = self.joined(&last);
        self.start_over();
        if !has_words(&text) {
            // A cough, a door, a car. HQ goes on if it was held for it.
            if self.hq == Hq::Held {
                self.hq = Hq::Sounding;
                out.push(Turned::Release);
            }
            return;
        }
        if self.hq == Hq::Held {
            out.push(Turned::CutIn);
        }
        self.turn += 1;
        self.hq = Hq::Thinking(self.turn);
        self.last.clone_from(&text);
        out.push(Turned::Heard {
            turn: self.turn,
            text,
            ended_ms,
        });
    }

    /// How long the person has really been quiet. The detector notices about a tenth of a second
    /// late, which would make HQ look quicker than it is.
    fn quiet_for(&self) -> u64 {
        const STEP: usize = RATE / 100;
        const LOOK_BACK: usize = 60;
        let sound: Vec<f32> = self.recent.iter().copied().collect();
        let loud: Vec<f32> = sound
            .rchunks_exact(STEP)
            .take(300)
            .map(|c| (c.iter().map(|x| x * x).sum::<f32>() / STEP as f32).sqrt())
            .collect();
        let mut sorted = loud.clone();
        sorted.sort_by(f32::total_cmp);
        let at = |share: f32| {
            sorted
                .get((sorted.len().saturating_sub(1) as f32 * share) as usize)
                .copied()
                .unwrap_or_default()
        };
        let line = (3.0 * at(0.1)).max(0.06 * at(0.95));
        let quiet = loud
            .iter()
            .take(LOOK_BACK)
            .position(|l| *l > line)
            .unwrap_or(LOOK_BACK);
        (quiet as u64 * 10).max(self.timing.pause_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    // In these tests the loudness of a frame says what it is: 0 is quiet, 0.2 a noise, and 0.5 and
    // up is the word numbered (loudness * 100 - 50) of WORDS.
    const WORDS: [&str; 6] = ["which", "pump", "is", "cheaper", "over", "time"];
    const NOISE: f32 = 0.2;
    const MS_A_FRAME: u64 = (FRAME * 1000 / RATE) as u64;

    #[derive(Default)]
    struct Script {
        words: Vec<&'static str>,
        last: f32,
    }
    impl Ears for Script {
        fn hear(&mut self, sound: &[f32]) -> String {
            for frame in sound.chunks(FRAME) {
                let level = frame[0];
                if level >= 0.5 && level != self.last {
                    self.words
                        .push(WORDS[(level * 100.0).round() as usize - 50]);
                }
                self.last = level;
            }
            self.words.join(" ")
        }
        fn finish(&mut self) -> String {
            self.words.join(" ")
        }
        fn fresh(&mut self) {
            *self = Self::default();
        }
    }

    /// Speech ends after 200 ms of quiet, as the real one does.
    #[derive(Default)]
    struct Loud {
        on: bool,
        quiet: u64,
    }
    impl SpeechDetector for Loud {
        fn speech(&mut self, frame: &[f32]) -> bool {
            if frame[0] > 0.0 {
                self.on = true;
                self.quiet = 0;
            } else {
                self.quiet += MS_A_FRAME;
                if self.quiet >= 200 {
                    self.on = false;
                }
            }
            self.on
        }
        fn fresh(&mut self) {
            *self = Self::default();
        }
    }

    struct Says(Rc<RefCell<bool>>);
    impl TurnCheck for Says {
        fn finished(&mut self, _: &[f32]) -> bool {
            *self.0.borrow()
        }
    }

    struct Room {
        turns: Turns<Script, Loud, Says>,
        finished: Rc<RefCell<bool>>,
        at: u64,
    }

    impl Room {
        fn new() -> Self {
            let finished = Rc::new(RefCell::new(true));
            let mut turns = Turns::new(
                Script::default(),
                Loud::default(),
                Says(finished.clone()),
                Timing::default(),
            );
            turns.hears_itself(false);
            Self {
                turns,
                finished,
                at: 0,
            }
        }
        fn sound(&mut self, level: f32, ms: u64) -> Vec<Turned> {
            let mut out = Vec::new();
            for _ in 0..ms.div_ceil(MS_A_FRAME) {
                self.at += MS_A_FRAME;
                out.extend(self.turns.frame(&[level; FRAME], self.at));
            }
            out
        }
        fn say(&mut self, words: std::ops::Range<usize>) -> Vec<Turned> {
            words
                .flat_map(|w| self.sound(0.5 + w as f32 / 100.0, 200))
                .collect()
        }
        fn quiet(&mut self, ms: u64) -> Vec<Turned> {
            self.sound(0.0, ms)
        }
    }

    fn heard(events: &[Turned]) -> Vec<&str> {
        events
            .iter()
            .filter_map(|e| match e {
                Turned::Heard { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_finished_sentence_is_a_turn_after_a_short_quiet() {
        let mut room = Room::new();
        room.quiet(500);
        let spoken = room.say(0..4);
        assert!(heard(&spoken).is_empty());
        assert!(spoken.contains(&Turned::Partial("which pump".into())));
        let ended = room.at;
        let after = room.quiet(320);
        assert_eq!(heard(&after), ["which pump is cheaper"]);
        let Some(Turned::Heard { ended_ms, .. }) = after.last() else {
            panic!("{after:?}")
        };
        assert!(ended_ms.abs_diff(ended) <= 40, "{ended_ms} is not {ended}");
        assert!(heard(&room.quiet(3_000)).is_empty(), "one turn, once");
    }

    #[test]
    fn somebody_who_thinks_aloud_gets_longer_after_every_sentence() {
        let mut room = Room::new();
        room.turns.patient(true);
        room.say(0..2);
        assert!(heard(&room.quiet(800)).is_empty(), "it may not be all");
        room.say(2..4);
        assert_eq!(heard(&room.quiet(1_000)), ["which pump is cheaper"]);
        room.turns.hq_is_done();
        *room.finished.borrow_mut() = false;
        room.say(0..2);
        assert!(heard(&room.quiet(2_500)).is_empty());
        assert_eq!(heard(&room.quiet(700)), ["which pump"]);
    }

    #[test]
    fn a_pause_for_thought_waits_and_the_words_after_it_belong_to_the_turn() {
        let mut room = Room::new();
        *room.finished.borrow_mut() = false;
        room.say(0..2);
        assert!(heard(&room.quiet(600)).is_empty());
        room.say(2..4);
        assert!(heard(&room.quiet(900)).is_empty());
        assert_eq!(heard(&room.quiet(600)), ["which pump is cheaper"]);
    }

    #[test]
    fn going_on_before_hq_is_heard_joins_the_words_and_drops_the_answer() {
        let mut room = Room::new();
        room.say(0..4);
        assert_eq!(heard(&room.quiet(400)), ["which pump is cheaper"]);
        let more = room.say(4..6);
        assert_eq!(more[0], Turned::Resumed { turn: 1 });
        let end = room.quiet(400);
        assert_eq!(heard(&end), ["which pump is cheaper over time"]);
        assert!(matches!(end.last(), Some(Turned::Heard { turn: 2, .. })));
    }

    #[test]
    fn a_noise_while_hq_thinks_asks_the_same_words_again() {
        let mut room = Room::new();
        room.say(0..4);
        room.quiet(400);
        assert_eq!(room.sound(NOISE, 100)[0], Turned::Resumed { turn: 1 });
        assert_eq!(heard(&room.quiet(400)), ["which pump is cheaper"]);
    }

    #[test]
    fn with_earbuds_words_stop_hq_and_are_the_next_turn() {
        let mut room = Room::new();
        room.say(0..2);
        room.quiet(400);
        room.turns.hq_sounds();
        room.quiet(500);
        let over = room.say(2..4);
        assert_eq!(over[0], Turned::Hold);
        assert!(over.contains(&Turned::CutIn), "{over:?}");
        assert_eq!(heard(&room.quiet(400)), ["is cheaper"]);
    }

    #[test]
    fn with_earbuds_a_cough_only_holds_hq_for_a_moment() {
        let mut room = Room::new();
        room.say(0..2);
        room.quiet(400);
        room.turns.hq_sounds();
        let cough = room.sound(NOISE, 150);
        assert_eq!(cough, [Turned::Hold]);
        assert_eq!(room.quiet(400), [Turned::Release]);
        // And it can still be cut into afterwards.
        assert!(room.say(4..5).contains(&Turned::CutIn));
    }

    #[test]
    fn on_an_open_speaker_hq_does_not_hear_itself() {
        let mut room = Room::new();
        room.turns.hears_itself(true);
        room.say(0..2);
        room.quiet(400);
        room.turns.hq_sounds();
        assert!(room.say(2..4).is_empty());
        room.turns.hq_is_done();
        assert!(heard(&room.quiet(2_000)).is_empty());
        room.say(4..6);
        assert_eq!(heard(&room.quiet(400)), ["over time"]);
    }

    #[test]
    fn a_noise_alone_is_no_turn() {
        let mut room = Room::new();
        room.sound(NOISE, 200);
        assert!(room.quiet(3_000).is_empty());
        assert!(room.turns.is_free());
    }

    #[test]
    fn hq_may_not_start_while_the_person_is_half_way() {
        let mut room = Room::new();
        *room.finished.borrow_mut() = false;
        assert!(room.turns.is_free());
        room.say(0..2);
        assert!(!room.turns.is_free());
        room.quiet(500);
        assert!(!room.turns.is_free(), "a pause is not the end");
        room.quiet(1_000);
        assert!(!room.turns.is_free(), "an answer is on its way");
        room.turns.hq_is_done();
        assert!(room.turns.is_free());
    }

    #[test]
    fn muting_forgets_what_was_half_said() {
        let mut room = Room::new();
        room.say(0..3);
        room.turns.forget();
        assert!(heard(&room.quiet(2_000)).is_empty());
    }
}
