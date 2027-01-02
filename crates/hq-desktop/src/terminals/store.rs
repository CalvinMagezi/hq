//! The layout on disk: `~/.hq/desktop/terminals.json`, owner-only, written whole and swapped into
//! place so a crash never leaves half a file. A file that cannot be read is set aside, not
//! overwritten, and the window starts empty.

use super::layout::Layout;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub const FILE_NAME: &str = "terminals.json";
/// Larger than any layout of 64 panes could be; anything bigger is not ours.
const MAX_BYTES: u64 = 1024 * 1024;

pub fn path_in(desktop_dir: &Path) -> PathBuf {
    desktop_dir.join(FILE_NAME)
}

/// The saved layout, repaired. A missing file is an empty layout; an unreadable one is renamed to
/// `terminals.json.bad` (replacing an older one) and also gives an empty layout.
pub fn load(path: &Path) -> Layout {
    let bytes = match fs::metadata(path) {
        Ok(meta) if meta.len() > MAX_BYTES => return set_aside(path),
        Ok(_) => fs::read(path),
        Err(_) => return Layout::default(),
    };
    let parsed = bytes
        .map_err(|e| e.to_string())
        .and_then(|b| serde_json::from_slice::<Layout>(&b).map_err(|e| e.to_string()));
    match parsed {
        Ok(mut layout) => {
            layout.repair();
            layout
        }
        Err(_) => set_aside(path),
    }
}

fn set_aside(path: &Path) -> Layout {
    let mut bad = path.as_os_str().to_owned();
    bad.push(".bad");
    let _ = fs::rename(path, bad);
    Layout::default()
}

pub fn save(path: &Path, layout: &Layout) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("no parent folder"))?;
    fs::create_dir_all(dir)?;
    let json = serde_json::to_vec_pretty(layout).map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.tmp");
    let mut file = open_private(&tmp)?;
    file.write_all(&json)?;
    file.sync_all()?;
    fs::rename(&tmp, path)
}

#[cfg(unix)]
fn open_private(path: &Path) -> std::io::Result<fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
}

#[cfg(not(unix))]
fn open_private(path: &Path) -> std::io::Result<fs::File> {
    fs::File::create(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_file_is_an_empty_layout() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(&path_in(dir.path())).spaces.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_saved_layout_comes_back_and_the_file_is_owner_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_in(&dir.path().join("desktop"));
        let mut layout = Layout::default();
        layout
            .new_space(PathBuf::from("/work/one"), None, None)
            .unwrap();
        save(&path, &layout).unwrap();
        let back = load(&path);
        assert_eq!(back.spaces.len(), 1);
        assert_eq!(back.spaces[0].folder, Path::new("/work/one"));
        #[cfg(unix)]
        {
            #[cfg(unix)]
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_broken_file_is_set_aside_not_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let path = path_in(dir.path());
        fs::write(&path, b"{ not json").unwrap();
        assert!(load(&path).spaces.is_empty());
        assert!(!path.exists());
        assert_eq!(
            fs::read(dir.path().join("terminals.json.bad")).unwrap(),
            b"{ not json"
        );
    }
}
