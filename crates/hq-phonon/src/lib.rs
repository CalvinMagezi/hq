//! HQ's voice on a phone. The Phonon model makes speech a tenth of a second at a time, so a line is
//! heard while the rest of it is still being made.
//!
//! The app runs this as a program of its own (`hq speak`), like the other programs in its package:
//! what goes wrong in here ends the voice and not the app. Lines come in on standard input and
//! sound goes out on standard output. It opens no connection and writes no file.

mod serve;

pub use serve::{Speaks, serve};

use anyhow::{Context, Result, bail};
use ptts::synth::{Quant, SpeechOptions, Synth};
use std::path::Path;

/// What the program is called: `hq speak <folder of the model> <file of the voice> <threads>`.
pub const COMMAND: &str = "speak";

/// Runs the program and gives its exit code. Its output carries sound and nothing else.
pub fn run(args: impl Iterator<Item = String>) -> i32 {
    let speak = || {
        let args: Vec<String> = args.collect();
        let [dir, voice, threads] = args.as_slice() else {
            bail!("give the folder of the model, the file of a voice and the number of threads");
        };
        let mut voice = Voice::open(dir.as_ref(), voice.as_ref(), threads.parse()?)?;
        let asked = std::io::BufReader::new(std::io::stdin());
        serve(&mut voice, asked, &mut std::io::stdout().lock())
    };
    match speak() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e:#}");
            1
        }
    }
}

/// The name the picked voice goes by in here.
const PICKED: &str = "picked";
/// Sound this quiet at the front of a line is not speech, and the person would wait through it.
const SILENT: f32 = 0.01;

struct Words(tokenizers::Tokenizer);

impl ptts::Tokenizer for Words {
    fn encode(&self, text: &str) -> xn::Result<Vec<u32>> {
        let encoded = self.0.encode(text, false).map_err(xn::Error::wrap)?;
        Ok(encoded.get_ids().to_vec())
    }

    fn decode(&self, ids: &[u32]) -> xn::Result<String> {
        self.0.decode(ids, true).map_err(xn::Error::wrap)
    }
}

/// The model with one voice, ready to speak.
pub struct Voice {
    session: ptts::synth::Session,
    // The session reads the weights that belong to it.
    _model: Synth,
}

impl Voice {
    /// Reads the model from `dir` and the voice from `voice`, and says a word nobody hears: the
    /// first line is always a slow one.
    pub fn open(dir: &Path, voice: &Path, threads: usize) -> Result<Self> {
        xn::set_num_threads(threads);
        let words = tokenizers::Tokenizer::from_file(dir.join("tokenizer.json"))
            .map_err(|e| anyhow::anyhow!("the words of the voice were not read: {e}"))?;
        let options = ptts::checkpoint::ResolveOptions {
            quant: Quant::Q80,
            ..Default::default()
        };
        let mut model = ptts::checkpoint::Checkpoint::resolve(dir, options)?
            .builder(ptts::preprocess::Lang::En)
            .tokenizer(Box::new(Words(words)))
            .build()?;
        model
            .add_voice_file(PICKED, voice)
            .with_context(|| format!("no voice at {}", voice.display()))?;
        let session = model.session_default(&SpeechOptions::default().voice(PICKED))?;
        let voice = Self {
            session,
            _model: model,
        };
        voice.session.say("Ready.")?;
        Ok(voice)
    }
}

impl Speaks for Voice {
    fn rate(&self) -> u32 {
        self.session.sample_rate()
    }

    fn say(&mut self, text: &str, take: &mut dyn FnMut(&[f32]) -> bool) -> Result<()> {
        let mut begun = false;
        for piece in self.session.stream(text)? {
            let piece = piece?;
            let from = match begun {
                true => 0,
                false => match piece.iter().position(|x| x.abs() > SILENT) {
                    // A hundredth of a second before it, so the first sound is whole.
                    Some(at) => at.saturating_sub(self.rate() as usize / 100),
                    None => continue,
                },
            };
            begun = true;
            if !take(&piece[from..]) {
                break;
            }
        }
        Ok(())
    }
}
