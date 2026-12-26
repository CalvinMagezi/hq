//! Has the person finished, or are they thinking? Smart Turn v3.2 listens to how the last words
//! were said. It takes the same picture of sound as Whisper does, made here.
//!
//! The arithmetic follows `transformers.WhisperFeatureExtractor` (Apache-2.0) as Smart Turn uses
//! it: eight seconds, 80 bands, 10 ms apart.

use anyhow::{Context, Result, anyhow};
use hq_talk::timing::RATE;
use hq_talk::turns::TurnCheck;
use ort::session::Session;
use ort::value::Tensor;
use realfft::{RealFftPlanner, RealToComplex};
use std::path::Path;
use std::sync::{Arc, Once};

const WINDOW: usize = 400;
const HOP: usize = 160;
const BANDS: usize = 80;
const BINS: usize = WINDOW / 2 + 1;
const SAMPLES: usize = 8 * RATE;
const STEPS: usize = SAMPLES / HOP;
/// Above this the sentence sounded finished.
const FINISHED: f32 = 0.5;

/// Points `ort` at the ONNX Runtime linked in with sherpa-onnx.
fn share_runtime() -> Result<()> {
    static ONCE: Once = Once::new();
    let mut ok = true;
    ONCE.call_once(|| {
        // SAFETY: `OrtGetApiBase` is a plain C function of the ONNX Runtime linked into this
        // program. The table it gives lives as long as the program and holds only function
        // pointers, so a copy is as good as the original. A null table is refused.
        unsafe {
            let base = ort_sys::OrtGetApiBase();
            let api = ((*base).GetApi)(ort_sys::ORT_API_VERSION);
            if api.is_null() {
                ok = false;
            } else {
                ort::set_api(std::ptr::read(api));
            }
        }
    });
    if ok {
        Ok(())
    } else {
        Err(anyhow!("the speech library is too old for the turn check"))
    }
}

pub struct SmartTurn {
    session: Session,
    picture: Picture,
}

impl SmartTurn {
    pub fn open(model: &Path) -> Result<Self> {
        share_runtime()?;
        let runtime = ort::init()
            .with_telemetry(false)
            .build()
            .map_err(|e| anyhow!("{e}"))?;
        let session = Session::builder(&runtime)
            .and_then(|b| Ok(b.with_intra_threads(1)?.with_inter_threads(1)?))
            .map_err(|e| anyhow!("{e}"))?
            .commit_from_file(model)
            .map_err(|e| anyhow!("{e}"))
            .with_context(|| format!("could not open {}", model.display()))?;
        let mut check = Self {
            session,
            picture: Picture::new(),
        };
        // The first look is slow; it is made now, not when somebody is waiting.
        check.finished_share(&[0.0; RATE])?;
        Ok(check)
    }

    /// How finished `sound` sounded, 0 to 1.
    pub fn finished_share(&mut self, sound: &[f32]) -> Result<f32> {
        let picture = self.picture.of(sound);
        let input =
            Tensor::from_array(([1_usize, BANDS, STEPS], picture)).map_err(|e| anyhow!("{e}"))?;
        let out = self
            .session
            .run(ort::inputs![input])
            .map_err(|e| anyhow!("{e}"))?;
        let (_, value) = out[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| anyhow!("{e}"))?;
        value
            .first()
            .copied()
            .context("the turn check said nothing")
    }
}

impl TurnCheck for SmartTurn {
    fn finished(&mut self, sound: &[f32]) -> bool {
        // A check that fails says nothing, and the longer quiet ends the turn.
        self.finished_share(sound).is_ok_and(|s| s > FINISHED)
    }
}

struct Picture {
    fft: Arc<dyn RealToComplex<f64>>,
    window: Vec<f64>,
    /// `BANDS` rows of `BINS` weights.
    bands: Vec<[f64; BINS]>,
}

impl Picture {
    fn new() -> Self {
        let turn = 2.0 * std::f64::consts::PI / WINDOW as f64;
        Self {
            fft: RealFftPlanner::new().plan_fft_forward(WINDOW),
            window: (0..WINDOW)
                .map(|i| 0.5 - 0.5 * (turn * i as f64).cos())
                .collect(),
            bands: bands(),
        }
    }

    /// The last eight seconds of `sound`, with quiet before it when it is shorter.
    fn of(&self, sound: &[f32]) -> Vec<f32> {
        let sound = &sound[sound.len().saturating_sub(SAMPLES)..];
        let mut x = vec![0.0_f32; SAMPLES - sound.len()];
        x.extend_from_slice(sound);
        let mean = x.iter().sum::<f32>() / SAMPLES as f32;
        let spread = x.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / SAMPLES as f32;
        let scale = 1.0 / (spread + 1e-7).sqrt();
        let x: Vec<f64> = x.iter().map(|v| f64::from((v - mean) * scale)).collect();

        // Each step is centred on its moment, so the ends are mirrored.
        let half = WINDOW / 2;
        let at = |i: isize| {
            let last = SAMPLES as isize - 1;
            let i = if i < 0 { -i } else { i };
            x[(if i > last { 2 * last - i } else { i }) as usize]
        };
        let mut picture = vec![0.0_f32; BANDS * STEPS];
        let mut frame = self.fft.make_input_vec();
        let mut bins = self.fft.make_output_vec();
        let mut most = f64::MIN;
        let mut rows = vec![[0.0_f64; BANDS]; STEPS];
        for (step, row) in rows.iter_mut().enumerate() {
            let from = (step * HOP) as isize - half as isize;
            for (i, (slot, w)) in frame.iter_mut().zip(&self.window).enumerate() {
                *slot = at(from + i as isize) * w;
            }
            self.fft
                .process(&mut frame, &mut bins)
                .expect("the buffers were made for this size");
            for (band, value) in self.bands.iter().zip(row.iter_mut()) {
                let sum: f64 = band.iter().zip(&bins).map(|(w, b)| w * b.norm_sqr()).sum();
                *value = sum.max(1e-10).log10();
                most = most.max(*value);
            }
        }
        for (step, row) in rows.iter().enumerate() {
            for (band, value) in row.iter().enumerate() {
                picture[band * STEPS + step] = ((value.max(most - 8.0) + 4.0) / 4.0) as f32;
            }
        }
        picture
    }
}

/// The Slaney scale: even steps up to 1000 Hz, then even steps of pitch.
const EVEN_UP_TO: f64 = 1000.0;
const EVEN_STEP: f64 = 200.0 / 3.0;

fn to_mel(hz: f64) -> f64 {
    let log_step = 27.0 / 6.4_f64.ln();
    if hz < EVEN_UP_TO {
        hz / EVEN_STEP
    } else {
        EVEN_UP_TO / EVEN_STEP + (hz / EVEN_UP_TO).ln() * log_step
    }
}

fn to_hz(mel: f64) -> f64 {
    let log_step = 27.0 / 6.4_f64.ln();
    let knee = EVEN_UP_TO / EVEN_STEP;
    if mel < knee {
        mel * EVEN_STEP
    } else {
        EVEN_UP_TO * ((mel - knee) / log_step).exp()
    }
}

fn bands() -> Vec<[f64; BINS]> {
    let top = to_mel(RATE as f64 / 2.0);
    let edges: Vec<f64> = (0..BANDS + 2)
        .map(|i| to_hz(top * i as f64 / (BANDS + 1) as f64))
        .collect();
    (0..BANDS)
        .map(|b| {
            let (low, mid, high) = (edges[b], edges[b + 1], edges[b + 2]);
            let mut row = [0.0; BINS];
            for (bin, slot) in row.iter_mut().enumerate() {
                let hz = bin as f64 * RATE as f64 / WINDOW as f64;
                let rise = (hz - low) / (mid - low);
                let fall = (high - hz) / (high - mid);
                *slot = rise.min(fall).max(0.0) * 2.0 / (high - low);
            }
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tone_lights_the_band_it_is_in() {
        let tone: Vec<f32> = (0..SAMPLES)
            .map(|i| (i as f32 * 1000.0 * std::f32::consts::TAU / RATE as f32).sin() * 0.3)
            .collect();
        let picture = Picture::new().of(&tone);
        let at = |band: usize| picture[band * STEPS + STEPS / 2];
        let brightest = (0..BANDS).max_by(|a, b| at(*a).total_cmp(&at(*b))).unwrap();
        // 1000 Hz is mel 15 of about 45, so a third of the way up the 80 bands.
        assert!((25..=28).contains(&brightest), "{brightest}");
        assert_eq!(picture.len(), BANDS * STEPS);
    }

    /// Values of the reference picture maker (Pipecat 1.19.0, `compute_whisper_log_mel_features`)
    /// for the same made up sound. A model shown another picture answers another question.
    #[test]
    fn the_picture_is_the_one_the_model_was_taught_with() {
        let sound: Vec<f32> = (0..40_000)
            .map(|i| {
                let i = f64::from(i);
                (0.3 * (i * 0.05).sin() * (i * 0.0007).sin() + 0.1 * (i * i * 1e-6).sin()) as f32
            })
            .collect();
        let picture = Picture::new().of(&sound);
        for (band, step, value) in [
            (0, 799, 0.8794),
            (5, 600, 0.9831),
            (12, 700, 0.0721),
            (40, 650, -0.1098),
            (79, 560, -0.1098),
        ] {
            let ours = picture[band * STEPS + step];
            assert!(
                (ours - value).abs() < 0.002,
                "{band} {step}: {ours}, not {value}"
            );
        }
    }

    #[test]
    fn short_sound_sits_at_the_end() {
        let picture = Picture::new().of(&[0.5, -0.5].repeat(RATE / 2));
        let loud = |step: usize| (0..BANDS).map(|b| picture[b * STEPS + step]).sum::<f32>();
        assert!(loud(STEPS - 20) > loud(100));
    }
}
