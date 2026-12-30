//! Pairing from Linux inside Windows: the block-character code in a Windows console often cannot
//! be scanned, so the code is also opened as a picture and the link put on the clipboard.

use std::io::IsTerminal;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// Windows programs started from WSL can take a few seconds the first time.
const WINDOWS_WAIT: Duration = Duration::from_secs(10);
/// `cmd.exe` complains about a Linux working folder, so it is started from the Windows drive.
const WINDOWS_DRIVE: &str = "/mnt/c";

/// The picture of the code, removed when pairing ends.
pub(crate) struct Picture(PathBuf);

impl Drop for Picture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Shows `link` on the Windows side, when this is WSL with a person at the terminal. Every step is
/// a convenience: whatever fails is left out without a word, as the terminal already has the code.
pub(crate) async fn show(link: &str) -> Option<Picture> {
    if !hq_host::on_wsl() || !std::io::stdout().is_terminal() {
        return None;
    }
    if copy(link).await {
        println!("The link is also on the Windows clipboard.");
    }
    let picture = open_picture(link).await;
    if picture.is_some() {
        println!("The code is also open as a picture in your browser: scan that one.");
    }
    println!();
    picture
}

async fn copy(link: &str) -> bool {
    let Ok(mut child) = Command::new("clip.exe")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
    else {
        return false;
    };
    let Some(mut stdin) = child.stdin.take() else {
        return false;
    };
    let done = async {
        stdin.write_all(link.as_bytes()).await.ok()?;
        drop(stdin);
        child.wait().await.ok()
    };
    matches!(
        tokio::time::timeout(WINDOWS_WAIT, done).await,
        Ok(Some(status)) if status.success()
    )
}

/// One line of output from a program run on the Windows drive.
async fn line_of(program: &str, args: &[&str]) -> Option<String> {
    let run = Command::new(program)
        .args(args)
        .current_dir(WINDOWS_DRIVE)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(WINDOWS_WAIT, run).await.ok()?.ok()?;
    let line = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !line.is_empty()).then_some(line)
}

async fn open_picture(link: &str) -> Option<Picture> {
    let temp = line_of("cmd.exe", &["/d", "/c", "echo %TEMP%"]).await?;
    let name = format!("hq-pair-{}.html", std::process::id());
    let local = PathBuf::from(line_of("wslpath", &["-u", &temp]).await?).join(&name);
    std::fs::write(&local, page(link)?).ok()?;
    let picture = Picture(local);
    // explorer.exe reports failure even when it opened the file, so only starting it counts.
    let mut explorer = Command::new("explorer.exe")
        .arg(format!("{temp}\\{name}"))
        .current_dir(WINDOWS_DRIVE)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let _ = tokio::time::timeout(WINDOWS_WAIT, explorer.wait()).await;
    Some(picture)
}

fn page(link: &str) -> Option<String> {
    let svg = hq_bridge::qr::svg(link)?;
    Some(format!(
        "<!doctype html>\n<meta charset=\"utf-8\">\n<title>HQ pairing code</title>\n\
         <body style=\"font-family:sans-serif;text-align:center;background:#fff;color:#000\">\n\
         <p>On your phone, in HQ, open Helpers and tap <b>Scan the code</b>.</p>\n\
         {svg}\n\
         <p>The code works once. Close this tab when the phone has paired.</p>\n"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_holds_the_code_as_a_picture_and_not_as_text() {
        let link = "hqpair://ticket/EXAMPLE";
        let page = page(link).unwrap();
        assert!(page.contains("<svg") && page.contains("Scan the code"));
        assert!(!page.contains(link), "the link must not be readable text");
    }
}
