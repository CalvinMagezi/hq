//! Hears and speaks for a live talk with HQ (`docs/LIVE_TALK.md`).
//!
//! The Mac app starts it when a talk starts and ends it when the talk does. It reads commands from
//! its standard input and writes events to its standard output, one JSON object a line
//! (`hq_talk::wire`). It opens no network connection and writes no file: sound comes in from the
//! microphone, words go out on the pipe, and nothing is kept.

mod ears;
mod engine;
mod playing;
mod pretend;
mod sound;
mod turn_check;
mod voice;

use engine::Engine;
use hq_talk::wire::{Command, Event, Start, Trouble};
use sound::{Fault, In};
use std::io::{BufRead, Write};
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, Sender, channel};

fn tell(event: &Event) {
    let Ok(line) = serde_json::to_string(event) else {
        return;
    };
    let mut out = std::io::stdout().lock();
    if writeln!(out, "{line}").and_then(|()| out.flush()).is_err() {
        // Nobody reads any more: the app is gone, and the microphone must not stay open.
        std::process::exit(0);
    }
}

fn failed(why: Trouble, detail: impl std::fmt::Display) -> ExitCode {
    tell(&Event::Failed {
        why,
        detail: detail.to_string(),
    });
    ExitCode::FAILURE
}

fn read_lines(to: Sender<In>) {
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if to.send(In::Line(line)).is_err() {
                return;
            }
        }
        let _ = to.send(In::Closed);
    });
}

/// The first line, which says what to open.
fn first(lines: &Receiver<In>) -> Option<Start> {
    loop {
        match lines.recv().ok()? {
            In::Line(line) => match serde_json::from_str(&line) {
                Ok(Command::Start(start)) => return Some(start),
                Ok(Command::End) => return None,
                _ => {}
            },
            In::Closed => return None,
            _ => {}
        }
    }
}

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("hq-voice {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let (to, inbox) = channel();
    read_lines(to.clone());
    let Some(start) = first(&inbox) else {
        return ExitCode::SUCCESS;
    };
    let playing = sound::Shared::default();
    let pretend = std::env::var_os(pretend::SWITCH).is_some_and(|v| v == "1");
    let mut unheard = None;
    let (_devices, heard, plays) = if pretend {
        let (mic, heard, plays) = pretend::Pretend::open(to.clone(), playing.clone());
        unheard = Some(mic);
        (None, heard, plays)
    } else {
        match sound::open(&to, &playing) {
            Ok((devices, heard, plays)) => (Some(devices), heard, plays),
            Err(Fault::Microphone(e)) => return failed(Trouble::NoMicrophone, format!("{e:#}")),
            Err(Fault::Speaker(e)) => return failed(Trouble::NoSpeaker, format!("{e:#}")),
        }
    };
    let mut engine = match Engine::open(&start, heard.rate, plays.rate, playing, to) {
        Ok(engine) => engine,
        Err(e) => return failed(Trouble::Parts, format!("{e:#}")),
    };
    let worn = !pretend && sound::names().2;
    engine.worn(worn);
    // What was said while the parts opened is old; the talk starts now.
    let mut waiting: Vec<In> = Vec::new();
    while let Ok(item) = inbox.try_recv() {
        if !matches!(item, In::Sound(..)) {
            waiting.push(item);
        }
    }
    tell(&Event::Ready {
        microphone: heard.name,
        speaker: plays.name,
        earbuds: engine.earbuds(),
    });
    for item in waiting.into_iter().chain(inbox.iter()) {
        let mut out = |e: Event| tell(&e);
        match item {
            In::Sound(sound, ended) => {
                if let Err(why) = engine.sound(&sound, ended, &mut out) {
                    return failed(why, "the microphone gives only silence");
                }
            }
            In::Note(note) => engine.note(note, &mut out),
            In::Moved => {
                let (microphone, speaker, worn) = sound::names();
                engine.worn(worn);
                tell(&Event::Devices {
                    microphone,
                    speaker,
                    earbuds: engine.earbuds(),
                });
            }
            In::Lost(why, detail) => return failed(why, detail),
            In::Closed => return ExitCode::SUCCESS,
            In::Line(line) => match serde_json::from_str(&line) {
                Ok(Command::End) => return ExitCode::SUCCESS,
                Ok(command) => engine.command(command, &mut out),
                Err(e) => match unheard.as_ref().map(|m| m.line(&line)) {
                    Some(Ok(true)) => {}
                    Some(Err(e)) => eprintln!("hq-voice: {e:#}"),
                    _ => eprintln!("hq-voice: a line it does not know: {e}"),
                },
            },
        }
    }
    ExitCode::SUCCESS
}
