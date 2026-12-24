//! Keeps the log file a service manager opened for us from growing for good.
//!
//! launchd (and `hq web --detach`) hands a service its log as standard output and only ever appends:
//! one Mac's bridge log reached 58 MB in seven weeks. The service itself cannot move the file aside,
//! since launchd holds the path, so a large log is copied next to itself and emptied in place when
//! the service starts.

/// Whether these arguments start a service that owns its log. Only these may empty the file on
/// standard output: a person may append anything else (`hq search x >> found.log`) to a file of
/// their own.
pub fn is_service(args: &[String]) -> bool {
    let words = words(args);
    let word = |n: usize| words.get(n).copied();
    match (word(0), word(1)) {
        (Some("bridge" | "host"), Some("serve")) | (Some("start"), _) => true,
        // `hq web` alone or with options serves; `hq web status` prints, and so does a start that
        // leaves the serving to another process.
        (Some("web"), next) => {
            let hands_over = words.iter().any(|w| matches!(*w, "--detach" | "--json"));
            next.is_none_or(|a| a.starts_with('-')) && !hands_over
        }
        _ => false,
    }
}

/// The command and what follows it: the arguments after `hq` and its global options.
pub fn words(args: &[String]) -> Vec<&str> {
    let mut rest = args.iter().skip(1).map(String::as_str).peekable();
    while let Some(word) = rest.peek() {
        match *word {
            "--config" | "--vault" => {
                rest.next();
            }
            word if word.starts_with("--config=") || word.starts_with("--vault=") => {}
            _ => break,
        }
        rest.next();
    }
    rest.collect()
}

/// Sets aside the logs on standard output and standard error when they are large. Any failure
/// leaves the log as it was.
pub fn trim() {
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        let (out, err) = (std::io::stdout(), std::io::stderr());
        for fd in [out.as_fd(), err.as_fd()] {
            let _ = fd
                .try_clone_to_owned()
                .and_then(|fd| file::trim(&fd.into(), file::MAX_BYTES, file::KEEP_BYTES));
        }
    }
}

#[cfg(unix)]
mod file {
    use std::fs::File;
    use std::io::{self, Read, Seek, SeekFrom, Write};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};

    /// Above this a log is set aside at start.
    pub const MAX_BYTES: u64 = 8 * 1024 * 1024;
    /// How much of its end is kept in the older copy.
    pub const KEEP_BYTES: u64 = 2 * 1024 * 1024;

    pub fn trim(log: &File, max: u64, keep: u64) -> io::Result<()> {
        let meta = log.metadata()?;
        if !meta.is_file() || meta.len() <= max {
            return Ok(());
        }
        let path = path_of(log)?;
        if path.extension().is_none_or(|e| e != "log") {
            return Ok(());
        }
        let mut from = File::open(&path)?;
        from.seek(SeekFrom::Start(meta.len() - keep.min(meta.len())))?;
        let mut tail = Vec::new();
        from.take(keep).read_to_end(&mut tail)?;
        // From the first whole line.
        let start = tail.iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
        // Made anew, so it is as private as the log itself.
        let older = older_copy(&path);
        match std::fs::remove_file(&older) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        File::options()
            .write(true)
            .create_new(true)
            .mode(meta.mode() & 0o777)
            .open(&older)?
            .write_all(&tail[start..])?;
        log.set_len(0)?;
        // For a log not opened for append: the next line goes at the start, not after a hole.
        (&*log).seek(SeekFrom::Start(0))?;
        Ok(())
    }

    /// `bridge.log` becomes `bridge.log.1`, as the desktop app names the logs it sets aside.
    pub fn older_copy(path: &Path) -> PathBuf {
        let mut name = path.as_os_str().to_owned();
        name.push(".1");
        PathBuf::from(name)
    }

    #[cfg(target_os = "macos")]
    fn path_of(file: &File) -> io::Result<PathBuf> {
        use std::os::unix::ffi::OsStringExt;
        let path = rustix::fs::getpath(file)?;
        Ok(std::ffi::OsString::from_vec(path.into_bytes()).into())
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    fn path_of(file: &File) -> io::Result<PathBuf> {
        use std::os::fd::AsRawFd;
        std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
    fn path_of(_file: &File) -> io::Result<PathBuf> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::file::{older_copy, trim};
    use super::*;
    use std::fs::File;
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;

    fn args(line: &str) -> Vec<String> {
        line.split(' ').map(str::to_string).collect()
    }

    #[test]
    fn only_a_service_empties_the_file_on_its_standard_output() {
        for yes in [
            "hq bridge serve --relay none",
            "hq host serve",
            "hq start all",
            "hq web",
            "hq web --port 5678",
            "hq --config /a/b.yaml start all",
            "hq --vault=/v web",
        ] {
            assert!(is_service(&args(yes)), "{yes}");
        }
        for no in [
            "hq",
            "hq search x",
            "hq bridge peers",
            "hq web status",
            "hq web --detach",
            "hq web --json",
        ] {
            assert!(!is_service(&args(no)), "{no}");
        }
    }

    #[test]
    fn a_large_log_keeps_its_last_lines_beside_it_and_goes_on_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bridge.log");
        let mut log = File::options()
            .create(true)
            .append(true)
            .open(&path)
            .unwrap();
        for n in 0..100 {
            writeln!(log, "line {n}").unwrap();
        }
        trim(&log, 10_000, 50).unwrap();
        assert!(!older_copy(&path).exists(), "small enough to stay");

        let private = std::fs::Permissions::from_mode(0o600);
        std::fs::set_permissions(&path, private).unwrap();
        trim(&log, 100, 50).unwrap();
        let mode = older_copy(&path).metadata().unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "as private as the log");
        let older = std::fs::read_to_string(older_copy(&path)).unwrap();
        assert!(older.starts_with("line ") && older.ends_with("line 99\n"));
        assert!(older.len() <= 50);
        writeln!(log, "after").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "after\n");
    }

    #[test]
    fn a_file_that_is_not_a_log_is_never_emptied() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        std::fs::write(&path, "x".repeat(500)).unwrap();
        let file = File::options().append(true).open(&path).unwrap();
        trim(&file, 100, 50).unwrap();
        assert_eq!(std::fs::read(&path).unwrap().len(), 500);
    }
}
