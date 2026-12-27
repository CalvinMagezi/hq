//! A microphone and a speaker that are not there, for trying the whole program on a computer with
//! neither. `HQ_VOICE_PRETEND=1` turns them on; then the line `{"do":"hear","wav":"..."}` plays a
//! file into the microphone at the pace it was spoken.

use crate::sound::{In, Named, Shared, lock};
use anyhow::{Context, Result};
use hq_talk::timing::{FRAME, RATE};
use std::collections::VecDeque;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

pub const SWITCH: &str = "HQ_VOICE_PRETEND";
const OUT_RATE: u32 = 48_000;

#[derive(serde::Deserialize)]
struct Hear {
    #[serde(rename = "do")]
    what: String,
    wav: String,
}

pub struct Pretend(Sender<Vec<f32>>);

impl Pretend {
    pub fn open(to: Sender<In>, playing: Shared) -> (Self, Named, Named) {
        let (put, files) = channel();
        let notes = to.clone();
        std::thread::spawn(move || microphone(&to, &files));
        std::thread::spawn(move || speaker(&notes, &playing));
        let named = |rate| Named {
            name: "pretend".into(),
            rate,
        };
        (Self(put), named(RATE as u32), named(OUT_RATE))
    }

    /// Takes the line if it is one for the pretend microphone.
    pub fn line(&self, line: &str) -> Result<bool> {
        let Ok(hear) = serde_json::from_str::<Hear>(line) else {
            return Ok(false);
        };
        if hear.what != "hear" {
            return Ok(false);
        }
        let wave = sherpa_onnx::Wave::read(&hear.wav).context("could not read that file")?;
        let sound = if wave.sample_rate() as usize == RATE {
            wave.samples().to_vec()
        } else {
            sherpa_onnx::LinearResampler::create(wave.sample_rate(), RATE as i32)
                .context("that file's rate cannot be used")?
                .resample(wave.samples(), true)
        };
        let _ = self.0.send(sound);
        Ok(true)
    }
}

fn microphone(to: &Sender<In>, files: &Receiver<Vec<f32>>) {
    let mut sound: VecDeque<f32> = VecDeque::new();
    let mut due = Instant::now();
    let mut noise = 1_u32;
    loop {
        match files.try_recv() {
            Ok(more) => sound.extend(more),
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => return,
        }
        let frame: Vec<f32> = (0..FRAME)
            .map(|_| {
                // A real room is never quite silent.
                noise = noise.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let hiss = (noise >> 16) as f32 / 65_536.0 - 0.5;
                sound.pop_front().unwrap_or(0.0) + hiss * 0.001
            })
            .collect();
        due += Duration::from_secs_f64(FRAME as f64 / RATE as f64);
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        if to.send(In::Sound(frame, Instant::now())).is_err() {
            return;
        }
    }
}

fn speaker(to: &Sender<In>, playing: &Shared) {
    const STEP: Duration = Duration::from_millis(10);
    let mut out = vec![0.0; OUT_RATE as usize / 100];
    let mut due = Instant::now();
    loop {
        let mut gone = false;
        lock(playing).fill(&mut out, Instant::now(), OUT_RATE, |n| {
            gone |= to.send(In::Note(n)).is_err();
        });
        if gone {
            return;
        }
        due += STEP;
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
    }
}
