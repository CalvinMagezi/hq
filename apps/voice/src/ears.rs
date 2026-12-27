//! Sound into words, and speech from everything else, both with sherpa-onnx.

use anyhow::{Context, Result, bail};
use hq_talk::timing::{FRAME, RATE, Timing};
use hq_talk::turns::{Ears, SpeechDetector};
use hq_talk::wire::EarsKind;
use sherpa_onnx::{
    OnlineRecognizer, OnlineRecognizerConfig, OnlineStream, SileroVadModelConfig, VadModelConfig,
    VoiceActivityDetector,
};
use std::path::Path;

/// The folder of each kind, as its archive unpacks.
const NEMOTRON: &str = "sherpa-onnx-nemotron-speech-streaming-en-0.6b-560ms-int8-2026-04-25";
const KROKO: &str = "sherpa-onnx-streaming-zipformer-en-kroko-2025-08-06";
pub const SPEECH_DETECTOR: &str = "silero_vad.onnx";
const THREADS: i32 = 2;

pub(crate) fn part(folder: &Path, name: &str) -> Result<Option<String>> {
    let path = folder.join(name);
    if !path.is_file() {
        bail!("{name} is missing");
    }
    Ok(Some(
        path.to_str()
            .context("the folder's name is not plain text")?
            .to_string(),
    ))
}

pub struct Streaming {
    recognizer: OnlineRecognizer,
    stream: OnlineStream,
    /// Quiet that is fed at the end so the last words come out: the recognizer reads sound in
    /// pieces and holds back what does not fill one.
    tail: Vec<f32>,
}

impl Streaming {
    pub fn open(parts: &Path, kind: EarsKind) -> Result<Self> {
        let (folder, small, tail_secs) = match kind {
            EarsKind::Nemotron => (parts.join(NEMOTRON), ".int8", 0.6),
            EarsKind::Kroko => (parts.join(KROKO), "", 1.5),
        };
        let mut config = OnlineRecognizerConfig::default();
        let model = &mut config.model_config;
        model.transducer.encoder = part(&folder, &format!("encoder{small}.onnx"))?;
        model.transducer.decoder = part(&folder, &format!("decoder{small}.onnx"))?;
        model.transducer.joiner = part(&folder, &format!("joiner{small}.onnx"))?;
        model.tokens = part(&folder, "tokens.txt")?;
        model.num_threads = THREADS;
        config.decoding_method = Some("greedy_search".into());
        let recognizer =
            OnlineRecognizer::create(&config).context("the hearing model did not open")?;
        let stream = recognizer.create_stream();
        let mut ears = Self {
            recognizer,
            stream,
            tail: vec![0.0; (tail_secs * RATE as f32) as usize],
        };
        // The first piece is slow; it is read now, not when somebody is waiting.
        ears.finish();
        ears.fresh();
        Ok(ears)
    }

    fn feed(&self, sound: &[f32]) -> String {
        self.stream.accept_waveform(RATE as i32, sound);
        while self.recognizer.is_ready(&self.stream) {
            self.recognizer.decode(&self.stream);
        }
        self.recognizer
            .get_result(&self.stream)
            .map(|r| r.text.trim().to_string())
            .unwrap_or_default()
    }
}

impl Ears for Streaming {
    fn hear(&mut self, sound: &[f32]) -> String {
        self.feed(sound)
    }

    fn finish(&mut self) -> String {
        self.feed(&self.tail)
    }

    fn fresh(&mut self) {
        self.stream = self.recognizer.create_stream();
    }
}

pub struct Silero(VoiceActivityDetector);

impl Silero {
    pub fn open(parts: &Path, timing: &Timing) -> Result<Self> {
        let config = VadModelConfig {
            silero_vad: SileroVadModelConfig {
                model: part(parts, SPEECH_DETECTOR)?,
                threshold: 0.5,
                min_silence_duration: timing.pause_ms as f32 / 1000.0,
                min_speech_duration: 0.1,
                window_size: FRAME as i32,
                max_speech_duration: 60.0,
            },
            sample_rate: RATE as i32,
            num_threads: 1,
            provider: Some("cpu".into()),
            ..Default::default()
        };
        VoiceActivityDetector::create(&config, 70.0)
            .map(Self)
            .context("the speech detector did not open")
    }
}

impl SpeechDetector for Silero {
    fn speech(&mut self, frame: &[f32]) -> bool {
        self.0.accept_waveform(frame);
        // It also cuts out each stretch of speech, which nobody here wants.
        self.0.clear();
        self.0.detected()
    }

    fn fresh(&mut self) {
        self.0.reset();
    }
}
