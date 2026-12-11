//! A map of a fetched checkout for the model that has to split reading it: what is worth reading,
//! how much of it, and where. A whole repository does not fit a context window (this repository's
//! readable text is about 10 million tokens), so the map is what lets one agent hand each reader a
//! slice and say which slices it skipped. It comes from the base record the fetch already wrote:
//! no second walk of the disk, no file opened.

use serde_json::{Value, json};

use super::tarball::BaseFile;

/// Bytes in a token for source text, close enough to size a slice (providers differ by a third).
const BYTES_PER_TOKEN: u64 = 4;
/// Areas listed. The rest are added up as one line, so the reply stays about 1.5 KB.
const MAX_AREAS: usize = 24;
/// A folder holding more than this share of the readable bytes is split one level further.
const SPLIT_ABOVE_PERCENT: u64 = 12;
/// How deep a folder is split, counting the top level as one.
const MAX_DEPTH: usize = 3;
/// Files too big to be read as text by a person or a model in one go are left out of the count.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// Pictures, audio, video, fonts, archives and compiled files, and the machine-written lists that
/// only repeat what the manifests say. Nothing here helps someone reading to understand.
const NOT_READ: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "ico", "icns", "bmp", "svg", "mp4", "mov", "webm", "mp3",
    "wav", "ogg", "m4a", "pdf", "zip", "gz", "tgz", "xz", "bz2", "7z", "jar", "aar", "apk", "so",
    "dylib", "dll", "a", "o", "wasm", "ttf", "otf", "woff", "woff2", "eot", "onnx", "bin", "lock",
    "map",
];
const NOT_READ_NAMES: &[&str] = &["package-lock.json", "Cargo.lock", "bun.lockb", "bun.lock"];

fn is_read(file: &BaseFile) -> bool {
    if file.size == 0 || file.size > MAX_FILE_BYTES {
        return false;
    }
    let name = file.path.rsplit('/').next().unwrap_or(&file.path);
    if NOT_READ_NAMES.contains(&name) || name.ends_with(".min.js") {
        return false;
    }
    match name.rsplit_once('.') {
        Some((_, ext)) => !NOT_READ.contains(&ext.to_ascii_lowercase().as_str()),
        None => true,
    }
}

#[derive(Default, Clone, Copy)]
struct Total {
    files: u64,
    bytes: u64,
}

/// The folder a file sits in, cut to `depth` parts; files at the root are `.`.
fn folder_of(path: &str, depth: usize) -> String {
    let mut parts: Vec<&str> = path.split('/').collect();
    parts.pop();
    parts.truncate(depth);
    match parts.is_empty() {
        true => ".".to_string(),
        false => parts.join("/"),
    }
}

/// Each readable folder with its file count and size, big folders split into their children.
/// Largest first, at most [`MAX_AREAS`] lines and a final `others` line for the rest.
pub(super) fn describe(files: &[BaseFile]) -> Value {
    let read: Vec<&BaseFile> = files.iter().filter(|f| is_read(f)).collect();
    let total_bytes: u64 = read.iter().map(|f| f.size).sum();
    let mut areas: Vec<(String, Total)> = Vec::new();
    split(&read, 1, total_bytes, &mut areas);
    areas.sort_by(|a, b| b.1.bytes.cmp(&a.1.bytes).then_with(|| a.0.cmp(&b.0)));
    let rest = areas.split_off(areas.len().min(MAX_AREAS));
    let mut lines: Vec<Value> = areas.iter().map(|(path, t)| line(path, *t)).collect();
    if !rest.is_empty() {
        let mut others = Total::default();
        for (_, t) in &rest {
            others.files += t.files;
            others.bytes += t.bytes;
        }
        lines.push(line(&format!("(others: {} folders)", rest.len()), others));
    }
    json!({
        "readable_files": read.len(),
        "readable_mb": round1(total_bytes as f64 / 1e6),
        "approx_tokens_million": round1(total_bytes as f64 / BYTES_PER_TOKEN as f64 / 1e6),
        "left_out": files.len() - read.len(),
        "areas": lines,
    })
}

fn round1(n: f64) -> f64 {
    (n * 10.0).round() / 10.0
}

/// One short line per area: the reply is read by a model and sits in its context, so it is plain
/// text, not an object per folder (which doubles the size once printed).
fn line(path: &str, t: Total) -> Value {
    json!(format!(
        "{path}: {} files, {} KB",
        t.files,
        t.bytes.div_ceil(1000)
    ))
}

/// Groups `files` by folder at `depth`, and splits again any group over the share limit.
fn split(files: &[&BaseFile], depth: usize, total_bytes: u64, out: &mut Vec<(String, Total)>) {
    let mut groups: Vec<(String, Vec<&BaseFile>)> = Vec::new();
    for file in files {
        let key = folder_of(&file.path, depth);
        match groups.iter_mut().find(|(k, _)| *k == key) {
            Some((_, members)) => members.push(file),
            None => groups.push((key, vec![file])),
        }
    }
    for (key, members) in groups {
        let bytes: u64 = members.iter().map(|f| f.size).sum();
        let deeper = members
            .iter()
            .filter(|f| folder_of(&f.path, depth + 1).len() > key.len() && key != ".")
            .count();
        let big = bytes * 100 > total_bytes * SPLIT_ABOVE_PERCENT;
        if big && depth < MAX_DEPTH && deeper > 0 {
            // Files that sit directly in this folder stay under its own name.
            let (direct, nested): (Vec<&BaseFile>, Vec<&BaseFile>) = members
                .iter()
                .partition(|f| folder_of(&f.path, depth + 1) == key);
            if !direct.is_empty() {
                out.push((
                    key.clone(),
                    Total {
                        files: direct.len() as u64,
                        bytes: direct.iter().map(|f| f.size).sum(),
                    },
                ));
            }
            split(&nested, depth + 1, total_bytes, out);
        } else {
            out.push((
                key,
                Total {
                    files: members.len() as u64,
                    bytes,
                },
            ));
        }
    }
}

/// The address a line of a file has at exactly this commit. It never moves when the branch does,
/// so a note's links keep pointing at what was read.
pub(super) fn permalink_base(repo: &str, commit: &str) -> String {
    format!("https://github.com/{repo}/blob/{commit}/")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, size: u64) -> BaseFile {
        BaseFile {
            path: path.into(),
            mode: "100644".into(),
            sha256: String::new(),
            size,
            known_secrets: Vec::new(),
        }
    }

    fn areas_of(files: &[BaseFile]) -> Vec<(String, u64, u64)> {
        describe(files)["areas"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                let line = a.as_str().unwrap();
                let (path, rest) = line.rsplit_once(": ").unwrap();
                let mut numbers = rest.split(' ');
                let files = numbers.next().unwrap().parse().unwrap();
                let kb = numbers.nth(1).unwrap().parse().unwrap();
                (path.to_string(), files, kb)
            })
            .collect()
    }

    #[test]
    fn media_locks_and_huge_files_are_not_counted_as_reading() {
        let files = [
            file("src/main.rs", 4000),
            file("site/intro.mp4", 9_000_000),
            file("Cargo.lock", 500_000),
            file("web/package-lock.json", 800_000),
            file("web/app.min.js", 90_000),
            file("data/dump.json", 3_000_000),
            file("empty.txt", 0),
            file("logo.SVG", 20_000),
        ];
        let d = describe(&files);
        assert_eq!(d["readable_files"], 1);
        assert_eq!(d["left_out"], 7);
        assert_eq!(areas_of(&files), [("src".to_string(), 1, 4)]);
    }

    #[test]
    fn a_big_folder_is_split_into_its_children_and_small_ones_stay_whole() {
        let mut files = Vec::new();
        for i in 0..10 {
            files.push(file(&format!("crates/alpha/src/f{i}.rs"), 10_000));
            files.push(file(&format!("crates/beta/src/f{i}.rs"), 5_000));
        }
        files.push(file("crates/Cargo.toml", 300));
        files.push(file("README.md", 1_000));
        files.push(file("docs/a.md", 2_000));
        let areas = areas_of(&files);
        let names: Vec<&str> = areas.iter().map(|a| a.0.as_str()).collect();
        assert_eq!(names[0], "crates/alpha/src", "{names:?}");
        assert!(names.contains(&"crates/beta/src"), "{names:?}");
        assert!(
            names.contains(&"crates"),
            "files directly in crates stay: {names:?}"
        );
        assert!(names.contains(&"docs") && names.contains(&"."), "{names:?}");
        // Nothing is counted twice or lost.
        let files_listed: u64 = areas.iter().map(|a| a.1).sum();
        assert_eq!(files_listed, files.len() as u64);
    }

    #[test]
    fn a_long_tail_of_folders_is_one_line_and_the_totals_stay_exact() {
        let files: Vec<BaseFile> = (0..60)
            .map(|i| file(&format!("pkg{i:02}/lib.rs"), 1_000 + i))
            .collect();
        let d = describe(&files);
        let areas = d["areas"].as_array().unwrap();
        assert_eq!(areas.len(), MAX_AREAS + 1);
        let last = areas.last().unwrap().as_str().unwrap();
        assert!(last.starts_with("(others: 36 folders): 36 files"), "{last}");
        let listed: u64 = areas_of(&files).iter().map(|a| a.1).sum();
        assert_eq!(listed, 60);
        assert_eq!(d["readable_files"], 60);
    }

    #[test]
    fn the_token_estimate_is_a_quarter_of_the_bytes() {
        let files = [file("a/x.rs", 2_000_000), file("a/y.rs", 2_000_000)];
        let d = describe(&files);
        assert_eq!(d["readable_mb"], 4.0);
        assert_eq!(d["approx_tokens_million"], 1.0);
    }

    #[test]
    fn a_permalink_names_the_commit_not_the_branch() {
        assert_eq!(
            permalink_base("o/r", "abc123"),
            "https://github.com/o/r/blob/abc123/"
        );
    }
}
