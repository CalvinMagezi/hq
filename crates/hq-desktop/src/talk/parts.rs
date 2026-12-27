//! The parts a talk hears and speaks with: open models, fetched once from the projects that publish
//! them and checked against the sums below before anything opens them. A download that broke off
//! goes on where it stopped, because half a gigabyte on mobile data is not to be fetched twice.

use hq_talk::wire::EarsKind;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SHERPA: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download";
/// Tries for one part before the person is told, with nothing gained in between.
const TRIES: u32 = 5;
const TRY_AGAIN: Duration = Duration::from_secs(3);
/// A server that sends nothing for this long is asked again.
const QUIET: Duration = Duration::from_secs(45);
/// The unpacked parts take about this much more than the download.
const UNPACKED: u64 = 2;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// The file or folder it becomes, by the name the engine looks for.
    pub name: &'static str,
    pub url: String,
    pub sha256: &'static str,
    pub bytes: u64,
    /// A `.tar.bz2` that holds the folder `name`; otherwise it is the file itself.
    pub packed: bool,
}

/// Everything a talk needs with these ears.
pub fn needed(ears: EarsKind) -> Vec<Part> {
    let packed = |kind: &str, name: &'static str, sha256, bytes| Part {
        name,
        url: format!("{SHERPA}/{kind}/{name}.tar.bz2"),
        sha256,
        bytes,
        packed: true,
    };
    vec![
        Part {
            name: "silero_vad.onnx",
            url: format!("{SHERPA}/asr-models/silero_vad.onnx"),
            sha256: "9e2449e1087496d8d4caba907f23e0bd3f78d91fa552479bb9c23ac09cbb1fd6",
            bytes: 643_854,
            packed: false,
        },
        Part {
            name: "smart-turn-v3.2-cpu.onnx",
            url: "https://raw.githubusercontent.com/pipecat-ai/pipecat/v1.19.0/src/pipecat/audio/turn/smart_turn/data/smart-turn-v3.2-cpu.onnx".into(),
            sha256: "2bb026316b14a660486a75b1733cd3fbab8c2fd0314dc9af7be49f8cca967e4f",
            bytes: 8_679_182,
            packed: false,
        },
        packed(
            "tts-models",
            "sherpa-onnx-supertonic-3-tts-int8-2026-05-11",
            "82fa96f91c4ef8abaae3a14a3f4153facf88bed821d1f7331cec2700f432c427",
            128_774_318,
        ),
        match ears {
            EarsKind::Nemotron => packed(
                "asr-models",
                "sherpa-onnx-nemotron-speech-streaming-en-0.6b-560ms-int8-2026-04-25",
                "78e2b79fcf7271553a74402a76b771b09ea40117a39566a79f52235b23db6358",
                463_945_051,
            ),
            EarsKind::Kroko => packed(
                "asr-models",
                "sherpa-onnx-streaming-zipformer-en-kroko-2025-08-06",
                "c8676e5ff9ac2a85296e53ee0fd4d5fb1db6770e7a7647166eeafe349ade6834",
                57_267_600,
            ),
        },
    ]
}

/// What is there and what is still to fetch, in bytes of download.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Have {
    pub ready: bool,
    pub total: u64,
    pub fetched: u64,
}

/// Written once a part is whole and checked, so a half unpacked folder is never taken for one.
fn mark(dir: &Path, part: &Part) -> PathBuf {
    dir.join(".whole").join(part.sha256)
}

fn half(dir: &Path, part: &Part) -> PathBuf {
    dir.join(format!("{}.half", part.sha256))
}

pub fn is_whole(dir: &Path, part: &Part) -> bool {
    mark(dir, part).is_file() && dir.join(part.name).exists()
}

pub fn have(dir: &Path, parts: &[Part]) -> Have {
    let mut have = Have {
        ready: true,
        total: 0,
        fetched: 0,
    };
    for part in parts {
        have.total += part.bytes;
        if is_whole(dir, part) {
            have.fetched += part.bytes;
        } else {
            have.ready = false;
            have.fetched += std::fs::metadata(half(dir, part))
                .map(|m| m.len().min(part.bytes))
                .unwrap_or_default();
        }
    }
    have
}

/// Why the parts could not be fetched. The window has words for each.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoParts {
    NoRoom,
    NoNetwork,
    /// What came was not what was expected.
    Wrong,
    /// This computer would not keep it.
    NotKept,
}

/// Fetches what is missing. `told` hears how far it is.
pub async fn fetch(dir: &Path, parts: &[Part], told: impl Fn(Have)) -> Result<(), NoParts> {
    std::fs::create_dir_all(dir.join(".whole")).map_err(kept)?;
    let now = have(dir, parts);
    let room = crate::desktop::free_bytes(dir).unwrap_or(u64::MAX);
    if room < (now.total - now.fetched) * (1 + UNPACKED) {
        return Err(NoParts::NoRoom);
    }
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(QUIET)
        .user_agent("hq-desktop")
        .build()
        .map_err(|_| NoParts::NoNetwork)?;
    for part in parts {
        if is_whole(dir, part) {
            continue;
        }
        one(&client, dir, part, &|| told(have(dir, parts))).await?;
        told(have(dir, parts));
    }
    Ok(())
}

fn kept(e: std::io::Error) -> NoParts {
    tracing::warn!("a part of the talk could not be kept: {e}");
    NoParts::NotKept
}

async fn one(
    client: &reqwest::Client,
    dir: &Path,
    part: &Part,
    told: &(impl Fn() + ?Sized),
) -> Result<(), NoParts> {
    let half = half(dir, part);
    let size = || {
        std::fs::metadata(&half)
            .map(|m| m.len())
            .unwrap_or_default()
    };
    let mut tries = 0;
    while size() < part.bytes {
        let before = size();
        if let Err(e) = more(client, part, &half, told).await? {
            tracing::info!("fetching {} broke off: {e}", part.name);
        }
        if size() > before {
            tries = 0;
        } else {
            tries += 1;
        }
        if tries >= TRIES {
            return Err(NoParts::NoNetwork);
        }
        if size() < part.bytes {
            tokio::time::sleep(TRY_AGAIN).await;
        }
    }
    let (dir, part) = (dir.to_path_buf(), part.clone());
    tokio::task::spawn_blocking(move || settle(&dir, &part, &half))
        .await
        .map_err(|_| NoParts::NotKept)?
}

/// Asks for the rest of a part and adds what comes. The inner error is the network's: ask again.
async fn more(
    client: &reqwest::Client,
    part: &Part,
    half: &Path,
    told: &(impl Fn() + ?Sized),
) -> Result<Result<(), String>, NoParts> {
    use std::io::Write;
    let have = std::fs::metadata(half).map(|m| m.len()).unwrap_or_default();
    let ask = client
        .get(&part.url)
        .header(reqwest::header::RANGE, format!("bytes={have}-"));
    let mut answer = match ask.send().await {
        Ok(answer) => answer,
        Err(e) => return Ok(Err(e.to_string())),
    };
    let goes_on = answer.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    if !answer.status().is_success() {
        return Ok(Err(format!("HTTP {}", answer.status().as_u16())));
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(goes_on)
        .write(true)
        .truncate(!goes_on)
        .open(half)
        .map_err(kept)?;
    let mut size = if goes_on { have } else { 0 };
    let mut last_told = size;
    loop {
        let chunk = match answer.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => return Ok(Ok(())),
            Err(e) => return Ok(Err(e.to_string())),
        };
        size += chunk.len() as u64;
        if size > part.bytes {
            drop(file);
            std::fs::remove_file(half).map_err(kept)?;
            return Err(NoParts::Wrong);
        }
        file.write_all(&chunk).map_err(kept)?;
        if size - last_told > part.bytes / 200 {
            last_told = size;
            told();
        }
    }
}

/// Checks a whole download, puts it in its place and marks it.
fn settle(dir: &Path, part: &Part, half: &Path) -> Result<(), NoParts> {
    if sum(half).map_err(kept)? != part.sha256 {
        std::fs::remove_file(half).map_err(kept)?;
        tracing::warn!("{} is not what was expected", part.name);
        return Err(NoParts::Wrong);
    }
    let place = dir.join(part.name);
    if part.packed {
        let staging = dir.join(format!("{}.unpacking", part.sha256));
        let _ = std::fs::remove_dir_all(&staging);
        let _ = std::fs::remove_dir_all(&place);
        std::fs::create_dir_all(&staging).map_err(kept)?;
        // What is unpacked was checked above, so it holds what its publisher put in it.
        let unpacked = std::process::Command::new("tar")
            .arg("-xjf")
            .arg(half)
            .arg("-C")
            .arg(&staging)
            .stdin(std::process::Stdio::null())
            .output()
            .map_err(kept)?;
        if !unpacked.status.success() {
            tracing::warn!(
                "{} did not unpack: {}",
                part.name,
                String::from_utf8_lossy(&unpacked.stderr)
            );
            let _ = std::fs::remove_dir_all(&staging);
            return Err(NoParts::NotKept);
        }
        std::fs::rename(staging.join(part.name), &place).map_err(kept)?;
        let _ = std::fs::remove_dir_all(&staging);
        std::fs::remove_file(half).map_err(kept)?;
    } else {
        std::fs::rename(half, &place).map_err(kept)?;
    }
    std::fs::write(mark(dir, part), part.name).map_err(kept)
}

fn sum(path: &Path) -> std::io::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut block = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut block)?;
        if n == 0 {
            return Ok(hex::encode(hash.finalize()));
        }
        hash.update(&block[..n]);
    }
}

/// Takes the other ears away once they are not used: they are the largest part.
pub fn tidy(dir: &Path, ears: EarsKind) {
    let used = needed(ears);
    for kind in [EarsKind::Nemotron, EarsKind::Kroko] {
        for part in needed(kind) {
            if used.contains(&part) {
                continue;
            }
            let _ = std::fs::remove_file(mark(dir, &part));
            let _ = std::fs::remove_file(half(dir, &part));
            let _ = std::fs::remove_dir_all(dir.join(part.name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, StatusCode, header};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Serves `body`, breaking off after `most` bytes of each answer.
    async fn server(body: Vec<u8>, most: usize) -> (String, Arc<AtomicUsize>) {
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        let answer = move |headers: HeaderMap| {
            count.fetch_add(1, Ordering::SeqCst);
            let from: usize = headers
                .get(header::RANGE)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("bytes=")?.strip_suffix('-')?.parse().ok())
                .unwrap_or_default();
            let end = (from + most).min(body.len());
            let part = body[from..end].to_vec();
            async move { (StatusCode::PARTIAL_CONTENT, part) }
        };
        let app = axum::Router::new().route("/part", axum::routing::get(answer));
        let at = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/part", at.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(at, app).await });
        (url, asked)
    }

    fn part(url: String, body: &[u8]) -> Part {
        Part {
            name: "part.onnx",
            url,
            sha256: Box::leak(hex::encode(Sha256::digest(body)).into_boxed_str()),
            bytes: body.len() as u64,
            packed: false,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_download_that_breaks_off_goes_on_where_it_stopped() {
        let body: Vec<u8> = (0..10_000u32).map(|n| n as u8).collect();
        let (url, asked) = server(body.clone(), 4_000).await;
        let dir = tempfile::tempdir().unwrap();
        let parts = [part(url, &body)];
        assert!(!have(dir.path(), &parts).ready);
        fetch(dir.path(), &parts, |_| {}).await.unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), 3);
        assert_eq!(std::fs::read(dir.path().join("part.onnx")).unwrap(), body);
        let now = have(dir.path(), &parts);
        assert_eq!((now.ready, now.fetched), (true, 10_000));
        fetch(dir.path(), &parts, |_| {}).await.unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), 3, "nothing is fetched twice");
    }

    #[tokio::test(start_paused = true)]
    async fn something_else_is_not_kept() {
        let body = vec![7u8; 100];
        let (url, _) = server(vec![8u8; 100], 1_000).await;
        let dir = tempfile::tempdir().unwrap();
        let parts = [part(url, &body)];
        let got = fetch(dir.path(), &parts, |_| {}).await;
        assert_eq!(got, Err(NoParts::Wrong));
        let now = have(dir.path(), &parts);
        assert_eq!((now.ready, now.fetched), (false, 0));
        assert!(!dir.path().join("part.onnx").exists());
    }

    #[test]
    fn a_packed_part_becomes_its_folder() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("from/part.onnx");
        std::fs::create_dir_all(&from).unwrap();
        std::fs::write(from.join("a.txt"), "a").unwrap();
        let half = dir.path().join("half");
        let made = std::process::Command::new("tar")
            .arg("-cjf")
            .arg(&half)
            .arg("-C")
            .arg(dir.path().join("from"))
            .arg("part.onnx")
            .status()
            .unwrap();
        assert!(made.success());
        let part = Part {
            packed: true,
            ..part(String::new(), &std::fs::read(&half).unwrap())
        };
        std::fs::create_dir_all(dir.path().join(".whole")).unwrap();
        settle(dir.path(), &part, &half).unwrap();
        assert!(is_whole(dir.path(), &part));
        assert!(dir.path().join("part.onnx/a.txt").is_file());
        assert!(!half.exists());
    }

    #[test]
    fn the_unused_ears_go_and_the_rest_stays() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".whole")).unwrap();
        for part in needed(EarsKind::Nemotron) {
            std::fs::create_dir_all(dir.path().join(part.name)).unwrap();
            std::fs::write(mark(dir.path(), &part), "").unwrap();
        }
        tidy(dir.path(), EarsKind::Kroko);
        let left = needed(EarsKind::Nemotron);
        let left: Vec<bool> = left.iter().map(|p| is_whole(dir.path(), p)).collect();
        assert_eq!(left, [true, true, true, false]);
    }
}
