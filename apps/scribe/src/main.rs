//! `hq-scribe`: reads a recording from standard input and writes what was said to standard output.
//!
//! Input is 16 kHz mono 32-bit float samples, little endian, with no header. Output is one JSON object
//! per line: `text` pieces as they are decoded, then `done`. Nothing is kept, and no network is used.
//!
//! This program is GPL-3.0-or-later because tinyasr is. HQ runs it as a separate process.
//! `--license` prints the licence, so a copy travels inside every build of it.

mod protocol;

use std::io::{Read, Write};
use std::process::ExitCode;

use protocol::{Samples, join, line_done, line_error, line_text};

const NOTICE: &str = concat!(
    "hq-scribe, GPL-3.0-or-later. Source: apps/scribe in the HQ repository.\n",
    "Built on tinyasr (https://github.com/dkaraush/tinyasr), GPL-3.0-or-later.\n\n",
    include_str!("../LICENSE"),
);
/// Bytes read at a time: one second of audio.
const CHUNK: usize = 64_000;
/// How strongly a hint is preferred. Measured on 435 unrelated clips: 4 put no hint where it was not
/// said, 6 did in 14 of them.
const HINT_SCORE: f32 = 4.0;

struct Args {
    model: String,
    vad: String,
    lang: String,
    hints: Vec<String>,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Args, String> {
    let mut out = Args {
        model: String::new(),
        vad: String::new(),
        lang: "en".into(),
        hints: Vec::new(),
    };
    let mut args = args;
    while let Some(flag) = args.next() {
        let value = args.next().ok_or_else(|| format!("{flag} needs a value"))?;
        match flag.as_str() {
            "--model" => out.model = value,
            "--vad" => out.vad = value,
            "--lang" => out.lang = value,
            "--hint" => out.hints.push(value),
            _ => return Err(format!("unknown option {flag}")),
        }
    }
    if out.model.is_empty() || out.vad.is_empty() {
        return Err("usage: hq-scribe --model <file.tzf> --vad <silero_vad.onnx> [--lang en] [--hint word]...".into());
    }
    Ok(out)
}

fn run(args: &Args, input: &mut impl Read, output: &mut impl Write) -> Result<(), String> {
    let mut models = tinyasr::Models::load_file(&args.model, &args.vad).map_err(str::to_string)?;
    // Half the cores, two at most: a phone stays usable, and its small cores add little.
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    models.set_threads((cores / 2).clamp(1, 2));
    let mut heard = tinyasr::Transcription::new(&models, &args.lang, tinyasr::DEFAULT_BEAM)?;
    if !args.hints.is_empty() {
        let hints: Vec<&str> = args.hints.iter().map(String::as_str).collect();
        heard.set_context_phrases(&hints, HINT_SCORE);
    }

    let write = |output: &mut dyn Write, line: String| {
        writeln!(output, "{line}")
            .and_then(|()| output.flush())
            .map_err(|e| format!("could not write: {e}"))
    };
    let mut samples = Samples::default();
    let mut buf = vec![0u8; CHUNK];
    loop {
        let n = match input.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(format!("could not read the recording: {e}")),
        };
        heard.push(samples.take(&buf[..n]));
        while let Some(words) = heard.next() {
            let text = join(&words);
            write(output, line_text(&text, heard.position()))?;
        }
    }
    heard.finish();
    while let Some(words) = heard.next() {
        let text = join(&words);
        write(output, line_text(&text, heard.position()))?;
    }
    write(output, line_done(heard.duration()))
}

fn main() -> ExitCode {
    let mut output = std::io::stdout().lock();
    if std::env::args().nth(1).as_deref() == Some("--license") {
        return match output.write_all(NOTICE.as_bytes()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(_) => ExitCode::FAILURE,
        };
    }
    let done = parse(std::env::args().skip(1))
        .and_then(|args| run(&args, &mut std::io::stdin().lock(), &mut output));
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            let _ = writeln!(output, "{}", line_error(&message));
            ExitCode::FAILURE
        }
    }
}
