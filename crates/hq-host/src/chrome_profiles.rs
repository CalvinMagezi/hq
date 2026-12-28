//! `hq chrome profiles`: every Chrome profile of this user, and which of them have HQ's extension.
//! Also which of them a connected extension is in, so HQ can call it what Chrome calls it.
//!
//! Chrome lets nobody but the person add an extension from a folder, one profile at a time, so what
//! HQ can do is say which profiles still lack it. Only the names Chrome shows in its own profile
//! menu and whether this one extension is there are read: no cookie, password, history or account
//! address. Commands HQ runs with no card cannot open this folder at all, so the owner approves
//! this one like any other.

use serde_json::Value;
use std::io;
use std::path::{Path, PathBuf};

/// Whether HQ's extension is in a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileExtension {
    On,
    /// Added, but Chrome has it switched off.
    Off,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChromeProfile {
    /// The profile's folder under Chrome's data folder, such as `Default` or `Profile 1`.
    pub dir: String,
    /// The name Chrome shows for it.
    pub name: String,
    pub extension: ProfileExtension,
}

/// Chrome's data folder for this user on this system.
pub fn default_user_data_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Google/Chrome")
    } else {
        home.join(".config/google-chrome")
    }
}

/// Overrides Chrome's data folder, for a Chrome kept somewhere else.
pub const DATA_DIR_ENV: &str = "HQ_CHROME_DATA_DIR";

/// The data folder to read: [`DATA_DIR_ENV`] when set, else Chrome's usual one.
pub fn chrome_data_dir(home: &Path) -> PathBuf {
    match std::env::var_os(DATA_DIR_ENV) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => default_user_data_dir(home),
    }
}

fn read_json(path: &Path) -> io::Result<Value> {
    serde_json::from_slice(&std::fs::read(path)?)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// What one settings file says about extension `id`, if anything.
fn state_in(settings: &Value, id: &str) -> Option<ProfileExtension> {
    let entry = settings.get("extensions")?.get("settings")?.get(id)?;
    // A removed extension can leave a small record behind, with nothing to load.
    entry.get("path").or_else(|| entry.get("manifest"))?;
    let off = entry.get("state").and_then(Value::as_i64) == Some(0)
        || match entry.get("disable_reasons") {
            Some(Value::Array(reasons)) => !reasons.is_empty(),
            Some(Value::Number(bits)) => bits.as_u64() != Some(0),
            _ => false,
        };
    Some(if off {
        ProfileExtension::Off
    } else {
        ProfileExtension::On
    })
}

fn extension_in(profile_dir: &Path, id: &str) -> ProfileExtension {
    // Chrome keeps the record in one of these two, depending on the system.
    ["Secure Preferences", "Preferences"]
        .iter()
        .filter_map(|file| read_json(&profile_dir.join(file)).ok())
        .find_map(|settings| state_in(&settings, id))
        .unwrap_or(ProfileExtension::Missing)
}

/// The folder and name of every profile in Chrome's `Local State`, in folder order (`Default`
/// first).
fn listed_profiles(user_data_dir: &Path) -> io::Result<Vec<(String, String)>> {
    let state = read_json(&user_data_dir.join("Local State"))?;
    let Some(listed) = state
        .get("profile")
        .and_then(|p| p.get("info_cache"))
        .and_then(Value::as_object)
    else {
        return Ok(Vec::new());
    };
    let mut profiles: Vec<(String, String)> = listed
        .iter()
        // A folder name is one plain part, so the list cannot send the read elsewhere.
        .filter(|(dir, _)| !dir.is_empty() && !dir.contains(['/', '\\']) && !dir.starts_with('.'))
        .map(|(dir, info)| {
            let name = info
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(dir)
                .chars()
                .filter(|c| !c.is_control())
                .take(60)
                .collect();
            (dir.clone(), name)
        })
        .collect();
    profiles.sort_by_key(|(dir, _)| {
        let number = dir.rsplit(' ').next().and_then(|n| n.parse::<u32>().ok());
        (dir != "Default", number, dir.clone())
    });
    Ok(profiles)
}

/// Every profile of this Chrome, and whether extension `id` is in it.
pub fn chrome_profiles(user_data_dir: &Path, id: &str) -> io::Result<Vec<ChromeProfile>> {
    Ok(listed_profiles(user_data_dir)?
        .into_iter()
        .map(|(dir, name)| ChromeProfile {
            extension: extension_in(&user_data_dir.join(&dir), id),
            dir,
            name,
        })
        .collect())
}

/// The most of one of the extension's storage files that is read.
const MAX_STORAGE_FILE: u64 = 8 * 1024 * 1024;

/// Whether `dir`, where Chrome keeps one extension's storage, holds `needle`.
fn storage_holds(dir: &Path, needle: &[u8]) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let path = entry.path();
        let table = path.extension().is_some_and(|e| e == "log" || e == "ldb");
        table
            && entry
                .metadata()
                .is_ok_and(|m| m.is_file() && m.len() <= MAX_STORAGE_FILE)
            && std::fs::read(&path)
                .is_ok_and(|bytes| bytes.windows(needle.len()).any(|w| w == needle))
    })
}

/// The profile (folder, name) a connected extension is in: the one whose copy of the extension's
/// own storage holds `profile_id`, the random id the extension made for itself there. Chrome tells
/// an extension nothing about its profile. Nothing else in the profile is read. `None` when no
/// folder holds it, or more than one does (a copied profile).
pub fn chrome_profile_of(
    user_data_dir: &Path,
    extension_id: &str,
    profile_id: &str,
) -> Option<(String, String)> {
    // A random UUID, so a match is not a coincidence.
    let random = (32..=64).contains(&profile_id.len())
        && profile_id
            .bytes()
            .all(|b| b.is_ascii_hexdigit() || b == b'-');
    if !random {
        return None;
    }
    let mut holding = listed_profiles(user_data_dir)
        .ok()?
        .into_iter()
        .filter(|(dir, _)| {
            let storage = user_data_dir
                .join(dir)
                .join("Local Extension Settings")
                .join(extension_id);
            storage_holds(&storage, profile_id.as_bytes())
        });
    let found = holding.next()?;
    holding.next().is_none().then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const ID: &str = "abcdefgh";

    fn write(path: &Path, value: Value) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, serde_json::to_vec(&value).unwrap()).unwrap();
    }

    fn settings(entry: Value) -> Value {
        json!({"extensions": {"settings": {ID: entry}}})
    }

    #[test]
    fn every_listed_profile_says_whether_the_extension_is_there() {
        let data = tempfile::tempdir().unwrap();
        let root = data.path();
        write(
            &root.join("Local State"),
            json!({"profile": {"info_cache": {
                "Profile 10": {"name": "Ten", "user_name": "someone@example.com"},
                "Profile 2": {"name": "Work"},
                "Default": {"name": "Personal"},
                "Profile 3": {"name": "Gone"},
                "../outside": {"name": "no"},
            }}}),
        );
        write(
            &root.join("Default/Secure Preferences"),
            settings(json!({"path": "/x/chrome-extension", "location": 4})),
        );
        write(
            &root.join("Profile 2/Preferences"),
            settings(json!({"path": "/x/chrome-extension", "disable_reasons": [1]})),
        );
        // What a removal leaves behind.
        write(
            &root.join("Profile 3/Secure Preferences"),
            settings(json!({"ack_external": true})),
        );
        let got = chrome_profiles(root, ID).unwrap();
        let said: Vec<_> = got
            .iter()
            .map(|p| (p.dir.as_str(), p.name.as_str(), p.extension))
            .collect();
        assert_eq!(
            said,
            [
                ("Default", "Personal", ProfileExtension::On),
                ("Profile 2", "Work", ProfileExtension::Off),
                ("Profile 3", "Gone", ProfileExtension::Missing),
                ("Profile 10", "Ten", ProfileExtension::Missing),
            ]
        );
    }

    #[test]
    fn a_connected_extension_is_placed_in_the_profile_that_holds_its_id() {
        let data = tempfile::tempdir().unwrap();
        let root = data.path();
        write(
            &root.join("Local State"),
            json!({"profile": {"info_cache": {
                "Default": {"name": "Personal"},
                "Profile 2": {"name": "Work"},
                "Profile 3": {"name": "Copy of work"},
            }}}),
        );
        let work = "1b9d6bcd-bbfd-4b2d-9b5d-ab8dfbbd4bed";
        let copied = "9a7b330a-a736-4a0c-a8f4-1d4e0c3c9c11";
        let store = |profile: &str, file: &str, text: String| {
            let path = root
                .join(profile)
                .join("Local Extension Settings")
                .join(ID)
                .join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        store(
            "Default",
            "000003.log",
            "profile_id\"something-else\"".into(),
        );
        store(
            "Profile 2",
            "000005.ldb",
            format!("\0\x01profile_id\"{work}\""),
        );
        store("Profile 2", "000007.log", format!("profile_id\"{copied}\""));
        store("Profile 3", "000007.log", format!("profile_id\"{copied}\""));
        assert_eq!(
            chrome_profile_of(root, ID, work),
            Some(("Profile 2".into(), "Work".into()))
        );
        assert_eq!(chrome_profile_of(root, ID, copied), None, "two hold it");
        let unknown = "00000000-0000-4000-8000-000000000000";
        assert_eq!(chrome_profile_of(root, ID, unknown), None);
        assert_eq!(chrome_profile_of(root, ID, "profile_id"), None, "not an id");
    }

    #[test]
    fn no_chrome_here_is_an_error_and_not_an_empty_list() {
        let data = tempfile::tempdir().unwrap();
        let e = chrome_profiles(data.path(), ID).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
    }
}
