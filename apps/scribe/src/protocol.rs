//! What goes in and what comes out, apart from the recognizer itself.

/// Turns bytes as they arrive into samples. A read can end in the middle of a sample.
#[derive(Default)]
pub struct Samples {
    left: Vec<u8>,
    out: Vec<f32>,
}

impl Samples {
    pub fn take(&mut self, bytes: &[u8]) -> &[f32] {
        self.left.extend_from_slice(bytes);
        let whole = self.left.len() / 4 * 4;
        self.out.clear();
        self.out
            .extend(self.left.as_chunks::<4>().0.iter().map(|b| {
                let x = f32::from_le_bytes(*b);
                // A broken decoder upstream must not feed the model NaN.
                if x.is_finite() {
                    x.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            }));
        self.left.drain(..whole);
        &self.out
    }
}

/// The words of a piece as one text. A paragraph break arrives as a word of its own.
pub fn join(words: &[tinyasr::Word]) -> String {
    let mut text = String::new();
    for word in words {
        let is_break = word.text == "\n" || word.text == "\n\n";
        if !word.join && !is_break && !text.is_empty() && !text.ends_with('\n') {
            text.push(' ');
        }
        text.push_str(&word.text);
    }
    text
}

fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A piece of the text, and how far into the recording the next one starts.
pub fn line_text(text: &str, at_seconds: f32) -> String {
    format!(
        r#"{{"type":"text","text":{},"at":{at_seconds:.2}}}"#,
        quoted(text)
    )
}

pub fn line_done(seconds: f32) -> String {
    format!(r#"{{"type":"done","seconds":{seconds:.2}}}"#)
}

pub fn line_error(message: &str) -> String {
    format!(r#"{{"type":"error","message":{}}}"#, quoted(message))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn word(text: &str, join: bool) -> tinyasr::Word {
        tinyasr::Word {
            text: text.into(),
            start: 0.0,
            end: 0.0,
            join,
        }
    }

    #[test]
    fn a_sample_split_across_reads_is_put_back_together() {
        let bytes: Vec<u8> = [0.5f32, -0.25, 1.0]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        let mut samples = Samples::default();
        let mut got = Vec::new();
        for chunk in bytes.chunks(3) {
            got.extend_from_slice(samples.take(chunk));
        }
        assert_eq!(got, [0.5, -0.25, 1.0]);
    }

    #[test]
    fn samples_that_are_not_sound_are_made_safe() {
        let bytes: Vec<u8> = [f32::NAN, f32::INFINITY, 7.0, -7.0]
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect();
        assert_eq!(Samples::default().take(&bytes), [0.0, 0.0, 1.0, -1.0]);
    }

    #[test]
    fn words_are_spaced_except_where_written_together() {
        let words = [
            word("Call", false),
            word("me.", false),
            word("\n\n", false),
            word("Bye", false),
            word("now", true),
        ];
        assert_eq!(join(&words), "Call me.\n\nByenow");
    }

    #[test]
    fn lines_are_json_whatever_the_words_hold() {
        assert_eq!(
            line_text("say \"hi\"\n\\\u{1}", 1.5),
            r#"{"type":"text","text":"say \"hi\"\n\\\u0001","at":1.50}"#
        );
        assert_eq!(line_done(2.0), r#"{"type":"done","seconds":2.00}"#);
        assert_eq!(line_error("no"), r#"{"type":"error","message":"no"}"#);
    }
}
