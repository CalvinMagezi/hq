//! Safe loading of the images a note refers to.
//!
//! Every writer that embeds pictures goes through [`AssetLoader`], so the rules
//! live in one place: only files below the asset root, only known image types,
//! a size cap, and never anything remote or inline.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "svg", "webp"];
const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;

#[derive(Debug, Clone)]
pub(crate) struct Asset {
    /// Generated, collision-free file name such as `asset0.png`.
    pub name: String,
    pub ext: String,
    pub bytes: Vec<u8>,
}

impl Asset {
    pub fn mime(&self) -> &'static str {
        match self.ext.as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "gif" => "image/gif",
            "svg" => "image/svg+xml",
            "webp" => "image/webp",
            _ => "application/octet-stream",
        }
    }
}

pub(crate) struct AssetLoader {
    root: Option<PathBuf>,
    assets: Vec<Asset>,
    by_path: HashMap<PathBuf, usize>,
}

impl AssetLoader {
    /// With `root` of `None` no image is ever read.
    pub fn new(root: Option<&Path>) -> Self {
        AssetLoader {
            root: root.and_then(|r| r.canonicalize().ok()),
            assets: Vec::new(),
            by_path: HashMap::new(),
        }
    }

    /// Load the image `src` names, or `None` when it must not be embedded.
    pub fn load(&mut self, src: &str) -> Option<&Asset> {
        let index = self.load_index(src)?;
        self.assets.get(index)
    }

    fn load_index(&mut self, src: &str) -> Option<usize> {
        if src.contains("://") || src.starts_with("data:") {
            return None;
        }
        let root = self.root.as_ref()?;
        let path = Path::new(src);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            root.join(path)
        };
        let path = path.canonicalize().ok()?;
        if !hq_convert::vault_guard::readable_in_vault(root, &path) {
            return None;
        }
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if !IMAGE_EXTS.contains(&ext.as_str()) {
            return None;
        }
        if let Some(&i) = self.by_path.get(&path) {
            return Some(i);
        }
        if std::fs::metadata(&path).ok()?.len() > MAX_IMAGE_BYTES {
            return None;
        }
        let bytes = std::fs::read(&path).ok()?;
        let index = self.assets.len();
        self.assets.push(Asset {
            name: format!("asset{index}.{ext}"),
            ext,
            bytes,
        });
        self.by_path.insert(path, index);
        Some(index)
    }

    pub fn into_assets(self) -> Vec<Asset> {
        self.assets
    }
}

#[cfg(test)]
mod private_folder_tests {
    use super::*;

    fn vault_with_secrets() -> tempfile::TempDir {
        let v = tempfile::tempdir().unwrap();
        for d in [
            "_data",
            "_system",
            "_threads",
            "_trash",
            ".git",
            "Notebooks/.hid",
            "_media/cas",
            "Notebooks/_data",
        ] {
            std::fs::create_dir_all(v.path().join(d)).unwrap();
            std::fs::write(v.path().join(d).join("s.png"), b"png").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(
            v.path().join("_data/s.png"),
            v.path().join("Notebooks/link.png"),
        )
        .unwrap();
        v
    }

    #[test]
    fn pictures_in_private_or_dot_folders_are_refused() {
        let v = vault_with_secrets();
        let mut l = AssetLoader::new(Some(v.path()));
        let abs = v.path().join("_system/s.png").display().to_string();
        let file_url_like = v.path().join("_threads/s.png").display().to_string();
        let mut srcs = vec![
            "_data/s.png",
            "./_data/s.png",
            "_data//s.png",
            "Notebooks/../_data/s.png",
            "_DATA/s.png",
            "_System/s.png",
            "_trash/s.png",
            ".git/s.png",
            "Notebooks/.hid/s.png",
            "Notebooks/_data/s.png",
            &abs,
            &file_url_like,
        ];
        #[cfg(unix)]
        srcs.push("Notebooks/link.png");
        for s in srcs {
            assert!(l.load(s).is_none(), "{s}");
        }
        assert!(l.load("_media/cas/s.png").is_some());
    }
}
