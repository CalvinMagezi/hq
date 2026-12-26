//! After the helper host moves to a new release, this computer's other HQ services follow it.
//!
//! An update asked from another device replaces one file, the host's own. A computer also runs the
//! bridge and often the daemon, from that file or from their own copy of `hq`, and those would stay
//! on the old build until something restarted them. So once the host's build is confirmed:
//!
//! * a service that runs the host's own file is restarted;
//! * a service that runs another `hq` file gets the host's build first, but only when that file is
//!   an older release of the same channel, is this user's own and sits under their home folder.
//!   The old file is kept beside it as `<name>.previous`;
//! * anything else (a source build, a newer build, a system install) is left alone, with the reason.
//!
//! Only programs a service manager already runs are looked at, so asking one for its version runs
//! nothing that would not run anyway. A `.previous` or stray copy of `hq` is never touched.

use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::services::{self, Found};
use super::{Env, Machine, Platform};

/// Where the last pass is noted, in the host's update folder.
const RECORD: &str = "followed.json";
/// Names an HQ program goes by. A service that runs anything else (a wrapper script) is not ours.
const NAMES: [&str; 2] = ["hq", "hq-bridge"];

/// What happened to one service.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Followed {
    pub service: String,
    /// `restarted`, `updated` (file replaced, and restarted if it was running) or `left`.
    pub did: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub why: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct Record {
    pub build: String,
    pub services: Vec<Followed>,
}

/// The build the host runs now: the file it runs from, its version and its commit.
pub(crate) struct Host<'a> {
    pub exe: &'a Path,
    pub version: &'a str,
    pub sha: &'a str,
}

/// The last pass, for `host.status`.
pub(crate) fn last(dir: &Path) -> Option<Record> {
    serde_json::from_slice(&fs::read(dir.join(RECORD)).ok()?).ok()
}

/// `0.9.2-main.1700` as (release line, build number). `None` for a source build or a stable one.
fn release(version: &str) -> Option<(Vec<u32>, u64)> {
    let (line, build) = version.split_once("-main.")?;
    let line = line
        .split('.')
        .map(|n| n.parse().ok())
        .collect::<Option<_>>()?;
    Some((line, build.parse().ok()?))
}

fn version_of(machine: &dyn Machine, file: &Path) -> Option<String> {
    let out = machine.run(&[file.to_str()?, "--version"]).ok()?;
    let version = out.stdout.split_whitespace().nth(1)?;
    out.ok.then(|| version.to_string())
}

/// The file a service manager runs for `service`.
fn program(env: &Env, machine: &dyn Machine, service: &Found) -> Option<PathBuf> {
    let path = match env.platform {
        Platform::Mac => {
            let target = format!("gui/{}/{}", env.uid, service.unit);
            let out = machine.run(&["launchctl", "print", &target]).ok()?;
            services::launchctl_field(&out.stdout, "program")?.to_string()
        }
        Platform::Linux => {
            let argv = [
                "systemctl",
                "--user",
                "show",
                service.unit,
                "-p",
                "ExecStart",
            ];
            let out = machine.run(&argv).ok()?;
            let rest = out.stdout.split_once("path=")?.1;
            rest.split(" ;").next()?.trim().to_string()
        }
        Platform::Other => return None,
    };
    PathBuf::from(path).canonicalize().ok()
}

/// Puts the host's build in place of `target`, keeping the old file as `<name>.previous`.
fn replace(env: &Env, machine: &dyn Machine, host: &Host<'_>, target: &Path) -> Result<(), String> {
    let name = target.file_name().ok_or("no file name")?.to_string_lossy();
    let new = target.with_file_name(format!(".{name}.hq-new"));
    let kept = target.with_file_name(format!("{name}.previous"));
    let _ = fs::remove_file(&new);
    let done = (|| {
        let io = |e: std::io::Error| e.to_string();
        fs::copy(host.exe, &new).map_err(io)?;
        fs::set_permissions(&new, fs::Permissions::from_mode(0o755)).map_err(io)?;
        if version_of(machine, &new).as_deref() != Some(host.version) {
            return Err("the copy did not answer with the new version".to_string());
        }
        if fs::metadata(target).map_err(io)?.uid() != env.uid {
            return Err("the file changed hands".to_string());
        }
        let _ = fs::remove_file(&kept);
        fs::copy(target, &kept).map_err(io)?;
        // A rename, never a write into the running file: that would kill it on macOS.
        fs::rename(&new, target).map_err(io)
    })();
    if done.is_err() {
        let _ = fs::remove_file(&new);
    }
    done
}

/// Why `file` may not be replaced, or `None`.
fn keep_because(env: &Env, machine: &dyn Machine, host: &Host<'_>, file: &Path) -> Option<String> {
    let name = file.file_name()?.to_string_lossy();
    if !NAMES.contains(&name.as_ref()) {
        return Some(format!("it runs {name}, not hq"));
    }
    let home = env.home.canonicalize().unwrap_or_else(|_| env.home.clone());
    let mine = fs::metadata(file).is_ok_and(|m| m.uid() == env.uid);
    if !mine || !file.starts_with(&home) {
        return Some("its file is a system install, not this user's own".into());
    }
    let Some(theirs) = version_of(machine, file) else {
        return Some("its file does not say which version it is".into());
    };
    if theirs == host.version {
        return None;
    }
    match (release(&theirs), release(host.version)) {
        (Some(old), Some(new)) if old < new => None,
        _ => Some(format!("it runs {theirs}, which is not an older release")),
    }
}

fn one(env: &Env, machine: &dyn Machine, host: &Host<'_>, service: &Found) -> Followed {
    let say = |did: &str, why: String| Followed {
        service: service.id.to_string(),
        did: did.to_string(),
        why,
    };
    let Some(file) = program(env, machine, service) else {
        return say("left", "HQ could not tell which file it runs".into());
    };
    let shared = host.exe.canonicalize().is_ok_and(|exe| exe == file);
    let mut did = "restarted";
    if !shared {
        if let Some(why) = keep_because(env, machine, host, &file) {
            return say("left", why);
        }
        if version_of(machine, &file).as_deref() != Some(host.version) {
            if let Err(e) = replace(env, machine, host, &file) {
                return say("left", format!("could not replace its file: {e}"));
            }
            did = "updated";
        }
    }
    // A service that is not running picks the new file up when it next starts.
    if service.running {
        machine.later(services::restart_argv(env, service));
    }
    say(did, String::new())
}

/// One pass over the other services. A service already moved to this build is not moved again,
/// so a host that restarts does not restart them each time.
pub(crate) fn follow(
    env: &Env,
    machine: &dyn Machine,
    host: &Host<'_>,
    dir: &Path,
) -> Vec<Followed> {
    // Only a release brings the rest along, and only while its file is still what is running.
    if release(host.version).is_none()
        || version_of(machine, host.exe).as_deref() != Some(host.version)
    {
        return Vec::new();
    }
    let before = last(dir)
        .filter(|r| r.build == host.sha)
        .unwrap_or_default();
    let mut services = Vec::new();
    for service in services::discover(env, machine) {
        if service.id == "host" || service.system {
            continue;
        }
        let done = before
            .services
            .iter()
            .find(|f| f.service == service.id && f.did != "left");
        services.push(match done {
            Some(done) => done.clone(),
            None => one(env, machine, host, &service),
        });
    }
    let record = Record {
        build: host.sha.to_string(),
        services,
    };
    if let Ok(bytes) = serde_json::to_vec_pretty(&record)
        && let Err(e) = fs::write(dir.join(RECORD), bytes)
    {
        eprintln!("hq host: could not note which services followed the update: {e}");
    }
    record.services
}

#[cfg(test)]
mod tests;
