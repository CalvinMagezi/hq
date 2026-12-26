//! `host.google_client_look` and `host.google_client_take`: the owner's own Google Cloud client, which
//! the Google command (`gws`) keeps on this computer, on its way to the Lockbox.
//!
//! These places are fixed, so nobody names a path: `~/.config/gws` and, for more accounts, the
//! `~/.config/gws-<name>` beside it. A look says which hold a client and nothing of it. HQ asks for a
//! take only when the owner presses for it on the Lockbox page. The sign-in `gws` made with the client
//! (`credentials.enc`) is never read, and nothing here is changed.

use std::fs::File;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use serde::Deserialize;
use serde_json::{Value, json};
use zeroize::{Zeroize, Zeroizing};

use super::err;
use crate::proto::ErrorBody;

const FOLDERS: &str = ".config";
const FOLDER: &str = "gws";
/// As Google Cloud offers it for download.
const FILE: &str = "client_secret.json";
/// That file is well under a kilobyte.
const MAX_BYTES: u64 = 16 * 1024;
const MAX_FOUND: usize = 10;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TakeParams {
    /// A name from a look.
    id: String,
}

/// The one kind HQ can sign in with, "Desktop app".
#[derive(Deserialize)]
struct Downloaded {
    installed: Client,
}

#[derive(Deserialize)]
struct Client {
    client_id: String,
    client_secret: String,
}

impl Drop for Client {
    fn drop(&mut self) {
        self.client_secret.zeroize();
    }
}

fn is_ours(name: &str) -> bool {
    let rest = name.strip_prefix(FOLDER);
    rest.is_some_and(|r| r.is_empty() || (r.starts_with('-') && !r.chars().any(char::is_control)))
}

fn client_in(folder: &Path) -> Option<Client> {
    // A link in the file's place is refused, and a pipe there cannot hang the host.
    let flags = rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK;
    let file = File::options()
        .read(true)
        .custom_flags(flags.bits() as i32)
        .open(folder.join(FILE))
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut text = Zeroizing::new(String::with_capacity(MAX_BYTES as usize));
    file.take(MAX_BYTES).read_to_string(&mut text).ok()?;
    let client = serde_json::from_str::<Downloaded>(&text).ok()?.installed;
    (!client.client_id.is_empty() && !client.client_secret.is_empty()).then_some(client)
}

/// The folders that hold a client, the plain one first.
fn found(home: &Path) -> Vec<(String, Client)> {
    let config = home.join(FOLDERS);
    let Ok(entries) = std::fs::read_dir(&config) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| is_ours(name))
        .collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|name| client_in(&config.join(&name)).map(|c| (name, c)))
        .take(MAX_FOUND)
        .collect()
}

pub(super) fn look(home: &Path) -> Value {
    let there: Vec<String> = found(home).into_iter().map(|(name, _)| name).collect();
    json!({ "there": there })
}

pub(super) fn take(home: &Path, p: &TakeParams) -> Result<Value, ErrorBody> {
    let (_, client) = found(home)
        .into_iter()
        .find(|(name, _)| *name == p.id)
        .ok_or_else(|| err("not_found", "that Google setup is not on this computer now"))?;
    Ok(json!({ "client_id": client.client_id, "client_secret": client.client_secret }))
}

#[cfg(test)]
mod tests {
    use super::super::{call_in, tests::home};
    use super::*;

    fn client(kind: &str, id: &str) -> String {
        let secret = ["planted", "-client"].concat();
        json!({ kind: { "client_id": id, "project_id": "acme", "client_secret": secret } })
            .to_string()
    }

    fn put(home: &Path, folder: &str, text: &str) {
        let folder = home.join(".config").join(folder);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("client_secret.json"), text).unwrap();
    }

    fn take_of(home: &Path, id: &str) -> Result<Value, ErrorBody> {
        call_in(home, "host.google_client_take", &json!({ "id": id }))
    }

    #[test]
    fn a_look_names_the_folders_and_says_nothing_of_the_client() {
        let (_tmp, home) = home();
        let look = || call_in(&home, "host.google_client_look", &json!({})).unwrap();
        assert_eq!(look(), json!({ "there": [] }));
        put(&home, "gws-work", &client("installed", "2-b"));
        put(&home, "gws", &client("installed", "1-a"));
        // A client of another kind, a file that is something else and a folder of another program.
        put(&home, "gws-site", &client("web", "3-c"));
        put(&home, "gws-notes", "not json");
        put(&home, "gwsx", &client("installed", "4-d"));
        assert_eq!(look(), json!({ "there": ["gws", "gws-work"] }));
    }

    #[test]
    fn a_take_gives_one_client_and_only_from_those_folders() {
        let (_tmp, home) = home();
        put(&home, "gws", &client("installed", "1-a"));
        put(&home, "other", &client("installed", "9-z"));
        let taken = take_of(&home, "gws").unwrap();
        assert_eq!(taken["client_id"], "1-a");
        assert_eq!(taken["client_secret"], ["planted", "-client"].concat());
        for id in ["other", "gws/../other", "../.config/gws", "gws-work", ""] {
            assert_eq!(take_of(&home, id).unwrap_err().code, "not_found", "{id}");
        }
    }

    #[test]
    fn a_link_in_the_files_place_is_not_followed() {
        let (_tmp, home) = home();
        put(&home, "other", &client("installed", "9-z"));
        std::fs::create_dir_all(home.join(".config/gws")).unwrap();
        std::os::unix::fs::symlink(
            home.join(".config/other/client_secret.json"),
            home.join(".config/gws/client_secret.json"),
        )
        .unwrap();
        assert!(take_of(&home, "gws").is_err());
    }
}
