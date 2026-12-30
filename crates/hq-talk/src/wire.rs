//! What the program that hears and speaks (`apps/voice`) and the one that thinks say to each other:
//! one JSON object per line, commands in on its standard input, events out on its standard output.
//! It has no other way to reach anything, so sound cannot leave through it.

use crate::timing::Timing;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Replies to a turn carry the turn's number. What HQ brings up by itself is numbered from here.
pub const OWN_REPLIES_FROM: u64 = 1 << 32;

/// What makes the sound HQ hears into words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EarsKind {
    /// The careful one, for a computer.
    #[default]
    Nemotron,
    /// The small one, for a phone or a computer short of memory.
    Kroko,
}

/// Whether HQ would hear itself through the speaker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Listening {
    /// Decide from the name of what is playing.
    #[default]
    Auto,
    /// Earbuds or headphones: the person can cut in while HQ talks.
    Earbuds,
    /// An open speaker: the microphone is ignored while HQ talks.
    Speaker,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Start {
    /// The folder with the downloaded parts (`parts.rs` of the desktop app).
    pub parts: PathBuf,
    #[serde(default)]
    pub ears: EarsKind,
    /// The speaker of the voice model.
    #[serde(default)]
    pub voice: i32,
    /// 1.0 is the voice's own pace.
    pub speed: f32,
    #[serde(default)]
    pub listening: Listening,
    #[serde(default)]
    pub timing: Timing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Command {
    Start(Start),
    /// Say this part of reply `reply` after the parts before it.
    Say {
        reply: u64,
        text: String,
    },
    /// Reply `reply` has no more parts.
    Said {
        reply: u64,
    },
    /// Say nothing more of any reply, at once.
    Hush,
    Mute {
        on: bool,
    },
    Listening {
        how: Listening,
    },
    /// The person is thinking aloud: give them longer before a pause is the end of a turn.
    Patient {
        on: bool,
    },
    End,
}

/// Where the time of one answer went, in milliseconds. Numbers only, never words.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waits {
    /// From the end of the person's speech to HQ knowing it was the end.
    pub turn: u64,
    /// From there to having the last words.
    pub words: u64,
    /// From there to the first part of the answer.
    pub think: u64,
    /// From there to the first sound.
    pub voice: u64,
}

impl Waits {
    pub fn total(&self) -> u64 {
        self.turn + self.words + self.think + self.voice
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// Listening. Names what it hears with and plays through.
    Ready {
        microphone: String,
        speaker: String,
        earbuds: bool,
    },
    /// Words so far, still being said.
    Partial { text: String },
    /// How loud the person is, 0 to 100, ten times a second while listening.
    Level { value: u8 },
    /// The person has finished: turn `turn` is `text`. Answer with `say` parts of reply `turn`.
    Heard { turn: u64, text: String },
    /// The person went on before anything of the answer to `turn` was heard. Forget it: the next
    /// `heard` has these words too.
    Resumed { turn: u64 },
    /// The first sound of a reply, and how long the person waited for it.
    Sounding {
        reply: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waits: Option<Waits>,
    },
    /// The person cut in. `heard` is what they had heard of the reply.
    CutIn { reply: u64, heard: String },
    /// All of a reply was heard.
    Spoken { reply: u64 },
    /// A reply that could not start, because the person was talking.
    NotNow { reply: u64 },
    /// The microphone or the speaker changed.
    Devices {
        microphone: String,
        speaker: String,
        earbuds: bool,
    },
    /// It cannot go on.
    Failed { why: Trouble, detail: String },
}

/// Why it cannot hear or speak. The app has words for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trouble {
    /// A part is missing or broken.
    Parts,
    NoMicrophone,
    /// The microphone gives only silence, which is what macOS does when it is not allowed.
    Silent,
    NoSpeaker,
    Voice,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_one_plain_line() {
        let say = Command::Say {
            reply: 3,
            text: "Two lines\nin one.".into(),
        };
        let line = serde_json::to_string(&say).unwrap();
        assert_eq!(
            line,
            r#"{"do":"say","reply":3,"text":"Two lines\nin one."}"#
        );
        assert_eq!(serde_json::from_str::<Command>(&line).unwrap(), say);
    }

    #[test]
    fn a_start_needs_only_the_folder_and_the_pace() {
        let start: Command =
            serde_json::from_str(r#"{"do":"start","parts":"/tmp/p","speed":1.05}"#).unwrap();
        let Command::Start(start) = start else {
            panic!("not a start")
        };
        assert_eq!(start.ears, EarsKind::Nemotron);
        assert_eq!(start.timing, Timing::default());
    }

    #[test]
    fn an_event_without_waits_leaves_them_out() {
        let line = serde_json::to_string(&Event::Sounding {
            reply: 1,
            waits: None,
        })
        .unwrap();
        assert_eq!(line, r#"{"event":"sounding","reply":1}"#);
    }
}
