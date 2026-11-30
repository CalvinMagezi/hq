//! Opens a pack directory and reads its one file. On unix the directory is opened once without
//! following links and everything after is relative to that descriptor, so nothing can be swapped
//! between a check and a read.

use std::path::Path;

use crate::validate::{Problem, cut};
use crate::{MANIFEST, MAX_MANIFEST_BYTES};

/// A pack path must end in a plain name: no trailing slash, `.` or `..`.
fn ends_in_a_name(dir: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let last = dir.as_os_str().as_bytes().rsplit(|b| *b == b'/').next();
        !matches!(last, None | Some(b"" | b"." | b".."))
    }
    #[cfg(not(unix))]
    {
        matches!(
            dir.components().next_back(),
            Some(std::path::Component::Normal(_))
        )
    }
}

/// Check the directory and read `pack.yaml`. Every directory problem is returned together.
pub fn read_pack(dir: &Path) -> Result<Vec<u8>, Vec<Problem>> {
    if !ends_in_a_name(dir) {
        return Err(vec![Problem::NotADirectory]);
    }
    imp::read_pack(dir)
}

#[cfg(unix)]
mod imp {
    use std::ffi::{CStr, CString};
    use std::fs::File;
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    use super::{MANIFEST, MAX_MANIFEST_BYTES, Problem, cut};

    const MAX_ENTRIES: usize = 10_000;

    fn io(e: &std::io::Error) -> Problem {
        Problem::Io(e.kind().to_string())
    }

    fn is_symlink(path: &CStr) -> bool {
        // SAFETY: `path` is a valid C string and `st` is written by lstat before it is read.
        unsafe {
            let mut st: libc::stat = std::mem::zeroed();
            libc::lstat(path.as_ptr(), &mut st) == 0 && st.st_mode & libc::S_IFMT == libc::S_IFLNK
        }
    }

    fn open_dir(path: &Path) -> Result<OwnedFd, Problem> {
        let c = CString::new(path.as_os_str().as_bytes()).map_err(|_| Problem::NotADirectory)?;
        let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        // SAFETY: `c` is a valid C string; a non-negative result is a descriptor we now own.
        let fd = unsafe { libc::open(c.as_ptr(), flags) };
        if fd >= 0 {
            // SAFETY: `fd` was just opened and nothing else owns it.
            return Ok(unsafe { OwnedFd::from_raw_fd(fd) });
        }
        let err = std::io::Error::last_os_error();
        Err(match err.raw_os_error() {
            Some(libc::ELOOP) => Problem::Symlink("the pack directory".into()),
            Some(libc::ENOTDIR) if is_symlink(&c) => Problem::Symlink("the pack directory".into()),
            Some(libc::ENOTDIR | libc::ENOENT) => Problem::NotADirectory,
            _ => io(&err),
        })
    }

    fn fstat(fd: i32) -> Result<libc::stat, Problem> {
        // SAFETY: `st` is fully written by a successful fstat.
        unsafe {
            let mut st: libc::stat = std::mem::zeroed();
            if libc::fstat(fd, &mut st) != 0 {
                return Err(io(&std::io::Error::last_os_error()));
            }
            Ok(st)
        }
    }

    /// Writable by group or others, or owned by someone other than this user (root is trusted).
    fn trust_problem(st: &libc::stat, what: &str) -> Option<Problem> {
        if st.st_mode & 0o022 != 0 {
            return Some(Problem::GroupOrWorldWritable(what.into()));
        }
        // SAFETY: geteuid has no preconditions.
        let me = unsafe { libc::geteuid() };
        (st.st_uid != me && st.st_uid != 0).then(|| Problem::WrongOwner(what.into()))
    }

    type Entries = Vec<(Vec<u8>, Option<libc::mode_t>)>;

    /// Entry names of the directory, not `.` and `..`, each with its lstat file type.
    fn list(dir: &OwnedFd) -> Result<Entries, Problem> {
        // SAFETY: fdopendir takes over the duplicate; closedir below releases it and the stream.
        let stream = unsafe {
            let dup = libc::dup(dir.as_raw_fd());
            if dup < 0 {
                return Err(io(&std::io::Error::last_os_error()));
            }
            let s = libc::fdopendir(dup);
            if s.is_null() {
                let e = std::io::Error::last_os_error();
                libc::close(dup);
                return Err(io(&e));
            }
            s
        };
        let mut out = Vec::new();
        // SAFETY: readdir's entry is valid until the next call and is copied before then.
        unsafe {
            while out.len() < MAX_ENTRIES {
                let ent = libc::readdir(stream);
                if ent.is_null() {
                    break;
                }
                let name = CStr::from_ptr((*ent).d_name.as_ptr());
                if matches!(name.to_bytes(), b"." | b"..") {
                    continue;
                }
                let mut st: libc::stat = std::mem::zeroed();
                let flag = libc::AT_SYMLINK_NOFOLLOW;
                let ok = libc::fstatat(dir.as_raw_fd(), name.as_ptr(), &mut st, flag) == 0;
                out.push((
                    name.to_bytes().to_vec(),
                    ok.then_some(st.st_mode & libc::S_IFMT),
                ));
            }
            libc::closedir(stream);
        }
        Ok(out)
    }

    fn open_manifest(dir: &OwnedFd) -> Result<File, Problem> {
        let name = CString::new(MANIFEST).expect("no nul in the manifest name");
        let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC;
        // SAFETY: valid descriptor and C string; a non-negative result is a descriptor we own.
        let fd = unsafe { libc::openat(dir.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            let err = std::io::Error::last_os_error();
            return Err(if err.raw_os_error() == Some(libc::ELOOP) {
                Problem::Symlink(MANIFEST.into())
            } else {
                io(&err)
            });
        }
        // SAFETY: `fd` was just opened and nothing else owns it.
        Ok(unsafe { File::from_raw_fd(fd) })
    }

    pub fn read_pack(path: &Path) -> Result<Vec<u8>, Vec<Problem>> {
        let dir = open_dir(path).map_err(|p| vec![p])?;
        let dst = fstat(dir.as_raw_fd()).map_err(|p| vec![p])?;
        if let Some(p) = trust_problem(&dst, "the pack directory") {
            return Err(vec![p]);
        }

        let mut problems = Vec::new();
        let mut has_manifest = false;
        for (name, mode) in list(&dir).map_err(|p| vec![p])? {
            let shown = cut(&String::from_utf8_lossy(&name), 60);
            match mode {
                Some(libc::S_IFLNK) => problems.push(Problem::Symlink(shown)),
                Some(libc::S_IFREG) if name == MANIFEST.as_bytes() => has_manifest = true,
                _ => problems.push(Problem::ExtraEntry(shown)),
            }
        }
        if !has_manifest
            && !problems
                .iter()
                .any(|p| matches!(p, Problem::Symlink(n) if n == MANIFEST))
        {
            problems.push(Problem::MissingManifest);
        }
        if !problems.is_empty() {
            return Err(problems);
        }

        let file = open_manifest(&dir).map_err(|p| vec![p])?;
        let st = fstat(file.as_raw_fd()).map_err(|p| vec![p])?;
        if st.st_mode & libc::S_IFMT != libc::S_IFREG {
            return Err(vec![Problem::ExtraEntry(MANIFEST.into())]);
        }
        if let Some(p) = trust_problem(&st, MANIFEST) {
            return Err(vec![p]);
        }
        if st.st_nlink != 1 {
            return Err(vec![Problem::HardLinked]);
        }
        let len = u64::try_from(st.st_size).unwrap_or(0);
        if len > MAX_MANIFEST_BYTES {
            return Err(vec![Problem::TooLarge(len)]);
        }
        let mut buf = Vec::new();
        file.take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| vec![io(&e)])?;
        if buf.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(vec![Problem::TooLarge(buf.len() as u64)]);
        }
        Ok(buf)
    }
}

#[cfg(not(unix))]
mod imp {
    use std::fs;
    use std::io::Read;
    use std::path::Path;

    use super::{MANIFEST, MAX_MANIFEST_BYTES, Problem, cut};

    pub fn read_pack(dir: &Path) -> Result<Vec<u8>, Vec<Problem>> {
        let io = |e: std::io::Error| vec![Problem::Io(e.kind().to_string())];
        let meta = fs::symlink_metadata(dir).map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                vec![Problem::NotADirectory]
            } else {
                io(e)
            }
        })?;
        if meta.file_type().is_symlink() {
            return Err(vec![Problem::Symlink("the pack directory".into())]);
        }
        if !meta.is_dir() {
            return Err(vec![Problem::NotADirectory]);
        }
        let mut problems = Vec::new();
        let mut has_manifest = false;
        for entry in fs::read_dir(dir).map_err(io)?.take(10_000) {
            let Ok(entry) = entry else {
                problems.push(Problem::Io("directory entry".into()));
                continue;
            };
            let name = entry.file_name().to_string_lossy().into_owned();
            match entry.path().symlink_metadata().map(|m| m.file_type()) {
                Ok(k) if k.is_symlink() => problems.push(Problem::Symlink(cut(&name, 60))),
                Ok(k) if name == MANIFEST && k.is_file() => has_manifest = true,
                _ => problems.push(Problem::ExtraEntry(cut(&name, 60))),
            }
        }
        if !has_manifest {
            problems.push(Problem::MissingManifest);
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let file = fs::File::open(dir.join(MANIFEST)).map_err(io)?;
        let mut buf = Vec::new();
        file.take(MAX_MANIFEST_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(io)?;
        if buf.len() as u64 > MAX_MANIFEST_BYTES {
            return Err(vec![Problem::TooLarge(buf.len() as u64)]);
        }
        Ok(buf)
    }
}
