//! The program that hears and speaks (`apps/voice`): found next to the app, started for one talk
//! and gone with it. The microphone is open only while it runs.

use anyhow::{Context, Result};
use hq_talk::session::Input;
use hq_talk::wire::{Command, Event, Start, Trouble};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;

pub const PROGRAM: &str = "hq-voice";
/// Time it gets to close the microphone by itself once the talk is over.
const CLOSES_WITHIN: Duration = Duration::from_secs(2);

/// The program in this build of the app, if it has one.
pub fn program(app_dir: Option<&Path>) -> Option<PathBuf> {
    let at = app_dir?.join(PROGRAM);
    at.is_file().then_some(at)
}

/// Starts it with `start`. It obeys what comes on `commands` and tells `heard`; the task is over
/// when it has gone.
pub fn open(
    program: &Path,
    start: Start,
    mut commands: UnboundedReceiver<Command>,
    heard: UnboundedSender<Input>,
) -> Result<JoinHandle<()>> {
    let mut run = tokio::process::Command::new(program);
    run.env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // What sound needs on a Linux desktop.
    for key in ["HOME", "XDG_RUNTIME_DIR", "PULSE_SERVER"] {
        if let Some(value) = std::env::var_os(key) {
            run.env(key, value);
        }
    }
    let mut child = run.spawn().context("the voice program did not start")?;
    let mut to = child.stdin.take().context("no way to tell it anything")?;
    let from = child.stdout.take().context("no way to hear from it")?;
    Ok(tokio::spawn(async move {
        let writer = async {
            let mut next = Some(Command::Start(start));
            while let Some(command) = next {
                let Ok(mut line) = serde_json::to_string(&command) else {
                    break;
                };
                line.push('\n');
                if to.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
                next = commands.recv().await;
            }
            // Its input closing is what ends it, also when the app forgot to say so.
            drop(to);
        };
        let reader = async move {
            let mut lines = BufReader::new(from).lines();
            let mut said_why = false;
            while let Ok(Some(line)) = lines.next_line().await {
                match serde_json::from_str::<Event>(&line) {
                    Ok(event) => {
                        said_why |= matches!(event, Event::Failed { .. });
                        let _ = heard.send(Input::Voice(event));
                    }
                    Err(e) => tracing::debug!("the voice program said something unknown: {e}"),
                }
            }
            if !said_why {
                // The session has ended already when this is an ordinary end, and nobody hears it.
                let _ = heard.send(Input::Voice(Event::Failed {
                    why: Trouble::Voice,
                    detail: "the voice program stopped".into(),
                }));
            }
        };
        let hearing = tokio::spawn(reader);
        writer.await;
        if tokio::time::timeout(CLOSES_WITHIN, child.wait())
            .await
            .is_err()
        {
            let _ = child.kill().await;
        }
        let _ = hearing.await;
    }))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use hq_talk::timing::Timing;
    use hq_talk::wire::{EarsKind, Listening};
    use std::os::unix::fs::PermissionsExt;
    use tokio::sync::mpsc::unbounded_channel;

    fn start() -> Start {
        Start {
            parts: "/tmp/p".into(),
            ears: EarsKind::Nemotron,
            voice: 0,
            speed: 1.05,
            listening: Listening::Auto,
            timing: Timing::default(),
        }
    }

    #[cfg(unix)]
    fn script(dir: &Path, body: &str) -> PathBuf {
        let at = dir.join(PROGRAM);
        std::fs::write(&at, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&at, std::fs::Permissions::from_mode(0o755)).unwrap();
        at
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn it_starts_hears_and_goes() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(program(Some(dir.path())), None);
        let at = script(
            dir.path(),
            r#"read first; case "$first" in *'"do":"start"'*) echo '{"event":"partial","text":"hello"}';; esac; cat >/dev/null"#,
        );
        assert_eq!(program(Some(dir.path())), Some(at.clone()));
        let (say, commands) = unbounded_channel();
        let (heard, mut events) = unbounded_channel();
        let gone = open(&at, start(), commands, heard).unwrap();
        let Some(Input::Voice(Event::Partial { text })) = events.recv().await else {
            panic!("nothing heard")
        };
        assert_eq!(text, "hello");
        drop(say);
        gone.await.unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn one_that_dies_ends_the_talk() {
        let dir = tempfile::tempdir().unwrap();
        let at = script(dir.path(), "exit 3");
        let (_say, commands) = unbounded_channel();
        let (heard, mut events) = unbounded_channel();
        open(&at, start(), commands, heard).unwrap();
        assert!(matches!(
            events.recv().await,
            Some(Input::Voice(Event::Failed {
                why: Trouble::Voice,
                ..
            }))
        ));
    }
}
