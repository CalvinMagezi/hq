//! A backstop under every log line: whatever a `tracing` call prints, text shaped like a
//! credential (an API key, a Bearer value, a private key block, `NAME_TOKEN=value`) is replaced
//! with `[REDACTED]` before it reaches the terminal, a service log or a file.
//!
//! Callers are still expected not to log secrets; this exists so one that slips through (a URL
//! with a key in its query, an error that echoes a header) does not end up in a log that gets
//! pasted into an issue. It is a pattern match on known shapes (`hq_core::redact`), not a
//! guarantee.

use std::io::{self, Write};
use tracing_subscriber::fmt::MakeWriter;

/// Wraps a writer factory so everything written for one event is redacted as a whole. An event is
/// buffered until its writer is flushed or dropped, so a secret split across two `write` calls,
/// or a multi-line private key block, is still seen in one piece.
#[derive(Clone)]
pub struct Redacting<M>(pub M);

pub struct RedactingWriter<W: Write> {
    inner: W,
    buf: Vec<u8>,
}

impl<M> Redacting<M> {
    pub fn new(inner: M) -> Self {
        Self(inner)
    }
}

impl<'a, M> MakeWriter<'a> for Redacting<M>
where
    M: MakeWriter<'a>,
{
    type Writer = RedactingWriter<M::Writer>;

    fn make_writer(&'a self) -> Self::Writer {
        RedactingWriter {
            inner: self.0.make_writer(),
            buf: Vec::new(),
        }
    }
}

impl<W: Write> RedactingWriter<W> {
    fn emit(&mut self) -> io::Result<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        let text = String::from_utf8_lossy(&self.buf);
        let clean = hq_core::redact::redact_secrets(&text);
        self.buf.clear();
        self.inner.write_all(clean.as_bytes())
    }
}

impl<W: Write> Write for RedactingWriter<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.buf.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.emit()?;
        self.inner.flush()
    }
}

impl<W: Write> Drop for RedactingWriter<W> {
    fn drop(&mut self) {
        let _ = self.emit();
    }
}

/// Standard output, as `tracing_subscriber::fmt` uses by default.
#[derive(Clone, Copy)]
pub struct Stdout;

impl<'a> MakeWriter<'a> for Stdout {
    type Writer = io::Stdout;
    fn make_writer(&'a self) -> Self::Writer {
        io::stdout()
    }
}

/// Standard error, for the commands whose stdout carries data.
#[derive(Clone, Copy)]
pub struct Stderr;

impl<'a> MakeWriter<'a> for Stderr {
    type Writer = io::Stderr;
    fn make_writer(&'a self) -> Self::Writer {
        io::stderr()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tracing_subscriber::fmt;

    #[derive(Clone, Default)]
    struct Sink(Arc<Mutex<Vec<u8>>>);

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Sink {
        type Writer = Sink;
        fn make_writer(&'a self) -> Sink {
            self.clone()
        }
    }

    // Built from pieces so this file holds no string a secret scanner would flag.
    fn canaries() -> Vec<String> {
        vec![
            format!("sk-or-v1-{}", "a1b2c3d4e5f6a7b8c9d0e1f2"),
            format!("ghp_{}", "0123456789abcdefghijABCDEFGHIJ"),
            format!("Bearer {}", "abcdefghijklmnop0123456789"),
            format!("hqw_{}", "0123456789abcdef".repeat(4)),
            format!("AKIA{}", "ABCDEFGHIJKLMNOP"),
        ]
    }

    fn logged(run: impl FnOnce()) -> String {
        let sink = Sink::default();
        let subscriber = fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::TRACE)
            .with_writer(Redacting::new(sink.clone()))
            .finish();
        tracing::subscriber::with_default(subscriber, run);
        let out = sink.0.lock().unwrap().clone();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn a_secret_in_a_message_a_field_or_an_error_never_reaches_the_log() {
        for secret in canaries() {
            let out = logged(|| {
                tracing::info!("calling with {secret}");
                tracing::warn!(url = %format!("https://api.example.com/v1?key={secret}"), "fetch failed");
                tracing::error!(error = ?anyhow::anyhow!("request failed: {secret}"), "turn failed");
            });
            let value = secret.trim_start_matches("Bearer ");
            assert!(!out.contains(value), "{secret} reached the log: {out}");
            assert!(out.contains("[REDACTED]"), "{out}");
        }
    }

    #[test]
    fn a_private_key_block_spread_over_lines_is_removed_whole() {
        let block = format!(
            "-----BEGIN {k}-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASC\nabcdefgh\n-----END {k}-----",
            k = "PRIVATE KEY"
        );
        let out = logged(|| tracing::warn!("key material: {block}"));
        assert!(!out.contains("MIIEvQ"), "{out}");
        assert!(!out.contains("abcdefgh"), "{out}");
    }

    #[test]
    fn an_assignment_keeps_its_name_and_loses_its_value() {
        let out = logged(|| tracing::info!("env OPENROUTER_API_KEY=zx81-not-a-real-value-77 set"));
        assert!(out.contains("OPENROUTER_API_KEY=[REDACTED]"), "{out}");
        assert!(!out.contains("zx81"), "{out}");
    }

    #[test]
    fn ordinary_lines_pass_through_untouched() {
        let out = logged(|| {
            tracing::info!(
                count = 3,
                "web: listening on 127.0.0.1:3000, max_tokens: 4096"
            );
        });
        assert!(
            out.contains("web: listening on 127.0.0.1:3000, max_tokens: 4096"),
            "{out}"
        );
        assert!(!out.contains("[REDACTED]"), "{out}");
    }

    #[test]
    fn a_secret_split_over_two_writes_is_still_caught() {
        let sink = Sink::default();
        let make = Redacting::new(sink.clone());
        let secret = format!("sk-or-v1-{}", "a1b2c3d4e5f6a7b8c9d0e1f2");
        {
            let mut w = make.make_writer();
            w.write_all(format!("key {}", &secret[..12]).as_bytes())
                .unwrap();
            w.write_all(format!("{}\n", &secret[12..]).as_bytes())
                .unwrap();
        }
        let out = String::from_utf8(sink.0.lock().unwrap().clone()).unwrap();
        assert_eq!(out, "key [REDACTED]\n");
    }
}
