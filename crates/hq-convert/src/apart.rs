//! Reading a file in a process of its own.
//!
//! The PDF reader is a large library that opens whatever a stranger sends. Its limits
//! (`ingest/pdf_limits.rs`) cannot foresee everything a page can ask for, and running out of memory
//! ends the whole program. So `hq` starts itself once more for each PDF, with a limit on memory and
//! time, and only that copy ends when the file asks for too much. The copy gets the bytes of the
//! file and nothing else: no environment, no config, no vault.
//!
//! A program that did not call [`use_this_program`] at its start (a test, another binary) reads the
//! file itself.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Semaphore;

use crate::ingest::ir::Parsed;
use crate::ingest::read_pdf_here;
use crate::types::ConvertError;

/// The first argument that makes `hq` a reader: it reads one PDF from its input and says on its
/// output what it holds.
pub const COMMAND: &str = "read-pdf";

/// Memory a reader may use on top of [`PER_BYTE`] for each byte of the file.
const BASE_MEMORY: u64 = 512 << 20;
const PER_BYTE: u64 = 4;
/// Most a reader may say about one file: the text of a few hundred books.
const MOST_SAID: u64 = 128 << 20;
/// Longest a reader may take. A few kilobytes can ask for the same drawing a billion times.
const TIME: Duration = Duration::from_secs(120);
/// Readers at work at once. The others wait.
static TURNS: Semaphore = Semaphore::const_new(2);

/// What a reader says first. A program that ends without it never got to read the file: it could
/// not start, or is a build that does not know the command.
const HELLO: &[u8] = b"hq reader 1\n";
/// How the reader ends when the file needs more memory than it may have.
const OUT_OF_MEMORY: i32 = 77;

static PROGRAM: OnceLock<PathBuf> = OnceLock::new();

/// Says that this program answers to [`COMMAND`], so that files are read apart from now on.
pub fn use_this_program() {
    // The path of the running program names another build once an update has replaced it.
    let program = if cfg!(any(target_os = "linux", target_os = "android")) {
        Some(PathBuf::from("/proc/self/exe"))
    } else {
        std::env::current_exe().ok()
    };
    if let Some(program) = program {
        use_program(program);
    }
}

/// The same for another program that answers to [`COMMAND`].
pub fn use_program(program: PathBuf) {
    let _ = PROGRAM.set(program);
}

/// What the reader says.
#[derive(Serialize, Deserialize)]
enum Answer {
    Read(Parsed),
    Encrypted(String),
    Failed(String),
}

/// Reads the text of a PDF, in another process where there is one to use.
pub(crate) async fn read_pdf(bytes: Arc<Vec<u8>>) -> Result<Parsed, ConvertError> {
    let too_long = || ConvertError::InboundFailed("this PDF took too long to read".into());
    if let Some(program) = PROGRAM.get() {
        let _turn = TURNS.acquire().await;
        match tokio::time::timeout(TIME, ask(program, &bytes)).await {
            Ok(Ok(answer)) => return answer,
            Ok(Err(e)) => {
                tracing::warn!("no process of its own for this PDF, reading it here: {e}")
            }
            Err(_) => return Err(too_long()),
        }
    }
    let here = tokio::time::timeout(TIME, read_pdf_here(bytes));
    here.await.unwrap_or_else(|_| Err(too_long()))
}

/// The outer error means that no reader could be had, not that the file is bad.
async fn ask(
    program: &PathBuf,
    bytes: &[u8],
) -> Result<Result<Parsed, ConvertError>, std::io::Error> {
    let mut reader = tokio::process::Command::new(program)
        .arg(COMMAND)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()?;
    let (stdin, stdout) = (reader.stdin.take(), reader.stdout.take());
    let send = async {
        // A reader that ended early says why with its exit code.
        if let Some(mut stdin) = stdin {
            let _ = stdin.write_all(bytes).await;
        }
    };
    let mut said = Vec::new();
    let hear = async {
        match stdout {
            Some(stdout) => stdout.take(MOST_SAID).read_to_end(&mut said).await,
            None => Ok(0),
        }
    };
    let ((), heard) = tokio::join!(send, hear);
    if heard? as u64 >= MOST_SAID {
        return Ok(Err(ConvertError::TooLarge("the text of this PDF".into())));
    }
    let ended = reader.wait().await?;
    let Some(answer) = said.strip_prefix(HELLO) else {
        return Err(std::io::Error::other("the reader did not start"));
    };
    if ended.success() {
        let answer = serde_json::from_slice(answer).map_err(std::io::Error::other)?;
        return Ok(match answer {
            Answer::Read(parsed) => Ok(parsed),
            Answer::Encrypted(why) => Err(ConvertError::Encrypted(why)),
            Answer::Failed(why) => Err(ConvertError::InboundFailed(why)),
        });
    }
    match ended.code() {
        Some(OUT_OF_MEMORY) => Ok(Err(ConvertError::InboundFailed(
            "this PDF needs too much memory to read".into(),
        ))),
        _ => Ok(Err(ConvertError::InboundFailed(
            "this PDF is damaged and cannot be read".into(),
        ))),
    }
}

/// The reader itself: `hq read-pdf`. Gives back the exit code.
pub fn answer() -> i32 {
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    if out.write_all(HELLO).and_then(|()| out.flush()).is_err() {
        return 1;
    }
    let mut bytes = Vec::new();
    if std::io::stdin().lock().read_to_end(&mut bytes).is_err() {
        return 1;
    }
    keep_to(BASE_MEMORY + PER_BYTE * bytes.len() as u64);
    let Ok(runtime) = tokio::runtime::Builder::new_current_thread().build() else {
        return 1;
    };
    let answer = match runtime.block_on(read_pdf_here(Arc::new(bytes))) {
        Ok(parsed) => Answer::Read(parsed),
        Err(ConvertError::Encrypted(why)) => Answer::Encrypted(why),
        Err(ConvertError::InboundFailed(why)) => Answer::Failed(why),
        Err(e) => Answer::Failed(e.to_string()),
    };
    let said = serde_json::to_writer(&mut out, &answer).is_ok() && out.flush().is_ok();
    i32::from(!said)
}

/// Ends this process once it has used more than `most` bytes. macOS has no limit that the system
/// would hold it to, so it looks for itself.
#[cfg(unix)]
fn keep_to(most: u64) {
    use nix::sys::resource::{UsageWho, getrusage};
    let unit = if cfg!(target_vendor = "apple") {
        1
    } else {
        1024
    };
    std::thread::spawn(move || {
        loop {
            let used = getrusage(UsageWho::RUSAGE_SELF).map_or(0, |usage| usage.max_rss());
            if u64::try_from(used).unwrap_or(0).saturating_mul(unit) > most {
                std::process::exit(OUT_OF_MEMORY);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
}

#[cfg(not(unix))]
fn keep_to(_most: u64) {}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// What comes back when the reader is this script.
    async fn said_by(script: &str) -> Result<Result<Parsed, ConvertError>, std::io::Error> {
        let dir = tempfile::tempdir().unwrap();
        let program = dir.path().join("reader");
        std::fs::write(&program, format!("#!/bin/sh\n{script}\n")).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        ask(&program, b"%PDF-1.5").await
    }

    #[tokio::test]
    async fn an_ended_reader_is_a_bad_file_and_a_missing_one_is_not() {
        for (script, why) in [
            ("exit 77", "too much memory"),
            ("kill -9 $$", "damaged"),
            ("exit 1", "damaged"),
        ] {
            let begun = format!("echo 'hq reader 1'; {script}");
            let refused = said_by(&begun).await.unwrap().unwrap_err();
            assert!(refused.to_string().contains(why), "{script}: {refused}");
        }
        // It did not get to read the file, or is another build.
        for script in [
            "exit 2",
            "exit 1",
            "echo hello",
            "echo 'hq reader 1'; echo hello",
        ] {
            assert!(said_by(script).await.is_err(), "{script}");
        }
        assert!(ask(&PathBuf::from("/nowhere/hq"), b"").await.is_err());
        // Nothing of this process's surroundings reaches it.
        let look = r#"echo 'hq reader 1'; [ -z "$HOME$CARGO_PKG_NAME" ] && exit 77"#;
        let clean = said_by(look).await;
        assert!(clean.unwrap().unwrap_err().to_string().contains("memory"));
    }

    #[test]
    fn what_a_reader_says_comes_back_the_same() {
        let bytes = include_bytes!("../tests/fixtures/corpus/statement.pdf").to_vec();
        let read = tokio::runtime::Runtime::new().unwrap();
        let read = read.block_on(read_pdf_here(Arc::new(bytes))).unwrap();
        let (blocks, losses) = (format!("{:?}", read.blocks), format!("{:?}", read.losses));
        let said = serde_json::to_vec(&Answer::Read(read)).unwrap();
        let Ok(Answer::Read(heard)) = serde_json::from_slice(&said) else {
            panic!("not a file that was read");
        };
        assert_eq!(format!("{:?}", heard.blocks), blocks);
        assert_eq!(format!("{:?}", heard.losses), losses);
    }
}
