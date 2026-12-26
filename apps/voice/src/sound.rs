//! The microphone and the speaker of this computer.

use crate::playing::{Note, Playing};
use anyhow::{Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{DeviceDescription, DeviceType, ErrorKind, SampleFormat, Stream, StreamConfig};
use hq_talk::wire::Trouble;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// What reaches the one loop that listens.
pub enum In {
    /// One channel of sound at the microphone's own rate, whose last sample was caught at the time.
    Sound(Vec<f32>, Instant),
    Note(Note),
    /// The computer moved to another microphone or speaker by itself.
    Moved,
    Lost(Trouble, String),
    Line(String),
    /// Nobody is there to talk to any more.
    Closed,
}

pub struct Named {
    pub name: String,
    pub rate: u32,
}

/// Streams stop when dropped.
pub struct Devices {
    _streams: Vec<Stream>,
}

pub type Shared = Arc<Mutex<Playing>>;

pub fn lock(playing: &Shared) -> MutexGuard<'_, Playing> {
    playing.lock().unwrap_or_else(|e| e.into_inner())
}

pub enum Fault {
    Microphone(anyhow::Error),
    Speaker(anyhow::Error),
}

/// Opens both on what the computer uses now. cpal follows it when that changes.
pub fn open(to: &Sender<In>, playing: &Shared) -> Result<(Devices, Named, Named), Fault> {
    let (mic, heard) = microphone(to.clone()).map_err(Fault::Microphone)?;
    let (speaker, plays) = speaker(to.clone(), playing.clone()).map_err(Fault::Speaker)?;
    Ok((
        Devices {
            _streams: vec![mic, speaker],
        },
        heard,
        plays,
    ))
}

fn label(described: Result<DeviceDescription, cpal::Error>) -> String {
    described.map_or_else(|_| "unknown".into(), |d| d.name().to_string())
}

/// The names of the microphone and the speaker in use, and whether the speaker is worn.
pub fn names() -> (String, String, bool) {
    let host = cpal::default_host();
    let mic = host
        .default_input_device()
        .map_or_else(String::new, |d| label(d.description()));
    let Some(out) = host.default_output_device() else {
        return (mic, String::new(), false);
    };
    let kind = out
        .description()
        .map_or(DeviceType::Unknown, |d| d.device_type());
    let name = label(out.description());
    let worn = matches!(
        kind,
        DeviceType::Headphones | DeviceType::Headset | DeviceType::Earpiece
    ) || sounds_worn(&name);
    (mic, name, worn)
}

/// macOS does not say what kind of thing a speaker is, only its name. When in doubt it is an open
/// speaker: then HQ cannot be cut into by voice, which is better than HQ answering itself.
pub fn sounds_worn(name: &str) -> bool {
    let name = name.to_lowercase();
    [
        "airpods",
        "headphone",
        "headset",
        "earphone",
        "earbud",
        "buds",
        "beats",
    ]
    .iter()
    .any(|w| name.contains(w))
}

fn trouble(to: &Sender<In>, which: Trouble, e: &cpal::Error) {
    let _ = match e.kind() {
        ErrorKind::DeviceChanged => to.send(In::Moved),
        // A late buffer or a refused priority is a crackle at worst.
        ErrorKind::Xrun | ErrorKind::RealtimeDenied => Ok(()),
        _ => to.send(In::Lost(which, e.to_string())),
    };
}

fn microphone(to: Sender<In>) -> Result<(Stream, Named)> {
    let device = cpal::default_host()
        .default_input_device()
        .ok_or_else(|| anyhow!("there is no microphone"))?;
    let config = device.default_input_config()?;
    let format = config.sample_format();
    let config: StreamConfig = config.into();
    let channels = usize::from(config.channels).max(1);
    let errors = to.clone();
    let on_error = move |e: cpal::Error| trouble(&errors, Trouble::NoMicrophone, &e);
    let take = move |sound: Vec<f32>, info: &cpal::InputCallbackInfo, rate: u32| {
        let t = info.timestamp();
        let ago = t.callback.duration_since(t.capture);
        let long = Duration::from_secs_f64(sound.len() as f64 / f64::from(rate));
        let ended = Instant::now()
            .checked_sub(ago.min(Duration::from_secs(1)))
            .map_or_else(Instant::now, |t| t + long)
            .min(Instant::now());
        let _ = to.send(In::Sound(sound, ended));
    };
    let rate = config.sample_rate;
    let mono = move |frame: &[f32]| frame.iter().sum::<f32>() / channels as f32;
    let stream = match format {
        SampleFormat::F32 => device.build_input_stream(
            config,
            move |data: &[f32], info: &_| {
                take(data.chunks(channels).map(&mono).collect(), info, rate);
            },
            on_error,
            None,
        )?,
        SampleFormat::I16 => device.build_input_stream(
            config,
            move |data: &[i16], info: &_| {
                let data: Vec<f32> = data.iter().map(|x| f32::from(*x) / 32_768.0).collect();
                take(data.chunks(channels).map(&mono).collect(), info, rate);
            },
            on_error,
            None,
        )?,
        other => {
            return Err(anyhow!(
                "the microphone gives {other}, which HQ cannot read"
            ));
        }
    };
    stream.play()?;
    let name = label(device.description());
    Ok((stream, Named { name, rate }))
}

fn speaker(to: Sender<In>, playing: Shared) -> Result<(Stream, Named)> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| anyhow!("there is no speaker"))?;
    let config = device.default_output_config()?;
    let format = config.sample_format();
    let config: StreamConfig = config.into();
    let channels = usize::from(config.channels).max(1);
    let rate = config.sample_rate;
    let errors = to.clone();
    let on_error = move |e: cpal::Error| trouble(&errors, Trouble::NoSpeaker, &e);
    let mut one = Vec::new();
    let mut fill = move |frames: usize, info: &cpal::OutputCallbackInfo| {
        let t = info.timestamp();
        let ahead = t.playback.duration_since(t.callback);
        one.resize(frames, 0.0_f32);
        let leaves = Instant::now() + ahead.min(Duration::from_secs(1));
        lock(&playing).fill(&mut one, leaves, rate, |n| {
            let _ = to.send(In::Note(n));
        });
        std::mem::take(&mut one)
    };
    let stream = match format {
        SampleFormat::F32 => device.build_output_stream(
            config,
            move |data: &mut [f32], info: &_| {
                let one = fill(data.len() / channels, info);
                for (frame, x) in data.chunks_mut(channels).zip(one) {
                    frame.fill(x);
                }
            },
            on_error,
            None,
        )?,
        SampleFormat::I16 => device.build_output_stream(
            config,
            move |data: &mut [i16], info: &_| {
                let one = fill(data.len() / channels, info);
                for (frame, x) in data.chunks_mut(channels).zip(one) {
                    frame.fill((x.clamp(-1.0, 1.0) * 32_767.0) as i16);
                }
            },
            on_error,
            None,
        )?,
        other => return Err(anyhow!("the speaker takes {other}, which HQ cannot give")),
    };
    stream.play()?;
    let name = label(device.description());
    Ok((stream, Named { name, rate }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_name_that_says_so_is_worn() {
        for worn in [
            "Somebody's AirPods Pro",
            "External Headphones",
            "Galaxy Buds2",
        ] {
            assert!(sounds_worn(worn), "{worn}");
        }
        for open in ["MacBook Pro Speakers", "LG HDR 4K", "USB Audio Device", ""] {
            assert!(!sounds_worn(open), "{open}");
        }
    }
}
