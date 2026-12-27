//! `hq chrome profiles`: every Chrome profile of this user, and which of them have HQ's extension.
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

/// The profiles listed in Chrome's `Local State`, in folder order (`Default` first).
pub fn chrome_profiles(user_data_dir: &Path, id: &str) -> io::Result<Vec<ChromeProfile>> {
    let state = read_json(&user_data_dir.join("Local State"))?;
    let Some(listed) = state
        .get("profile")
        .and_then(|p| p.get("info_cache"))
        .and_then(Value::as_object)
    else {
        return Ok(Vec::new());
    };
    let mut profiles: Vec<ChromeProfile> = listed
        .iter()
        // A folder name is one plain part, so the list cannot send the read elsewhere.
        .filter(|(dir, _)| !dir.is_empty() && !dir.contains(['/', '\\']) && !dir.starts_with('.'))
        .map(|(dir, info)| ChromeProfile {
            dir: dir.clone(),
            name: info
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or(dir)
                .chars()
                .filter(|c| !c.is_control())
                .take(60)
                .collect(),
            extension: extension_in(&user_data_dir.join(dir), id),
        })
        .collect();
    profiles.sort_by_key(|p| {
        let number = p.dir.rsplit(' ').next().and_then(|n| n.parse::<u32>().ok());
        (p.dir != "Default", number, p.dir.clone())
    });
    Ok(profiles)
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
    fn no_chrome_here_is_an_error_and_not_an_empty_list() {
        let data = tempfile::tempdir().unwrap();
        let e = chrome_profiles(data.path(), ID).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
    }
}
