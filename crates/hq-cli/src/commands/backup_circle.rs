//! `hq backup pull --circle`: the newest copy also goes into the owner's Kibiina circle, so the
//! other devices in it hold it too. The file is the sealed backup as it is, and the key never goes
//! with it. See `docs/BACKUP.md`, "A copy in your Kibiina circle".

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use hq_tools::kibiina_circle::copies::{self, Copying, Place};

/// The folder beside the pulled copies that is kept in the circle. Nothing else goes in it.
const FOLDER: &str = "circle";
/// The one file in it. Kibiina keeps versions of a file by its name, so one name lets
/// `kibiina sweep` free the old copies; a new name every time would keep them all.
const KEPT: &str = "hq-backup/hq-latest.hqbak";
const PARTIAL: &str = ".circle.partial";
/// A first copy of a big vault over a poor link can take hours.
const TIMEOUT: Duration = Duration::from_secs(6 * 60 * 60);
const DAY_SECS: u64 = 24 * 60 * 60;
/// How much of what `kibiina` said is quoted when it fails.
const ERROR_LINES: usize = 3;

/// The `kibiina` program: the one named, else the first found on `PATH` or where its installer
/// and `cargo install` put it. A login job has a short `PATH`, so the home folders matter.
pub(crate) fn find(named: Option<&Path>, home: Option<&Path>) -> Result<PathBuf> {
    if let Some(file) = named {
        let file = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
        if !file.is_file() {
            bail!("there is no kibiina at {}", file.display());
        }
        return Ok(file);
    }
    let name = format!("kibiina{}", std::env::consts::EXE_SUFFIX);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let usual = home.into_iter().flat_map(|h| {
        [".local/bin", ".cargo/bin", "bin"]
            .iter()
            .map(|d| h.join(d))
    });
    let system = ["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from);
    std::env::split_paths(&path)
        .filter(|d| d.is_absolute())
        .chain(usual)
        .chain(system)
        .map(|d| d.join(&name))
        .find(|f| f.is_file())
        .context(
            "kibiina is not installed here (see github.com/CalvinMagezi/kibiina), \
             or name it with --kibiina <file>",
        )
}

/// Puts the newest copy in the circle's folder and sends it. A newer copy replaces the one there
/// only when it is `every_days` days newer, since each copy travels whole.
pub(crate) async fn keep(
    kibiina: &Path,
    pull_dir: &Path,
    newest: &Path,
    every_days: u64,
) -> Result<String> {
    let folder = pull_dir.join(FOLDER);
    let kept = folder.join(KEPT);
    let current = place(pull_dir, newest, &kept, every_days)
        .with_context(|| format!("could not put the copy in {}", folder.display()))?;

    let folder = folder.to_string_lossy().into_owned();
    let said = run(kibiina, &["keep", &folder]).await?;
    if let Some(line) = said
        .lines()
        .find(|l| l.trim_start().starts_with("left out:"))
    {
        bail!("kibiina did not keep the copy: {}", line.trim());
    }
    run(kibiina, &["sync"]).await?;
    // `sync` ends well when a keeper had no room, or when one of two places did not answer, so
    // what arrived is asked for separately. A build that cannot say leaves it unknown.
    let arrived = run(kibiina, &["status", "--json", "--probe"])
        .await
        .ok()
        .and_then(|said| copies::places(&said));
    // Gives back the space of sealed pieces the shared place holds by now. A failure costs only
    // disk, and the next run tries again.
    if let Err(e) = run(kibiina, &["tidy"]).await {
        eprintln!("{e:#}");
    }
    let which = if current {
        "this copy"
    } else {
        "an earlier copy"
    };
    let mut said = match arrived {
        Some(places) => {
            if !places.iter().any(|p| p.copying() == Copying::UpToDate) {
                bail!("the copy is not in your circle: {}", why_not(&places));
            }
            format!("Your circle has {which}.")
        }
        None => format!(
            "Sent {which} to your circle, but this Kibiina cannot say whether it arrived. Update it."
        ),
    };
    if !current {
        said.push_str(&format!(
            " A newer one goes in when it is {every_days} days newer."
        ));
    }
    Ok(said)
}

fn why_not(places: &[Place]) -> String {
    let why: Vec<String> = places
        .iter()
        .map(|p| match (p.copying(), &p.why) {
            (Copying::Unreachable, Some(why)) => format!("{} did not answer ({why})", p.name()),
            (Copying::Unreachable, None) => format!("{} did not answer", p.name()),
            _ => format!("{} does not have all of it yet", p.name()),
        })
        .collect();
    if why.is_empty() {
        "it has no keeper or shared folder, so the copy is only on this computer".into()
    } else {
        why.join("; ")
    }
}

/// Makes `kept` the newest copy when it is due. True when `kept` is now that copy.
fn place(pull_dir: &Path, newest: &Path, kept: &Path, every_days: u64) -> Result<bool> {
    let new = std::fs::metadata(newest)?;
    let written = new.modified()?;
    if let Ok(old) = std::fs::metadata(kept) {
        let old_written = old.modified()?;
        if old_written == written && old.len() == new.len() {
            return Ok(true);
        }
        if !due(old_written, written, every_days) {
            return Ok(false);
        }
    }
    let parent = kept.parent().context("the copy needs a folder")?;
    super::backup_pull::ensure_private_dir(parent)?;
    let partial = pull_dir.join(PARTIAL);
    let _ = std::fs::remove_file(&partial);
    // A second name for the same file takes no room; a disk that cannot gets a copy.
    if std::fs::hard_link(newest, &partial).is_err() {
        std::fs::copy(newest, &partial)?;
        if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&partial) {
            file.set_modified(written)?;
        }
    }
    std::fs::rename(&partial, kept)?;
    Ok(true)
}

fn due(old: SystemTime, new: SystemTime, every_days: u64) -> bool {
    new.duration_since(old)
        .is_ok_and(|gap| !gap.is_zero() && gap.as_secs() >= every_days.saturating_mul(DAY_SECS))
}

async fn run(kibiina: &Path, args: &[&str]) -> Result<String> {
    let command = args.first().copied().unwrap_or_default();
    let child = tokio::process::Command::new(kibiina)
        .args(args)
        // Nothing here may stop to ask a question.
        .stdin(Stdio::null())
        .kill_on_drop(true)
        .output();
    let out = tokio::time::timeout(TIMEOUT, child)
        .await
        .with_context(|| format!("`kibiina {command}` took too long"))?
        .with_context(|| format!("could not run {}", kibiina.display()))?;
    if !out.status.success() {
        let said = String::from_utf8_lossy(&out.stderr);
        let lines: Vec<&str> = said.lines().filter(|l| !l.trim().is_empty()).collect();
        let last = lines[lines.len().saturating_sub(ERROR_LINES)..].join(" ");
        bail!("`kibiina {command}` failed: {last}");
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn written(dir: &Path, name: &str, body: &str, day: u64) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, body).unwrap();
        let at = UNIX_EPOCH + Duration::from_secs(1_700_000_000 + day * DAY_SECS);
        std::fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(at)
            .unwrap();
        path
    }

    #[test]
    fn a_newer_copy_goes_in_only_when_it_is_old_enough_apart() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let kept = dir.join(FOLDER).join(KEPT);

        let first = written(dir, "first", "one", 0);
        assert!(place(dir, &first, &kept, 7).unwrap());
        assert!(place(dir, &first, &kept, 7).unwrap(), "the same copy again");

        let next_day = written(dir, "next-day", "two", 1);
        assert!(!place(dir, &next_day, &kept, 7).unwrap());
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "one");

        let next_week = written(dir, "next-week", "three", 7);
        assert!(place(dir, &next_week, &kept, 7).unwrap());
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "three");
        assert!(!dir.join(PARTIAL).exists());
        // Pruning the pulled copy leaves the circle's copy where it is.
        std::fs::remove_file(&next_week).unwrap();
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "three");
    }

    #[test]
    fn an_older_copy_never_replaces_a_newer_one() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let kept = dir.join(FOLDER).join(KEPT);
        assert!(place(dir, &written(dir, "new", "new", 9), &kept, 0).unwrap());
        assert!(!place(dir, &written(dir, "old", "old", 2), &kept, 0).unwrap());
        assert_eq!(std::fs::read_to_string(&kept).unwrap(), "new");
    }

    #[test]
    fn a_named_program_that_is_not_there_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let missing = dir.path().join("kibiina");
        assert!(find(Some(&missing), None).is_err());
        std::fs::write(&missing, "").unwrap();
        assert_eq!(find(Some(&missing), None).unwrap(), missing);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn it_keeps_the_folder_sends_it_and_says_when_that_fails() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let log = dir.join("asked");
        let fake = dir.join("kibiina");
        let script = |body: &str| {
            std::fs::write(
                &fake,
                format!("#!/bin/sh\necho \"$@\" >> {}\n{body}\n", log.display()),
            )
            .unwrap();
            std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
        };
        let newest = written(dir, "backup", "sealed", 0);

        let places = |copies: &str| {
            format!(
                r#"case $1 in status) echo '{{"v":1,"circle":true,"copies":[{copies}]}}';; esac"#
            )
        };
        let there = r#"{"route":"folder","reach":"ok","waiting_pieces":0,"sent_ms":1}"#;
        script(&places(there));
        let said = keep(&fake, dir, &newest, 7).await.unwrap();
        assert_eq!(said, "Your circle has this copy.");
        let asked = std::fs::read_to_string(&log).unwrap();
        let asked: Vec<&str> = asked.lines().collect();
        assert_eq!(
            asked,
            [
                &format!("keep {}", dir.join(FOLDER).display()),
                "sync",
                "status --json --probe",
                "tidy"
            ]
        );

        script("case $1 in sync) echo 'the hub is out of reach' >&2; exit 1;; esac");
        let why = keep(&fake, dir, &newest, 7).await.unwrap_err().to_string();
        assert!(
            why.contains("kibiina sync") && why.contains("out of reach"),
            "{why}"
        );

        script("case $1 in keep) echo '  left out: hq-latest.hqbak (too big)';; esac");
        let why = keep(&fake, dir, &newest, 7).await.unwrap_err().to_string();
        assert!(why.contains("too big"), "{why}");

        // `sync` ended well and the copy is still only here.
        for (copies, expected) in [
            ("", "no keeper or shared folder"),
            (
                r#"{"route":"hub","reach":"ok","waiting_pieces":3,"held_back_pieces":3,"sent_ms":1}"#,
                "does not have all of it",
            ),
            (
                r#"{"route":"folder","reach":"unreachable","why":"the folder is not there"}"#,
                "the folder is not there",
            ),
        ] {
            script(&places(copies));
            let why = keep(&fake, dir, &newest, 7).await.unwrap_err().to_string();
            assert!(why.contains(expected), "{why}");
        }

        // An older build says nothing about it, so nothing is claimed.
        script("case $1 in status) echo 'kibiina: unknown option --probe' >&2; exit 64;; esac");
        let said = keep(&fake, dir, &newest, 7).await.unwrap();
        assert!(said.contains("cannot say whether it arrived"), "{said}");
    }

    /// Two devices on a real circle: what one keeps, the other fetches byte for byte.
    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "needs the kibiina program: HQ_TEST_KIBIINA=<path> cargo test -p hq-cli --bin hq -- --ignored real_kibiina"]
    async fn a_real_kibiina_carries_the_copy_to_a_second_device() {
        let Some(program) = std::env::var_os("HQ_TEST_KIBIINA").map(PathBuf::from) else {
            panic!("set HQ_TEST_KIBIINA to the kibiina program");
        };
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let kibiina = |home: &str, args: &[&str]| {
            let out = std::process::Command::new(&program)
                .args(args)
                .arg("--home")
                .arg(dir.join(home))
                .stdin(Stdio::null())
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{args:?}: {said}");
        };
        let shared = dir.join("shared").to_string_lossy().into_owned();
        let (asked, invited) = (dir.join("request"), dir.join("invite"));
        kibiina("one", &["init", "test", "--folder", &shared]);
        kibiina(
            "two",
            &[
                "request",
                "--label",
                "two",
                "--out",
                asked.to_str().unwrap(),
            ],
        );
        let code = format!("@{}", asked.display());
        kibiina(
            "one",
            &["invite", &code, "--yes", "--out", invited.to_str().unwrap()],
        );
        let code = format!("@{}", invited.display());
        kibiina("two", &["join", &code, "--folder", &shared]);

        // `keep` uses the default home, so the program is wrapped to name the first device's.
        let wrapped = dir.join("kibiina-one");
        std::fs::write(
            &wrapped,
            format!(
                "#!/bin/sh\nexec '{}' \"$@\" --home '{}'\n",
                program.display(),
                dir.join("one").display()
            ),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&wrapped, std::fs::Permissions::from_mode(0o755)).unwrap();

        let body = "sealed bytes ".repeat(10_000);
        let newest = written(dir, "backup", &body, 0);
        keep(&wrapped, dir, &newest, 7).await.unwrap();

        // The shared folder goes away: the next run says so and makes nothing in its place.
        let away = dir.join("away");
        std::fs::rename(&shared, &away).unwrap();
        let newer = written(dir, "newer", "newer sealed bytes", 30);
        let why = keep(&wrapped, dir, &newer, 7)
            .await
            .unwrap_err()
            .to_string();
        assert!(why.contains("not there"), "{why}");
        assert!(!Path::new(&shared).exists());
        std::fs::rename(&away, &shared).unwrap();
        // Plugged in again, the same run finishes the job.
        let said = keep(&wrapped, dir, &newer, 7).await.unwrap();
        assert_eq!(said, "Your circle has this copy.");
        let body = "newer sealed bytes";

        let got = dir.join("got");
        kibiina("two", &["sync"]);
        kibiina("two", &["fetch", got.to_str().unwrap(), "--yes"]);
        assert_eq!(std::fs::read_to_string(got.join(KEPT)).unwrap(), body);
    }
}
