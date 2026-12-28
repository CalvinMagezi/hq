//! `hq chrome status`: is HQ set up for Chrome here, and which profiles are connected right now.
//!
//! What is connected comes from the host on this computer, which holds the bridge. Which profiles
//! exist, and which have the extension, is read from Chrome's own folder. Either half is left out,
//! with the reason, when it cannot be read.

use anyhow::Result;
use hq_host::{ChromeProfile, ProfileExtension};
use serde_json::{Value, json};
use std::path::Path;

/// What the host said about the connected profiles.
enum Connected {
    Profiles(Vec<Value>),
    /// The bridge is up and nothing is on it, with the reason in words.
    Nobody(String),
    /// The host could not be asked.
    Unknown(String),
}

fn ask_host() -> Connected {
    let dir = hq_core::config::native_host_dir();
    let reply = hq_host::Client::connect(&dir)
        .and_then(|mut client| client.call("browser.profiles", json!({})));
    match reply {
        Ok(out) => Connected::Profiles(out["profiles"].as_array().cloned().unwrap_or_default()),
        Err(hq_host::ClientError::Remote { code, message }) if code == "chrome_not_running" => {
            Connected::Nobody(message)
        }
        Err(hq_host::ClientError::Unreachable(why)) => Connected::Unknown(format!(
            "HQ's host is not running here ({why}). Start it with `hq host serve`."
        )),
        Err(e) => Connected::Unknown(e.to_string()),
    }
}

/// Whether Chrome would find the native host: `None` when it will, else what is wrong.
fn native_host_problem(hosts_dir: &Path) -> Option<String> {
    let manifest = hosts_dir.join(format!("{}.json", hq_host::chrome_bridge::NATIVE_HOST_NAME));
    let Ok(body) = std::fs::read(&manifest) else {
        return Some("not registered with Chrome: run `hq chrome install`".into());
    };
    let runs = serde_json::from_slice::<Value>(&body)
        .ok()
        .and_then(|m| m["path"].as_str().map(str::to_string));
    match runs {
        Some(path) if Path::new(&path).is_file() => None,
        _ => Some("registered, but what it runs is gone: run `hq chrome install` again".into()),
    }
}

/// The version of the unpacked extension on disk.
fn unpacked_version(hq_dir: &Path) -> Option<String> {
    let body = std::fs::read(hq_dir.join("chrome-extension/manifest.json")).ok()?;
    serde_json::from_slice::<Value>(&body).ok()?["version"]
        .as_str()
        .map(str::to_string)
}

/// The whole picture as one value, which `--json` prints and the text is written from.
fn report(
    connected: &Connected,
    on_disk: Result<Vec<ChromeProfile>, String>,
    native_host: Option<String>,
    unpacked: Option<String>,
    expected: &str,
) -> Value {
    let live: &[Value] = match connected {
        Connected::Profiles(list) => list,
        _ => &[],
    };
    let profiles: Vec<Value> = live
        .iter()
        .map(|p| {
            let version = p["extension_version"].as_str().unwrap_or("");
            json!({
                "name": p["label"],
                "profile": p["profile"],
                "chrome_profile": p["chrome_profile"],
                "folder": p["chrome_dir"],
                "tab_count": p["tab_count"],
                "extension_version": version,
                "outdated": !expected.is_empty() && version != expected,
            })
        })
        .collect();
    let mut out = json!({
        "native_host_problem": native_host,
        "extension_on_disk": unpacked,
        "extension_expected": expected,
        "connected": profiles,
    });
    match connected {
        Connected::Nobody(why) | Connected::Unknown(why) => out["not_connected"] = json!(why),
        Connected::Profiles(_) => {}
    }
    match on_disk {
        Ok(found) => {
            // A connected profile is known by its folder. A host that could not place one leaves
            // it to the reader, who sees the name.
            let is_live = |dir: &str| live.iter().any(|p| p["chrome_dir"].as_str() == Some(dir));
            let names = |wanted: ProfileExtension| -> Vec<&str> {
                found
                    .iter()
                    .filter(|p| p.extension == wanted && !is_live(&p.dir))
                    .map(|p| p.name.as_str())
                    .collect()
            };
            out["added_not_connected"] = json!(names(ProfileExtension::On));
            out["switched_off"] = json!(names(ProfileExtension::Off));
            out["not_added"] = json!(names(ProfileExtension::Missing));
        }
        Err(why) => out["chrome_folder_problem"] = json!(why),
    }
    out
}

fn text(r: &Value) -> String {
    let mut lines = Vec::new();
    match r["native_host_problem"].as_str() {
        Some(problem) => lines.push(format!("Native host: {problem}")),
        None => lines.push("Native host: registered".to_string()),
    }
    let expected = r["extension_expected"].as_str().unwrap_or("");
    lines.push(match r["extension_on_disk"].as_str() {
        Some(v) if v == expected => format!("Extension files: {v}"),
        Some(v) => format!(
            "Extension files: {v}, this hq has {expected}: run `hq chrome install` to refresh"
        ),
        None => "Extension files: not unpacked, run `hq chrome install`".to_string(),
    });
    lines.push(String::new());
    let connected = r["connected"].as_array().map_or(&[][..], Vec::as_slice);
    if let Some(why) = r["not_connected"].as_str() {
        lines.push(format!("Connected now: none known. {why}"));
    } else {
        lines.push(format!("Connected now ({}):", connected.len()));
    }
    for p in connected {
        let name = p["name"].as_str().unwrap_or("?");
        let chrome = match p["chrome_profile"].as_str() {
            Some(chrome) if chrome != name => format!(" (Chrome profile \"{chrome}\")"),
            _ => String::new(),
        };
        let tabs = p["tab_count"].as_u64().unwrap_or(0);
        let version = p["extension_version"].as_str().unwrap_or("");
        let stale = if p["outdated"] == json!(true) {
            ", old: press reload on it in chrome://extensions"
        } else {
            ""
        };
        let noun = if tabs == 1 { "tab" } else { "tabs" };
        lines.push(format!(
            "  {name}{chrome}: {tabs} {noun}, extension {version}{stale}"
        ));
    }
    let list = |key: &str| {
        let names: Vec<&str> = r[key]
            .as_array()
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter_map(Value::as_str)
            .collect();
        (!names.is_empty()).then(|| names.join(", "))
    };
    if let Some(names) = list("added_not_connected") {
        // With nothing to compare against, a connected profile cannot be left out of this line.
        let lead = if r["not_connected"].is_null() {
            "Has the extension, not connected (no window open, or paused)"
        } else {
            "Has the extension"
        };
        lines.push(format!("{lead}: {names}"));
    }
    if let Some(names) = list("switched_off") {
        lines.push(format!("Switched off in chrome://extensions: {names}"));
    }
    if let Some(names) = list("not_added") {
        lines.push(format!(
            "Without the extension: {names} (`hq chrome profiles` says how to add it)"
        ));
    }
    if let Some(why) = r["chrome_folder_problem"].as_str() {
        lines.push(format!("Other profiles: {why}"));
    }
    lines.join("\n")
}

pub(super) fn run(home: &Path, hq_dir: &Path, hosts_dir: &Path, as_json: bool) -> Result<()> {
    let data = hq_host::chrome_data_dir(home);
    let id = hq_host::chrome_extension_id()?;
    let on_disk = hq_host::chrome_profiles(&data, &id).map_err(|e| {
        format!(
            "could not read Chrome's profiles in {}: {e}",
            data.display()
        )
    });
    let out = report(
        &ask_host(),
        on_disk,
        native_host_problem(hosts_dir),
        unpacked_version(hq_dir),
        &hq_host::chrome_extension_version(),
    );
    if as_json {
        println!("{}", serde_json::to_string_pretty(&out)?);
    } else {
        println!("{}", text(&out));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(dir: &str, name: &str, extension: ProfileExtension) -> ChromeProfile {
        ChromeProfile {
            dir: dir.into(),
            name: name.into(),
            extension,
        }
    }

    fn disk() -> Vec<ChromeProfile> {
        vec![
            profile("Default", "Personal", ProfileExtension::On),
            profile("Profile 1", "Work", ProfileExtension::On),
            profile("Profile 2", "Old", ProfileExtension::Off),
            profile("Profile 3", "School", ProfileExtension::Missing),
        ]
    }

    #[test]
    fn connected_profiles_are_listed_by_name_and_the_rest_by_why_not() {
        let connected = Connected::Profiles(vec![json!({
            "profile": "p1", "label": "Mine", "chrome_profile": "Work",
            "chrome_dir": "Profile 1", "tab_count": 4, "extension_version": "0.12.0",
        })]);
        let r = report(
            &connected,
            Ok(disk()),
            None,
            Some("0.13.0".into()),
            "0.13.0",
        );
        assert_eq!(r["added_not_connected"], json!(["Personal"]));
        assert_eq!(r["switched_off"], json!(["Old"]));
        assert_eq!(r["not_added"], json!(["School"]));
        let said = text(&r);
        assert!(said.contains("Connected now (1):"), "{said}");
        assert!(
            said.contains("Mine (Chrome profile \"Work\"): 4 tabs, extension 0.12.0, old:"),
            "{said}"
        );
    }

    #[test]
    fn a_host_that_is_off_still_shows_what_chrome_has() {
        let off = Connected::Unknown("HQ's host is not running here.".into());
        let r = report(
            &off,
            Ok(disk()),
            Some("not registered".into()),
            None,
            "0.13.0",
        );
        let said = text(&r);
        assert!(said.contains("Native host: not registered"), "{said}");
        assert!(
            said.contains("none known. HQ's host is not running"),
            "{said}"
        );
        assert!(said.contains("Has the extension: Personal, Work"), "{said}");
    }
}
