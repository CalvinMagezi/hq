//! `hq host install` and `hq host authorize`: set the built-in host up as a
//! login-session service, and pin a remote machine's key to `hq host gate`.

use anyhow::{Context, Result, bail};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

pub(crate) const LAUNCHD_LABEL: &str = "com.hq.host";
pub(crate) const SYSTEMD_UNIT: &str = "hq-host.service";
const DIR_MODE: u32 = 0o700;
const FILE_MODE: u32 = 0o600;
/// Longest public key line accepted.
const MAX_KEY_BYTES: usize = 2048;
/// Folders macOS keeps launchd jobs from reading.
const PROTECTED_DIRS: &[&str] = &["Documents", "Desktop", "Downloads"];
const KEY_TYPES: &[&str] = &[
    "ssh-ed25519",
    "ssh-rsa",
    "ecdsa-sha2-nistp256",
    "ecdsa-sha2-nistp384",
    "ecdsa-sha2-nistp521",
];

pub(crate) fn home() -> Result<PathBuf> {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute())
        .context("HOME is not set")
}

/// The binary the service will run, refused where launchd cannot read it.
pub(crate) fn service_binary(home: &Path) -> Result<PathBuf> {
    let exe = std::env::current_exe().context("finding this binary")?;
    let exe = exe.canonicalize().unwrap_or(exe);
    if cfg!(target_os = "macos") {
        for dir in PROTECTED_DIRS {
            if exe.starts_with(home.join(dir)) {
                bail!(
                    "{} is under ~/{dir}, which launchd jobs may not read; copy hq to ~/.local/bin and run this command from there",
                    exe.display()
                );
            }
        }
    }
    Ok(exe)
}

/// The service's `PATH`: the system's own directories first, then Homebrew's, then the
/// user's own. A coding agent under the open profile can write `~/.local/bin` and `~/bin`,
/// so a `git` planted there must not come before the real one in a process that runs
/// outside the sandbox. Programs found only there (an agent CLI) are still found.
pub(crate) fn path_env(home: &Path) -> String {
    format!(
        "/usr/bin:/bin:/usr/sbin:/sbin:/usr/local/bin:/opt/homebrew/bin:{home}/.local/bin:{home}/bin",
        home = home.display()
    )
}

/// HQ's location variables the service must share with the shell that installed it, so the
/// host protects the vault and config HQ really uses: without them `hq host serve` would
/// guard the default ones.
const LOCATION_VARS: &[&str] = &["HQ_VAULT_PATH", "HQ_CONFIG_PATH"];

/// The location variables set (and absolute) in this process, to write into a service.
fn location_env() -> Vec<(&'static str, String)> {
    LOCATION_VARS
        .iter()
        .filter_map(|name| {
            let value = std::env::var(name).ok()?;
            let usable = Path::new(&value).is_absolute() && !value.contains(['\n', '\r', '\0']);
            usable.then_some((*name, value))
        })
        .collect()
}

/// One systemd `Environment=` line, quoted so spaces, quotes and `%` survive.
fn systemd_env_line(name: &str, value: &str) -> String {
    let value = value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('%', "%%");
    format!("Environment=\"{name}={value}\"\n")
}

fn xml_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// One login-session job that runs `exe` with `args` and is restarted whenever it exits, or, with
/// `interval_secs`, runs it at login and then every that many seconds and is left alone between
/// runs. No API keys and no `ProcessType`: keys come from ~/.hq/config.yaml, and `Background` has
/// held jobs at spawn on slow disks.
pub(crate) struct LaunchAgent<'a> {
    pub label: &'a str,
    pub args: &'a [&'a str],
    pub stdout: PathBuf,
    pub stderr: PathBuf,
    pub interval_secs: Option<u32>,
}

impl LaunchAgent<'_> {
    pub(crate) fn plist(&self, exe: &Path, home: &Path) -> String {
        self.plist_with(exe, home, &location_env())
    }

    /// The plist with `env` added to its environment.
    pub(crate) fn plist_with(&self, exe: &Path, home: &Path, env: &[(&str, String)]) -> String {
        let program: String = std::iter::once(exe.to_string_lossy().into_owned())
            .chain(self.args.iter().map(|a| (*a).to_string()))
            .map(|a| format!("<string>{}</string>", xml_escape(&a)))
            .collect();
        let extra: String = env
            .iter()
            .map(|(k, v)| {
                format!(
                    "\n    <key>{}</key><string>{}</string>",
                    xml_escape(k),
                    xml_escape(v)
                )
            })
            .collect();
        let schedule = match self.interval_secs {
            Some(secs) => format!("<key>StartInterval</key><integer>{secs}</integer>"),
            None => "<key>KeepAlive</key><true/>".to_string(),
        };
        format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>{label}</string>
  <key>ProgramArguments</key><array>
    {program}
  </array>
  <key>EnvironmentVariables</key><dict>
    <key>PATH</key><string>{path}</string>{extra}
  </dict>
  <key>WorkingDirectory</key><string>{home}</string>
  <key>RunAtLoad</key><true/>
  {schedule}
  <key>StandardOutPath</key><string>{stdout}</string>
  <key>StandardErrorPath</key><string>{stderr}</string>
</dict></plist>
"#,
            label = xml_escape(self.label),
            path = xml_escape(&path_env(home)),
            home = xml_escape(&home.to_string_lossy()),
            stdout = xml_escape(&self.stdout.to_string_lossy()),
            stderr = xml_escape(&self.stderr.to_string_lossy()),
        )
    }

    pub(crate) fn plist_path(&self, home: &Path) -> PathBuf {
        home.join("Library/LaunchAgents")
            .join(format!("{}.plist", self.label))
    }

    /// Write the plist for this binary and (re)load it into the user's login session.
    pub(crate) fn install(&self) -> Result<PathBuf> {
        let home = home()?;
        let exe = service_binary(&home)?;
        let path = self.plist_path(&home);
        write_private(&path, &self.plist(&exe, &home))?;
        reload_launch_agent(&user_domain()?, self.label, &path)?;
        Ok(path)
    }

    /// Unload the job and remove its plist. Returns whether a plist was there.
    #[cfg(target_os = "macos")]
    pub(crate) fn uninstall(&self) -> Result<bool> {
        let home = home()?;
        let _ = run(
            "launchctl",
            &["bootout", &format!("{}/{}", user_domain()?, self.label)],
        );
        let path = self.plist_path(&home);
        let existed = path.exists();
        if existed {
            std::fs::remove_file(&path)?;
        }
        Ok(existed)
    }
}

fn host_agent(home: &Path) -> LaunchAgent<'static> {
    let log = home.join("Library/Logs/hq-host.log");
    LaunchAgent {
        label: LAUNCHD_LABEL,
        args: &["host", "serve"],
        stdout: log.clone(),
        stderr: log,
        interval_secs: None,
    }
}

#[cfg(test)]
pub(crate) fn launchd_plist(exe: &Path, home: &Path) -> String {
    host_agent(home).plist(exe, home)
}

/// The launchd domain of the logged-in user, `gui/<uid>`.
pub(crate) fn user_domain() -> Result<String> {
    let uid = String::from_utf8(Command::new("id").arg("-u").output()?.stdout)?
        .trim()
        .to_string();
    Ok(format!("gui/{uid}"))
}

pub(crate) fn systemd_unit(exe: &Path, home: &Path) -> String {
    systemd_unit_with(exe, home, &location_env())
}

/// The unit with `env` added to its environment.
pub(crate) fn systemd_unit_with(exe: &Path, home: &Path, env: &[(&str, String)]) -> String {
    let extra: String = env.iter().map(|(k, v)| systemd_env_line(k, v)).collect();
    format!(
        "[Unit]\nDescription=Agent HQ built-in host\n\n[Service]\nExecStart={exe} host serve\nEnvironment=PATH={path}\n{extra}Restart=on-failure\n\n[Install]\nWantedBy=default.target\n",
        exe = exe.display(),
        path = path_env(home),
    )
}

pub(crate) fn write_private(path: &Path, text: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(path);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(FILE_MODE)
        .open(path)?;
    file.write_all(text.as_bytes())?;
    Ok(())
}

pub(crate) fn run(program: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(program)
        .args(args)
        .output()
        .with_context(|| format!("running {program}"))?;
    if !out.status.success() {
        bail!(
            "{program} {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

const LAUNCHD_POLL: std::time::Duration = std::time::Duration::from_millis(200);

/// Stops a loaded LaunchAgent and waits for launchd to finish unloading it, which goes on after
/// `bootout` returns. Its plist stays, so it starts again at the next sign-in.
pub(crate) fn unload_launch_agent(domain: &str, label: &str) {
    /// 25 s: launchd gives a job 20 s to end before it kills it.
    const UNLOAD_POLLS: usize = 125;
    let target = format!("{domain}/{label}");
    let loaded = || {
        Command::new("launchctl")
            .args(["print", &target])
            .output()
            .is_ok_and(|o| o.status.success())
    };
    if loaded() {
        let _ = run("launchctl", &["bootout", &target]);
        for _ in 0..UNLOAD_POLLS {
            if !loaded() {
                break;
            }
            std::thread::sleep(LAUNCHD_POLL);
        }
    }
}

/// Replaces a loaded LaunchAgent with the one at `plist`. A `bootstrap` while the old job is
/// unloading fails with an I/O error, so this waits for it to go and retries the load.
pub(crate) fn reload_launch_agent(domain: &str, label: &str, plist: &Path) -> Result<()> {
    const LOAD_TRIES: usize = 5;
    unload_launch_agent(domain, label);
    let mut last = None;
    for _ in 0..LOAD_TRIES {
        match run(
            "launchctl",
            &["bootstrap", domain, &plist.to_string_lossy()],
        ) {
            Ok(()) => return Ok(()),
            Err(e) => last = Some(e),
        }
        std::thread::sleep(LAUNCHD_POLL * 5);
    }
    Err(last.unwrap_or_else(|| anyhow::anyhow!("launchctl bootstrap failed")))
}

/// Gives `exe` a signature that stays the same across updates, so macOS keeps its
/// folder-access approval. A failure is a warning: the host still runs, it just
/// asks for access again after each update.
#[cfg(target_os = "macos")]
fn sign_for_macos(home: &Path, exe: &Path) {
    match signing::sign(home, exe) {
        Ok(true) => println!(
            "signed {} with a stable local identity; approve the folder-access prompt macOS shows once, and it stays approved across updates",
            exe.display()
        ),
        Ok(false) => {}
        Err(e) => eprintln!(
            "warning: could not give {} a stable signature ({e:#}); macOS will ask for folder access again after each update",
            exe.display()
        ),
    }
}

#[cfg(not(target_os = "macos"))]
fn sign_for_macos(_home: &Path, _exe: &Path) {}

/// `hq host sign <path>`: gives an `hq` binary the stable local signature, on a machine
/// that already has the identity. `hq update` runs this on the staged build so a new
/// version keeps the folder-access approval the old one had.
pub fn sign(path: Option<&str>) -> Result<()> {
    let path = Path::new(path.context("usage: hq host sign <path to an hq binary>")?);
    if !cfg!(target_os = "macos") {
        println!("nothing to sign: only macOS ties folder approvals to a signature");
        return Ok(());
    }
    let meta = std::fs::metadata(path).with_context(|| format!("reading {}", path.display()))?;
    if !meta.is_file() {
        bail!("{} is not a regular file", path.display());
    }
    match signing::sign_if_enrolled(&home()?, path)? {
        signing::Signed::Now => {
            println!("signed {} with the stable local identity", path.display())
        }
        signing::Signed::AlreadyStable => {
            println!("{} already has the stable signature", path.display());
        }
        signing::Signed::NotEnrolled => println!(
            "left {} as it is: this machine has no HQ signing identity yet, and `hq host install` makes one",
            path.display()
        ),
    }
    Ok(())
}

/// For a binary that was just put in place by a source rebuild: keeps it on the stable
/// signature when the machine has one. The warning is for the caller to show; the
/// binary works either way and macOS just asks for folder access again.
pub(crate) fn keep_stable_signature(exe: &Path) -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let signed = home().and_then(|h| signing::sign_if_enrolled(&h, exe));
    signed.err().map(|e| {
        format!(
            "could not give {} a stable signature ({e:#}); macOS will ask for folder access again",
            exe.display()
        )
    })
}

/// For `hq doctor`: how the running binary is signed, and whether that is a problem.
/// `None` off macOS and on a machine that never set the host up.
pub(crate) fn signature_report() -> Option<(bool, String)> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let home = home().ok()?;
    let exe = std::env::current_exe().ok()?;
    let has_service = home
        .join("Library/LaunchAgents")
        .join(format!("{LAUNCHD_LABEL}.plist"))
        .exists();
    let enrolled = signing::enrolled(&home);
    if !has_service && !enrolled {
        return None;
    }
    if signing::has_stable_signature(&home, &exe) {
        return Some((
            true,
            "hq has the stable local signature, so folder approvals survive updates".into(),
        ));
    }
    let fix = if enrolled {
        format!(
            "run `hq host sign {}` (macOS asks once more at the next host restart)",
            exe.display()
        )
    } else {
        "run `hq host install` once".into()
    };
    Some((
        false,
        format!(
            "hq is signed ad hoc, so macOS asks for folder access again after each update and an unattended agent waits for an answer nobody sees; {fix}"
        ),
    ))
}

pub fn install() -> Result<()> {
    let home = home()?;
    let exe = service_binary(&home)?;
    if cfg!(target_os = "macos") {
        sign_for_macos(&home, &exe);
        let path = host_agent(&home).install()?;
        println!(
            "hq host installed as a LaunchAgent ({}); logs in ~/Library/Logs/hq-host.log",
            path.display()
        );
    } else {
        let path = home.join(".config/systemd/user").join(SYSTEMD_UNIT);
        write_private(&path, &systemd_unit(&exe, &home))?;
        run("systemctl", &["--user", "daemon-reload"])?;
        run("systemctl", &["--user", "enable", "--now", SYSTEMD_UNIT])?;
        println!(
            "hq host installed as a user service ({}); `loginctl enable-linger` keeps it running after logout",
            path.display()
        );
    }
    Ok(())
}

fn valid_key(key: &str) -> Result<&str> {
    let key = key.trim();
    let mut parts = key.split_whitespace();
    let kind = parts.next().unwrap_or("");
    let blob = parts.next().unwrap_or("");
    if key.len() > MAX_KEY_BYTES
        || key.contains(['\n', '\r', '"'])
        || !KEY_TYPES.contains(&kind)
        || blob.is_empty()
        || !blob
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
    {
        bail!("expected one ssh public key line such as `ssh-ed25519 AAAA... comment`");
    }
    Ok(key)
}

fn valid_from(from: &str) -> Result<&str> {
    let ok = !from.is_empty()
        && from.len() <= 255
        && from.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '*' | ',' | '-' | '/' | '_')
        });
    if !ok {
        bail!(
            "--from must be an address or pattern for ssh's `from=` option, for example a tailnet IP"
        );
    }
    Ok(from)
}

/// The `authorized_keys` line that lets `key` call the host and nothing else.
pub(crate) fn authorized_line(exe: &Path, key: &str, from: &str) -> Result<String> {
    let key = valid_key(key)?;
    let from = valid_from(from)?;
    let exe = exe.to_string_lossy();
    if exe.contains(['"', '\n']) {
        bail!("the binary path cannot be used in an authorized_keys command");
    }
    Ok(format!(
        "restrict,from=\"{from}\",command=\"{exe} host gate\" {key}"
    ))
}

/// Adds `line` to `file` unless that key is already there. True when added.
pub(crate) fn append_authorized(file: &Path, line: &str) -> Result<bool> {
    let blob = line.split_whitespace().rev().nth(1).unwrap_or("");
    let existing = std::fs::read_to_string(file).unwrap_or_default();
    if !blob.is_empty()
        && existing
            .lines()
            .any(|l| l.split_whitespace().any(|w| w == blob))
    {
        return Ok(false);
    }
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
        std::fs::set_permissions(parent, std::fs::Permissions::from_mode(DIR_MODE))?;
    }
    let mut out = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .mode(FILE_MODE)
        .open(file)?;
    if !existing.is_empty() && !existing.ends_with('\n') {
        out.write_all(b"\n")?;
    }
    out.write_all(format!("{line}\n").as_bytes())?;
    Ok(true)
}

pub fn authorize(key: Option<&str>, from: Option<&str>) -> Result<()> {
    let (Some(key), Some(from)) = (key, from) else {
        bail!(
            "usage: hq host authorize --key '<ssh public key>' --from <address of the machine that will connect>"
        );
    };
    let home = home()?;
    let exe = std::env::current_exe().context("finding this binary")?;
    let line = authorized_line(&exe.canonicalize().unwrap_or(exe), key, from)?;
    let file = home.join(".ssh/authorized_keys");
    if append_authorized(&file, &line)? {
        println!(
            "key added to {}: it can call the host through `hq host gate`, from {from} only",
            file.display()
        );
    } else {
        println!("that key is already in {}", file.display());
    }
    println!("The key can start any command as you; treat it like an ssh login.");
    Ok(())
}

/// `hq host authorize --gate-key <key> --from <address> [label]`: lets one server call this
/// machine's TCP gate. The file is private and read on every connection.
pub fn authorize_gate(
    gate_key: Option<&str>,
    from: Option<&str>,
    label: Option<&str>,
) -> Result<()> {
    let (Some(key), Some(from)) = (gate_key, from) else {
        bail!(
            "usage: hq host authorize --gate-key '<public key from hq host gate-key>' --from <this server's address on the tunnel> [label]"
        );
    };
    let sources = from
        .split(',')
        .map(|a| {
            a.trim()
                .parse::<std::net::IpAddr>()
                .with_context(|| format!("{a:?} is not an address"))
        })
        .collect::<Result<Vec<_>>>()?;
    let file = match hq_core::config::HqConfig::load() {
        Ok(config) => hq_tools::agent_host::gate_authorized_keys_path(&config.agent_host),
        Err(_) => home()?.join(".hq/gate_authorized_keys"),
    };
    let added = hq_gate::append_authorized(&file, key, &sources, label.unwrap_or("server"))
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    if added {
        println!(
            "key added to {}: it can call the TCP gate, from {from} only",
            file.display()
        );
    } else {
        println!("that key is already in {}", file.display());
    }
    println!("The gate runs only when agent_host.gate_listen is set, on one tunnel address.");
    println!(
        "The key can start commands as you, inside the agent sandbox; treat it like an ssh login."
    );
    Ok(())
}

/// A host name for this machine: its hostname as HQ's name rules allow it.
pub(crate) fn default_host_name(hostname: &str) -> String {
    let mut name: String = hostname
        .to_ascii_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    name = name.trim_matches('-').to_string();
    if !name.chars().next().is_some_and(|c| c.is_ascii_lowercase()) {
        name.insert_str(0, "host-");
    }
    name.truncate(32);
    if hq_tools::agent_host::pairing::valid_host_name(&name) {
        name
    } else {
        "machine".to_string()
    }
}

/// Runs on the machine that will host agents: installs the service and prints
/// the join code to give to the HQ.
pub fn join(name: Option<&str>, addr: Option<&str>) -> Result<()> {
    use hq_tools::agent_host::pairing::{Join, encode_join, valid_host_name};
    let name = match name {
        Some(n) if valid_host_name(n) => n.to_string(),
        Some(n) => bail!(
            "{n:?} is not a usable host name: lowercase letters, digits, - and _, starting with a letter"
        ),
        None => {
            let out = Command::new("hostname")
                .output()
                .context("running hostname")?;
            default_host_name(String::from_utf8_lossy(&out.stdout).trim())
        }
    };
    let addr = match addr {
        Some(a) => a.to_string(),
        None => hq_tools::agent_host::pairing::tailscale_ip()
            .context("could not ask tailscale for this machine's address. You do not need a tailnet to add a computer: run `hq bridge pair` on it (or `hq bridge join` with the phone's link), which pairs it and sets it up as a helper host. Pass --addr <tailnet address> only for the older ssh route")?,
    };
    let user = std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .context("USER is not set")?;
    install()?;
    let workspace = hq_host::ensure_workspace().context("creating the HQ folder")?;
    println!(
        "Agents started from the web run in {} by default.",
        workspace.display()
    );
    let code = encode_join(&Join {
        name: name.clone(),
        user,
        addr,
        os: std::env::consts::OS.to_string(),
    });
    println!(
        "\nThis machine is ready to host agents as '{name}'. Give your HQ this join code:\n\n  {code}\n"
    );
    println!(
        "On the HQ run `hq host add {code}` (or have its agent call the host_add tool with the code)."
    );
    println!(
        "It answers with one command, `hq host authorize ...`; run that here, then `hq host check {name}` on the HQ."
    );
    Ok(())
}

/// Runs on the HQ side: pairs the machine the join code names.
pub fn add(code: Option<&str>, gateway: Option<&str>) -> Result<()> {
    let code = code.context("usage: hq host add <join code from `hq host join`>")?;
    // Typed by the owner at this machine, so a host of the same name is replaced, and said so.
    let added = hq_tools::agent_host::pairing::add_host(code, gateway, true)?;
    if let Some(old) = &added.replaced {
        println!("Replaced the host '{}' that pointed at {old}.", added.name);
    }
    println!(
        "Host '{}' ({}) {} in the config.",
        added.name,
        added.ssh,
        if added.config_changed {
            "added"
        } else {
            "was already"
        }
    );
    println!(
        "\nRun this on that machine, so it accepts this HQ:\n\n  {}\n",
        added.authorize_command
    );
    println!("Then check it with `hq host check {}`.", added.name);
    Ok(())
}

/// Runs on the HQ side: says whether a host answers.
pub fn check(name: Option<&str>) -> Result<()> {
    let name = name.context("usage: hq host check <host name>")?;
    let result = hq_tools::agent_host::pairing::check_host(name);
    println!("{}", serde_json::to_string_pretty(&result)?);
    if result["reachable"] != true {
        std::process::exit(1);
    }
    Ok(())
}

mod signing;

#[cfg(test)]
mod tests;
