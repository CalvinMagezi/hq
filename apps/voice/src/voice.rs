//! Words into sound: Supertonic 3, with sherpa-onnx.

use crate::ears::part;
use anyhow::{Context, Result};
use sherpa_onnx::{
    GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsModelConfig,
    OfflineTtsSupertonicModelConfig,
};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Anything that can say a line.
pub trait Voice: Send {
    fn rate(&self) -> u32;
    /// The sound of `text`. Stops early, with nothing, once `epoch` is no longer `mine`.
    fn say(&mut self, text: &str, epoch: &Arc<AtomicU64>, mine: u64) -> Result<Vec<f32>>;
}

const FOLDER: &str = "sherpa-onnx-supertonic-3-tts-int8-2026-05-11";
/// Rounds of work on each line. Eight is what the chosen voices were heard with.
const CARE: i32 = 8;
const THREADS: i32 = 4;
/// Quieter than this at the front of a line is not yet the voice.
const SILENT: f32 = 0.01;

pub struct Supertonic {
    engine: OfflineTts,
    speaker: i32,
    speed: f32,
}

impl Supertonic {
    pub fn open(parts: &Path, speaker: i32, speed: f32) -> Result<Self> {
        let folder = parts.join(FOLDER);
        let config = OfflineTtsConfig {
            model: OfflineTtsModelConfig {
                supertonic: OfflineTtsSupertonicModelConfig {
                    duration_predictor: part(&folder, "duration_predictor.int8.onnx")?,
                    text_encoder: part(&folder, "text_encoder.int8.onnx")?,
                    vector_estimator: part(&folder, "vector_estimator.int8.onnx")?,
                    vocoder: part(&folder, "vocoder.int8.onnx")?,
                    tts_json: part(&folder, "tts.json")?,
                    unicode_indexer: part(&folder, "unicode_indexer.bin")?,
                    voice_style: part(&folder, "voice.bin")?,
                },
                num_threads: THREADS,
                provider: Some("cpu".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let engine = OfflineTts::create(&config).context("the voice did not open")?;
        let mut voice = Self {
            speaker: speaker.clamp(0, (engine.num_speakers() - 1).max(0)),
            speed: speed.clamp(0.7, 1.5),
            engine,
        };
        voice.say("Ready.", &Arc::default(), 0)?;
        Ok(voice)
    }
}

impl Voice for Supertonic {
    fn rate(&self) -> u32 {
        self.engine.sample_rate() as u32
    }

    fn say(&mut self, text: &str, epoch: &Arc<AtomicU64>, mine: u64) -> Result<Vec<f32>> {
        let config = GenerationConfig {
            sid: self.speaker,
            num_steps: CARE,
            speed: self.speed,
            extra: Some(HashMap::from([(
                "lang".to_string(),
                serde_json::json!("en"),
            )])),
            ..Default::default()
        };
        let watch = epoch.clone();
        let sound = self
            .engine
            .generate_with_config(
                &text.replace('\0', " "),
                &config,
                Some(move |_: &[f32], _: f32| watch.load(Ordering::Relaxed) == mine),
            )
            .context("the voice gave no sound")?;
        Ok(from_first_sound(sound.samples(), self.rate()))
    }
}

/// `sound` without the quiet at its front, which the person would wait through.
fn from_first_sound(sound: &[f32], rate: u32) -> Vec<f32> {
    let lead = rate as usize / 100;
    match sound.iter().position(|x| x.abs() > SILENT) {
        Some(at) => sound[at.saturating_sub(lead)..].to_vec(),
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_quiet_before_a_line_is_cut() {
        let mut sound = vec![0.0; 1000];
        sound.extend([0.4; 50]);
        assert_eq!(from_first_sound(&sound, 16_000).len(), 160 + 50);
        assert!(from_first_sound(&[0.0; 100], 16_000).is_empty());
    }
}
