//! The release build's side: `repack` before signing, `diff` between two signed releases.

use std::process::ExitCode;

use anyhow::{Context, Result, bail, ensure};

fn read(path: &str) -> Result<Vec<u8>> {
    std::fs::read(path).with_context(|| format!("reading {path}"))
}

fn run(args: &[String]) -> Result<()> {
    match args {
        [cmd, input, output] if cmd == "repack" => {
            let out = hq_apkpatch::repack(&read(input)?)?;
            std::fs::write(output, out)?;
        }
        [cmd, old, new, output] if cmd == "diff" => {
            let (old, new) = (read(old)?, read(new)?);
            let patch = hq_apkpatch::make(&old, &new)?;
            // A patch is only published when it gives the signed file back.
            let mut back = Vec::new();
            hq_apkpatch::apply(&old, &patch, &mut back)?;
            ensure!(back == new, "the patch does not rebuild the APK");
            std::fs::write(output, patch)?;
        }
        _ => bail!("usage: hq-apkpatch repack IN OUT | diff OLD NEW OUT"),
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hq-apkpatch: {e:#}");
            ExitCode::FAILURE
        }
    }
}
