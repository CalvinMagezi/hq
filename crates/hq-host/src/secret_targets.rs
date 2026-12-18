//! Secret delivery targets beyond a repo env file: the host keychain, a helper session's spawn
//! environment, and the Convex and Vercel CLIs (value on stdin only).
//!
//! Every target registers the value with the output redactor before anything can print it, never
//! puts it in argv or in a file inside a worktree, and wipes its own copies when done.

use crate::exec::{self, Request};
use crate::secrets::{
    DeliverOutcome, DeliverRepoEnvRequest, SecretDeliverError, SecretRedactor, SecretVarValue,
    atomic_write_0600, deliver_repo_env_with_redactor, validate_vars,
};
use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use zeroize::{Zeroize, Zeroizing};

pub const TARGET_REPO_ENV: &str = "repo_env";
pub const TARGET_HOST_KEYCHAIN: &str = "host_keychain";
pub const TARGET_HELPER_ENV: &str = "helper_env";
pub const TARGET_CONVEX_ENV: &str = "convex_env";
pub const TARGET_VERCEL_ENV: &str = "vercel_env";

const ENVIRONMENTS: &[&str] = &["development", "preview", "production"];
const DEFAULT_SERVICE: &str = "default";
const SERVICE_PREFIX: &str = "hq.secrets";
const MAX_TOKEN_LEN: usize = 64;
const CLI_TIMEOUT_SECS: u64 = 60;
/// How much of a failed CLI's output goes into an error message.
const ERROR_SNIPPET_CHARS: usize = 300;
/// A staged helper environment that no spawn picked up is dropped after this long.
const STAGE_TTL: Duration = Duration::from_secs(30 * 60);
const MAX_STAGED_SESSIONS: usize = 32;
const FILE_VAULT_DIR: &str = ".hq/secrets";
const DIR_MODE: u32 = 0o700;

type Fail = SecretDeliverError;

fn fail(code: &'static str, message: impl Into<String>) -> Fail {
    SecretDeliverError::new(code, message)
}

/// Delivers by `target_kind`, registering values in `redactor` and wiping the request's buffers.
pub fn deliver(
    workspace_root: &Path,
    req: &mut DeliverRepoEnvRequest,
    redactor: &SecretRedactor,
) -> Result<DeliverOutcome, Fail> {
    if req.target_kind == TARGET_REPO_ENV {
        return deliver_repo_env_with_redactor(workspace_root, req, redactor);
    }
    let outcome = deliver_other(workspace_root, req, redactor);
    for v in &mut req.vars {
        v.value.zeroize();
    }
    outcome
}

fn deliver_other(
    workspace_root: &Path,
    req: &DeliverRepoEnvRequest,
    redactor: &SecretRedactor,
) -> Result<DeliverOutcome, Fail> {
    validate_vars(&req.vars)?;
    match req.target_kind.as_str() {
        TARGET_HOST_KEYCHAIN => deliver_keychain(req, redactor, system_vault()?.as_ref()),
        TARGET_HELPER_ENV => deliver_helper_env(req, redactor),
        TARGET_CONVEX_ENV | TARGET_VERCEL_ENV => {
            deliver_cli(workspace_root, req, redactor, &exec::search_path())
        }
        other => Err(fail(
            "unsupported_target",
            format!("unsupported target_kind {other:?}"),
        )),
    }
}

/// `[A-Za-z0-9._-]`, 1 to 64 characters: safe as a path part and inside a quoted command word.
fn safe_token(what: &str, value: &str) -> Result<(), Fail> {
    let ok = !value.is_empty()
        && value.len() <= MAX_TOKEN_LEN
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
    if ok {
        Ok(())
    } else {
        Err(fail(
            "invalid_target",
            format!("{what} is 1 to {MAX_TOKEN_LEN} letters, digits, '.', '_' or '-'"),
        ))
    }
}

fn parse_environment(req: &DeliverRepoEnvRequest) -> Result<Option<&str>, Fail> {
    match req.environment.as_deref().map(str::trim) {
        None | Some("") => Ok(None),
        Some(e) if ENVIRONMENTS.contains(&e) => Ok(Some(e)),
        Some(_) => Err(fail(
            "invalid_environment",
            "environment is development, preview or production",
        )),
    }
}

// Host keychain.

/// An entry name is an environment variable name, so it is never a path part or a `security` flag.
fn check_name(name: &str) -> Result<(), Fail> {
    if crate::secrets::is_valid_var_name(name) {
        Ok(())
    } else {
        Err(fail(
            "invalid_name",
            "a secret name is letters, digits and '_', and does not start with a digit",
        ))
    }
}

/// Where a keychain entry lives. The macOS Keychain on a Mac, owner-only files elsewhere.
pub trait SecretVault {
    fn put(&self, service: &str, name: &str, value: &str) -> Result<(), Fail>;
    fn get(&self, service: &str, name: &str) -> Result<Option<String>, Fail>;
    /// Removes an entry. A missing entry is not an error, so a repeat or a rollback is safe.
    fn delete(&self, service: &str, name: &str) -> Result<(), Fail>;
}

/// `0600` files under `<root>/<service>/<NAME>` in a `0700` folder: the Linux fallback.
pub struct FileVault {
    root: PathBuf,
}

impl FileVault {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn at_home() -> Result<Self, Fail> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .filter(|h| h.is_absolute())
            .ok_or_else(|| fail("no_home", "HOME is not set, so there is nowhere to keep it"))?;
        Ok(Self::new(home.join(FILE_VAULT_DIR)))
    }

    fn private_dir(&self, service: &str) -> Result<PathBuf, Fail> {
        let dir = self.root.join(service);
        fs::create_dir_all(&dir)
            .map_err(|e| fail("write_failed", format!("secrets folder: {e}")))?;
        for d in [&self.root, &dir] {
            fs::set_permissions(d, fs::Permissions::from_mode(DIR_MODE))
                .map_err(|e| fail("write_failed", format!("secrets folder: {e}")))?;
        }
        Ok(dir)
    }
}

impl SecretVault for FileVault {
    fn delete(&self, service: &str, name: &str) -> Result<(), Fail> {
        check_name(name)?;
        match fs::remove_file(self.root.join(service).join(name)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(fail(
                "delete_failed",
                format!("could not remove the entry: {e}"),
            )),
        }
    }

    fn put(&self, service: &str, name: &str, value: &str) -> Result<(), Fail> {
        check_name(name)?;
        let path = self.private_dir(service)?.join(name);
        atomic_write_0600(&path, value)
    }

    fn get(&self, service: &str, name: &str) -> Result<Option<String>, Fail> {
        check_name(name)?;
        match fs::read_to_string(self.root.join(service).join(name)) {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(fail(
                "read_failed",
                format!("could not read the entry: {e}"),
            )),
        }
    }
}

/// The macOS Keychain through `security -i`, so the value travels on stdin (hex) and never in argv.
pub struct MacKeychain {
    program: PathBuf,
}

impl MacKeychain {
    /// Finds `security` in `path`; a clean `cli_missing` error when it is not there.
    pub fn locate(path: &OsString) -> Result<Self, Fail> {
        exec::find_program("security", path, Path::new("/"))
            .map(|program| Self { program })
            .map_err(|_| {
                fail(
                    "cli_missing",
                    "the `security` tool is not installed on this computer",
                )
            })
    }

    /// `redact: false` only for reading a value back, which the host hands on and never prints.
    fn run(
        &self,
        args: &[&str],
        input: Option<Zeroizing<Vec<u8>>>,
        redact: bool,
    ) -> Result<exec::Report, Fail> {
        let mut argv = vec![self.program.to_string_lossy().into_owned()];
        argv.extend(args.iter().map(|a| a.to_string()));
        let req = Request {
            argv: &argv,
            cwd: "/",
            timeout_secs: Some(CLI_TIMEOUT_SECS),
        };
        let path = exec::search_path();
        let report = match input {
            Some(bytes) => exec::run_with_input(&req, bytes, &path),
            None if redact => exec::run(&req),
            None => exec::run_unredacted(&req, &path),
        };
        report.map_err(|e| fail("keychain_failed", e.message().to_string()))
    }
}

impl SecretVault for MacKeychain {
    fn delete(&self, service: &str, name: &str) -> Result<(), Fail> {
        check_name(name)?;
        // Exit 44 is "item not found", which a repeat or a rollback is allowed to hit.
        let r = self.run(
            &["delete-generic-password", "-s", service, "-a", name],
            None,
            true,
        )?;
        match r.exit_code {
            Some(0) | Some(44) => Ok(()),
            _ => Err(fail(
                "keychain_failed",
                "the Keychain did not remove the entry",
            )),
        }
    }

    fn put(&self, service: &str, name: &str, value: &str) -> Result<(), Fail> {
        check_name(name)?;
        if value.is_empty() {
            return Err(fail("invalid_value", "an empty value is not stored"));
        }
        let mut hex = Zeroizing::new(String::with_capacity(value.len() * 2));
        for b in value.bytes() {
            hex.push_str(&format!("{b:02x}"));
        }
        let command = Zeroizing::new(
            format!(
                "add-generic-password -U -s {service} -a {name} -X {}\n",
                hex.as_str()
            )
            .into_bytes(),
        );
        drop(hex);
        let added = self.run(&["-i"], Some(command), true)?;
        if added.exit_code != Some(0) || !added.stderr.trim().is_empty() {
            return Err(fail("keychain_failed", "the Keychain refused the entry"));
        }
        // `security -i` can exit 0 after a failed command, so the entry itself is the proof.
        let found = self.run(
            &["find-generic-password", "-s", service, "-a", name],
            None,
            true,
        )?;
        if found.exit_code == Some(0) {
            Ok(())
        } else {
            Err(fail(
                "keychain_failed",
                "the Keychain did not keep the entry",
            ))
        }
    }

    fn get(&self, service: &str, name: &str) -> Result<Option<String>, Fail> {
        check_name(name)?;
        let r = self.run(
            &["find-generic-password", "-s", service, "-a", name, "-w"],
            None,
            false,
        )?;
        if r.exit_code != Some(0) {
            return Ok(None);
        }
        // ponytail: `security -w` prints hex for data that is not plain text, so a binary secret
        // reads back hex-encoded; switch to the Security framework if such secrets appear.
        Ok(Some(r.stdout.trim_end_matches('\n').to_string()))
    }
}

/// The vault this computer uses: the macOS Keychain on a Mac, owner-only files elsewhere.
pub fn system_vault() -> Result<Box<dyn SecretVault>, Fail> {
    if cfg!(target_os = "macos") {
        Ok(Box::new(MacKeychain::locate(&exec::search_path())?))
    } else {
        Ok(Box::new(FileVault::at_home()?))
    }
}

fn keychain_service(req: &DeliverRepoEnvRequest) -> Result<String, Fail> {
    let scope = req.service_name.as_deref().unwrap_or(DEFAULT_SERVICE);
    safe_token("service_name", scope)?;
    Ok(match parse_environment(req)? {
        Some(env) => format!("{SERVICE_PREFIX}.{scope}.{env}"),
        None => format!("{SERVICE_PREFIX}.{scope}"),
    })
}

fn deliver_keychain(
    req: &DeliverRepoEnvRequest,
    redactor: &SecretRedactor,
    vault: &dyn SecretVault,
) -> Result<DeliverOutcome, Fail> {
    let service = keychain_service(req)?;
    for v in &req.vars {
        redactor.register(&v.name, &v.value);
    }
    for v in &req.vars {
        vault.put(&service, &v.name, &v.value)?;
    }
    Ok(DeliverOutcome {
        vars_delivered: req.vars.iter().map(|v| v.name.clone()).collect(),
        target_summary: format!("keychain:{service}"),
    })
}

/// Reads an entry delivered with `host_keychain`. For the host's own use, never an RPC reply.
pub fn keychain_lookup(
    vault: &dyn SecretVault,
    service_name: Option<&str>,
    environment: Option<&str>,
    name: &str,
) -> Result<Option<String>, Fail> {
    let req = DeliverRepoEnvRequest {
        target_kind: TARGET_HOST_KEYCHAIN.into(),
        cwd: String::new(),
        env_file: String::new(),
        vars: Vec::new(),
        environment: environment.map(str::to_string),
        session_id: None,
        service_name: service_name.map(str::to_string),
    };
    check_name(name)?;
    vault.get(&keychain_service(&req)?, name)
}

// Helper session environment.

struct Staged {
    at: Instant,
    vars: Vec<(String, String)>,
}

impl Drop for Staged {
    fn drop(&mut self) {
        for (_, v) in &mut self.vars {
            v.zeroize();
        }
    }
}

fn stage() -> &'static Mutex<HashMap<String, Staged>> {
    static STAGE: OnceLock<Mutex<HashMap<String, Staged>>> = OnceLock::new();
    STAGE.get_or_init(Mutex::default)
}

fn deliver_helper_env(
    req: &DeliverRepoEnvRequest,
    redactor: &SecretRedactor,
) -> Result<DeliverOutcome, Fail> {
    let session = req
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| fail("invalid_target", "session_id names the helper session"))?;
    crate::names::check_folder_name(session).map_err(|e| fail("invalid_target", e.to_string()))?;
    for v in &req.vars {
        redactor.register(&v.name, &v.value);
    }
    let mut map = stage().lock().unwrap_or_else(|p| p.into_inner());
    map.retain(|_, s| s.at.elapsed() < STAGE_TTL);
    if !map.contains_key(session) && map.len() >= MAX_STAGED_SESSIONS {
        return Err(fail(
            "too_many_staged",
            "too many helper sessions are waiting for secrets",
        ));
    }
    let entry = map.entry(session.to_string()).or_insert_with(|| Staged {
        at: Instant::now(),
        vars: Vec::new(),
    });
    entry.at = Instant::now();
    for v in &req.vars {
        entry.vars.retain(|(n, _)| n != &v.name);
        entry.vars.push((v.name.clone(), v.value.clone()));
    }
    Ok(DeliverOutcome {
        vars_delivered: req.vars.iter().map(|v| v.name.clone()).collect(),
        target_summary: format!("helper:{session}"),
    })
}

/// Adds what was staged for helper `name` to its spawn environment, once, and forgets it. The
/// values reach the process through its environment only: no file is written.
pub(crate) fn apply_staged_env(name: &str, env: &mut Vec<(String, String)>) {
    let staged = {
        let mut map = stage().lock().unwrap_or_else(|p| p.into_inner());
        map.remove(name)
    };
    let Some(mut staged) = staged else { return };
    if staged.at.elapsed() >= STAGE_TTL {
        return;
    }
    for (k, v) in std::mem::take(&mut staged.vars) {
        env.retain(|(n, _)| n != &k);
        env.push((k, v));
    }
}

// Convex and Vercel CLIs.

/// One CLI call: the words to run and whether the value goes on stdin.
fn cli_calls(kind: &str, env: Option<&str>, name: &str) -> Result<Vec<Vec<String>>, Fail> {
    let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    match kind {
        TARGET_CONVEX_ENV => {
            let mut set = words(&["npx", "--no-install", "convex", "env", "set", name]);
            match env {
                Some("production") => set.push("--prod".into()),
                Some("preview") => {
                    return Err(fail(
                        "invalid_environment",
                        "convex_env supports development and production",
                    ));
                }
                _ => {}
            }
            Ok(vec![set])
        }
        _ => {
            let env = env.ok_or_else(|| {
                fail(
                    "invalid_environment",
                    "vercel_env needs environment: development, preview or production",
                )
            })?;
            Ok(vec![
                words(&["vercel", "env", "add", name, env]),
                words(&["vercel", "env", "rm", name, env, "--yes"]),
            ])
        }
    }
}

fn output_of(report: &exec::Report, redactor: &SecretRedactor) -> String {
    let both = format!("{}\n{}", report.stderr, report.stdout);
    crate::secrets::redact_output(&redactor.redact(both.trim()))
}

fn snippet(report: &exec::Report, redactor: &SecretRedactor) -> String {
    output_of(report, redactor)
        .chars()
        .take(ERROR_SNIPPET_CHARS)
        .collect()
}

fn run_cli(argv: &[String], cwd: &str, value: &str, path: &OsString) -> Result<exec::Report, Fail> {
    let req = Request {
        argv,
        cwd,
        timeout_secs: Some(CLI_TIMEOUT_SECS),
    };
    exec::run_with_input(&req, Zeroizing::new(value.as_bytes().to_vec()), path).map_err(|e| {
        if e.code() == "program_missing" {
            fail(
                "cli_missing",
                format!(
                    "`{}` is not installed on this host, so the secret was not delivered",
                    argv[0]
                ),
            )
        } else {
            fail("target_cli_failed", e.message().to_string())
        }
    })
}

/// Sets one variable: `add` first, and when the platform says it exists, remove it and add again.
fn set_one(
    kind: &str,
    env: Option<&str>,
    var: &SecretVarValue,
    cwd: &str,
    path: &OsString,
    redactor: &SecretRedactor,
) -> Result<exec::Report, Fail> {
    let calls = cli_calls(kind, env, &var.name)?;
    let mut report = run_cli(&calls[0], cwd, &var.value, path)?;
    if report.exit_code != Some(0)
        && let Some(remove) = calls.get(1)
        && output_of(&report, redactor)
            .to_lowercase()
            .contains("already exists")
    {
        run_cli(remove, cwd, "", path)?;
        report = run_cli(&calls[0], cwd, &var.value, path)?;
    }
    if report.exit_code == Some(0) {
        return Ok(report);
    }
    Err(fail(
        "target_cli_failed",
        format!(
            "{} could not set {} (exit {}): {}",
            calls[0][0],
            var.name,
            report.exit_code.map_or("signal".into(), |c| c.to_string()),
            snippet(&report, redactor)
        ),
    ))
}

fn deliver_cli(
    workspace_root: &Path,
    req: &DeliverRepoEnvRequest,
    redactor: &SecretRedactor,
    path: &OsString,
) -> Result<DeliverOutcome, Fail> {
    let cwd = crate::workspace::resolve_inside(workspace_root, Some(&req.cwd))
        .map_err(|e| fail("invalid_cwd", e.to_string()))?;
    let cwd = cwd.to_string_lossy().into_owned();
    let env = parse_environment(req)?;
    // Registered first: whatever the CLI echoes is masked before anything reads it.
    for v in &req.vars {
        redactor.register(&v.name, &v.value);
    }
    for v in &req.vars {
        set_one(&req.target_kind, env, v, &cwd, path, redactor)?;
    }
    Ok(DeliverOutcome {
        vars_delivered: req.vars.iter().map(|v| v.name.clone()).collect(),
        target_summary: match env {
            Some(e) => format!("{}:{e}", req.target_kind),
            None => req.target_kind.clone(),
        },
    })
}

#[cfg(test)]
mod tests;
