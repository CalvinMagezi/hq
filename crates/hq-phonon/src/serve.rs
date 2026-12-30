//! The conversation with the app: lines to say in, sound out.
//!
//! In, one JSON object a line: `{"say": 7, "text": "Good morning."}`, and `{"hush": 7}` to stop with
//! line 7 and all before it. The end of the input ends the program.
//!
//! Out, frames of one byte for the kind, the line's number and the length of what follows (both four
//! bytes, lowest first), and then that: the sample rate once when it is ready, sound as 16 bit
//! samples, nothing when a line is over, or words about why it was not said.

use anyhow::Result;
use serde::Deserialize;
use std::io::{BufRead, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::channel;

const READY: u8 = 0;
const SOUND: u8 = 1;
const OVER: u8 = 2;
const FAILED: u8 = 3;

/// Something that can say a line, a piece at a time.
pub trait Speaks {
    fn rate(&self) -> u32;
    /// Gives the sound of `text` to `take` as it is made, until that says no.
    fn say(&mut self, text: &str, take: &mut dyn FnMut(&[f32]) -> bool) -> Result<()>;
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Asked {
    Say { say: u32, text: String },
    Hush { hush: u32 },
}

fn frame(out: &mut impl Write, kind: u8, line: u32, what: &[u8]) -> std::io::Result<()> {
    out.write_all(&[kind])?;
    out.write_all(&line.to_le_bytes())?;
    out.write_all(&(what.len() as u32).to_le_bytes())?;
    out.write_all(what)?;
    out.flush()
}

/// Says what is asked of it until the input ends or nobody takes the sound any more.
pub fn serve(
    voice: &mut impl Speaks,
    asked: impl BufRead + Send + 'static,
    out: &mut impl Write,
) -> Result<()> {
    let hushed = Arc::new(AtomicU32::new(0));
    let hush_to = hushed.clone();
    let (tell, lines) = channel();
    // Read beside the speaking, so a hush is heard in the middle of a line.
    std::thread::spawn(move || {
        for line in asked.lines() {
            let Ok(line) = line else { break };
            match serde_json::from_str(&line) {
                Ok(Asked::Say { say, text }) => {
                    if tell.send((say, text)).is_err() {
                        break;
                    }
                }
                Ok(Asked::Hush { hush }) => {
                    hush_to.fetch_max(hush, Ordering::Relaxed);
                }
                Err(_) => {}
            }
        }
        // Whoever asked is gone, and nobody hears the rest.
        hush_to.store(u32::MAX, Ordering::Relaxed);
    });
    frame(out, READY, 0, &voice.rate().to_le_bytes())?;
    for (line, text) in lines {
        let wanted = || line > hushed.load(Ordering::Relaxed);
        if !wanted() {
            // Whoever asked for it reads on until it is over.
            frame(out, OVER, line, &[])?;
            continue;
        }
        let mut broke = None;
        let said = voice.say(&text, &mut |sound| {
            if !wanted() {
                return false;
            }
            let bytes: Vec<u8> = sound
                .iter()
                .flat_map(|x| ((x.clamp(-1.0, 1.0) * 32_767.0) as i16).to_le_bytes())
                .collect();
            broke = frame(out, SOUND, line, &bytes).err();
            broke.is_none()
        });
        if let Some(e) = broke {
            return Err(e.into());
        }
        match said {
            Ok(()) => frame(out, OVER, line, &[])?,
            Err(e) => frame(out, FAILED, line, e.to_string().as_bytes())?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Read};
    use std::sync::Mutex;

    /// Says each word as one sample, and stops for the test in the middle of a line.
    struct Words(Option<std::sync::mpsc::Receiver<()>>);

    impl Speaks for Words {
        fn rate(&self) -> u32 {
            24_000
        }
        fn say(&mut self, text: &str, take: &mut dyn FnMut(&[f32]) -> bool) -> Result<()> {
            anyhow::ensure!(!text.is_empty(), "nothing to say");
            for word in text.split(' ') {
                if !take(&[word.len() as f32 / 10.0]) {
                    return Ok(());
                }
                if let Some(go_on) = &self.0 {
                    let _ = go_on.recv();
                }
            }
            Ok(())
        }
    }

    fn frames(mut out: &[u8]) -> Vec<(u8, u32, Vec<u8>)> {
        let mut all = Vec::new();
        while !out.is_empty() {
            let number = |b: &[u8]| u32::from_le_bytes(b.try_into().unwrap());
            let (kind, line, len) = (out[0], number(&out[1..5]), number(&out[5..9]) as usize);
            all.push((kind, line, out[9..9 + len].to_vec()));
            out = &out[9 + len..];
        }
        all
    }

    /// Lines for the program, and its input stays open until this is dropped.
    struct Typed(std::sync::mpsc::Receiver<String>, Cursor<Vec<u8>>);

    impl Read for Typed {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.1.position() as usize == self.1.get_ref().len() {
                match self.0.recv() {
                    Ok(line) => self.1 = Cursor::new(format!("{line}\n").into_bytes()),
                    Err(_) => return Ok(0),
                }
            }
            self.1.read(buf)
        }
    }

    #[derive(Clone, Default)]
    struct Out(Arc<Mutex<Vec<u8>>>);

    impl Write for Out {
        fn write(&mut self, some: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(some);
            Ok(some.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Out {
        fn until(&self, is: impl Fn(&[(u8, u32, Vec<u8>)]) -> bool) -> Vec<(u8, u32, Vec<u8>)> {
            for _ in 0..500 {
                let all = frames(&self.0.lock().unwrap());
                if is(&all) {
                    return all;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("it never came");
        }
    }

    fn open(voice: Words) -> (std::sync::mpsc::Sender<String>, Out) {
        let (ask, asked) = channel();
        let out = Out::default();
        let mut to = out.clone();
        std::thread::spawn(move || {
            let mut voice = voice;
            let input = std::io::BufReader::new(Typed(asked, Cursor::default()));
            serve(&mut voice, input, &mut to).unwrap();
        });
        (ask, out)
    }

    #[test]
    fn a_line_comes_out_in_pieces_and_a_bad_one_does_not_end_it() {
        let (ask, out) = open(Words(None));
        for line in [
            r#"{"say": 1, "text": "one three"}"#,
            "not a line",
            r#"{"say": 2, "text": ""}"#,
        ] {
            ask.send(line.into()).unwrap();
        }
        let all = out.until(|all| all.iter().any(|f| f.0 == FAILED));
        assert_eq!(all[0], (READY, 0, 24_000u32.to_le_bytes().to_vec()));
        let kinds: Vec<_> = all.iter().map(|f| (f.0, f.1)).collect();
        assert_eq!(
            kinds,
            [(READY, 0), (SOUND, 1), (SOUND, 1), (OVER, 1), (FAILED, 2)]
        );
        assert_eq!(all[1].2, 9_830i16.to_le_bytes());
    }

    #[test]
    fn a_hush_stops_it_in_the_middle_and_the_next_line_is_said() {
        let (go_on, waits) = channel();
        let (ask, out) = open(Words(Some(waits)));
        ask.send(r#"{"say": 1, "text": "a long story"}"#.into())
            .unwrap();
        ask.send(r#"{"say": 2, "text": "and more"}"#.into())
            .unwrap();
        out.until(|all| all.iter().any(|f| f.0 == SOUND));
        ask.send(r#"{"hush": 2}"#.into()).unwrap();
        ask.send(r#"{"say": 3, "text": "yes"}"#.into()).unwrap();
        // The hush is read by the time the voice goes on.
        std::thread::sleep(std::time::Duration::from_millis(100));
        drop(go_on);
        let all = out.until(|all| all.iter().any(|f| (f.0, f.1) == (OVER, 3)));
        let sounds: Vec<_> = all.iter().filter(|f| f.0 == SOUND).map(|f| f.1).collect();
        assert_eq!(sounds, [1, 3]);
    }
}
