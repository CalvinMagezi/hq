//! Zero-knowledge secret delivery (`secret.deliver`) and in-memory host output redaction.
//!
//! Raw secret values arrive over the host control socket (or SSH/TCP gate), are written atomically
//! with `0600` permissions to a git-ignored `.env` file inside an allowed workspace, are registered
//! in this host's in-memory output redactor so subsequent command and session output masks them as
//! `[REDACTED:<VAR>]`, and are zeroized from ephemeral buffers immediately.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use zeroize::Zeroize;

/// Maximum variables accepted in one delivery request.
pub const MAX_VARS: usize = 64;
/// Maximum byte length of a single secret value.
pub const MAX_VALUE_BYTES: usize = 64 * 1024;
/// Maximum character length of a variable name.
pub const MAX_NAME_LEN: usize = 128;
/// Minimum byte length for a delivered secret value (or line/escaped variant) to be registered in
/// the output redactor. Prevents short non-secret values like `"1"`, `"true"`, or `"dev"` from
/// corrupting unrelated command and pane output.
pub const MIN_REDACT_LEN: usize = 8;

#[derive(Debug, Clone, Deserialize)]
pub struct SecretVarValue {
    pub name: String,
    pub value: String,
}

impl Drop for SecretVarValue {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

#[derive(Debug, Default, Deserialize)]
pub struct DeliverRepoEnvRequest {
    pub target_kind: String,
    /// Required by the targets that run in a folder (`repo_env`, `convex_env`, `vercel_env`).
    #[serde(default)]
    pub cwd: String,
    #[serde(default = "default_env_file")]
    pub env_file: String,
    pub vars: Vec<SecretVarValue>,
    /// `development`, `preview` or `production`, for the deploy-platform targets.
    #[serde(default)]
    pub environment: Option<String>,
    /// The helper session a `helper_env` delivery is staged for.
    #[serde(default)]
    pub session_id: Option<String>,
    /// Scope name of a `host_keychain` entry.
    #[serde(default)]
    pub service_name: Option<String>,
}

fn default_env_file() -> String {
    ".env.local".to_string()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliverOutcome {
    pub vars_delivered: Vec<String>,
    pub target_summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecretDeliverError {
    pub code: &'static str,
    pub message: String,
}

impl SecretDeliverError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for SecretDeliverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for SecretDeliverError {}

/// One registered secret kept only in memory on this host so output can be scrubbed.
struct RegisteredSecret {
    var_name: String,
    value: String,
}

impl Drop for RegisteredSecret {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

/// In-memory redactor that masks delivered secret values as `[REDACTED:<VAR>]`.
#[derive(Default)]
pub struct SecretRedactor {
    entries: Mutex<Vec<RegisteredSecret>>,
}

/// Builds deduplicated redaction needles for a delivered secret value:
/// - raw value (and LF-normalized form when CRLF is present)
/// - dotenv-escaped form (unwrapped from outer quotes) so `cat .env.local` is redacted
/// - JSON-escaped form (unwrapped from outer quotes) so `JSON.stringify(process.env)` is redacted
/// - each individual line of a multi-line secret meeting `MIN_REDACT_LEN`, so secrets split
///   across chunks or printed one line at a time are still redacted.
fn redaction_needles(value: &str) -> Vec<String> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut push = |candidate: String| {
        if candidate.len() >= MIN_REDACT_LEN && !seen.contains(&candidate) {
            seen.insert(candidate);
        }
    };

    push(value.to_string());

    if value.contains("\r\n") {
        push(value.replace("\r\n", "\n"));
    }

    let mut dotenv_form = format_env_value(value);
    let dotenv_inner = dotenv_form
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(&dotenv_form)
        .to_string();
    dotenv_form.zeroize();
    push(dotenv_inner);

    if let Ok(mut json_form) = serde_json::to_string(value) {
        let json_inner = json_form
            .strip_prefix('"')
            .and_then(|s| s.strip_suffix('"'))
            .unwrap_or(&json_form)
            .to_string();
        json_form.zeroize();
        push(json_inner);
    }

    if value.contains('\n') || value.contains('\r') {
        for line in value.lines() {
            push(line.to_string());
            let trimmed = line.trim();
            if trimmed != line {
                push(trimmed.to_string());
            }
        }
    }

    seen.into_iter().collect()
}

impl SecretRedactor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a secret value for `var_name`. Values shorter than [`MIN_REDACT_LEN`] are ignored
    /// so common short strings never corrupt host output. A value delivered earlier under the same
    /// name stays hidden: another project has it still, and so may an agent that is running.
    pub fn register(&self, var_name: &str, value: &str) {
        if var_name.is_empty() || value.len() < MIN_REDACT_LEN {
            return;
        }
        let needles = redaction_needles(value);
        if needles.is_empty() {
            return;
        }
        let mut entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        for needle in needles {
            if entries.iter().any(|e| e.value == needle) {
                continue;
            }
            entries.push(RegisteredSecret {
                var_name: var_name.to_string(),
                value: needle,
            });
        }
        // Match longest values first so a shorter secret or single line never partially corrupts
        // a longer secret or full multi-line block.
        entries.sort_by_key(|a| std::cmp::Reverse(a.value.len()));
    }

    /// Replaces every registered secret value in `text` with `[REDACTED:<VAR>]`.
    pub fn redact(&self, text: &str) -> String {
        let entries = self.entries.lock().unwrap_or_else(|p| p.into_inner());
        if entries.is_empty() || text.is_empty() {
            return text.to_string();
        }
        let mut out = text.to_string();
        for entry in entries.iter() {
            if out.contains(&entry.value) {
                let mask = format!("[REDACTED:{}]", entry.var_name);
                out = out.replace(&entry.value, &mask);
            }
        }
        out
    }
}

/// Global in-memory redactor for this host process.
pub fn global_redactor() -> &'static SecretRedactor {
    static REDACTOR: OnceLock<SecretRedactor> = OnceLock::new();
    REDACTOR.get_or_init(SecretRedactor::new)
}

/// Scrubs delivered secrets as `[REDACTED:<VAR>]`, then runs generic credential redaction.
pub fn redact_output(text: &str) -> String {
    let first = global_redactor().redact(text);
    hq_core::redact::redact_secrets(&first)
}

/// Scrubs only the delivered secrets (not generic credential shapes), for agent pane reads: those
/// carry what the agent drew on screen verbatim, which `redact_output` would rewrite.
pub fn redact_delivered(text: &str) -> String {
    global_redactor().redact(text)
}

/// Scrubs a multi-line sequence (such as PTY scrollback/screen rows) as a single block so
/// multi-line secrets spanning consecutive rows are redacted before splitting back into lines.
pub fn redact_lines(lines: Vec<String>) -> Vec<String> {
    if lines.is_empty() {
        return lines;
    }
    redact_delivered(&lines.join("\n"))
        .split('\n')
        .map(String::from)
        .collect()
}

/// Validates a POSIX environment variable name: `[A-Za-z_][A-Za-z0-9_]*`.
pub fn is_valid_var_name(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_NAME_LEN {
        return false;
    }
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Validates a relative `env_file` path without traversal or control characters.
fn validate_env_file(env_file: &str) -> Result<PathBuf, SecretDeliverError> {
    let trimmed = env_file.trim();
    if trimmed.is_empty() {
        return Err(SecretDeliverError::new(
            "invalid_env_file",
            "env_file cannot be empty",
        ));
    }
    if trimmed.contains('\0')
        || trimmed.contains('\n')
        || trimmed.contains('\r')
        || trimmed.contains('\\')
    {
        return Err(SecretDeliverError::new(
            "invalid_env_file",
            "env_file contains invalid characters",
        ));
    }
    let path = Path::new(trimmed);
    if path.is_absolute() {
        return Err(SecretDeliverError::new(
            "invalid_env_file",
            "env_file must be a path relative to cwd",
        ));
    }
    let mut normalized = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Normal(part) => normalized.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(SecretDeliverError::new(
                    "invalid_env_file",
                    "env_file cannot traverse outside cwd",
                ));
            }
        }
    }
    if normalized.as_os_str().is_empty() {
        return Err(SecretDeliverError::new(
            "invalid_env_file",
            "env_file must name a file",
        ));
    }
    Ok(normalized)
}

/// Checks that `cwd` is a git worktree, `rel_path` is not tracked, and `git check-ignore` ignores it.
fn verify_git_ignored(cwd: &Path, rel_path: &Path) -> Result<(), SecretDeliverError> {
    let rel_str = rel_path.to_str().ok_or_else(|| {
        SecretDeliverError::new("invalid_env_file", "env_file must be valid UTF-8")
    })?;

    let git = || {
        crate::host_git::hardened(cwd).ok_or_else(|| {
            SecretDeliverError::new("git_failed", "git is not installed on this computer")
        })
    };

    // 1. Confirm cwd is inside a git working tree.
    let inside = git()?
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .map_err(|e| {
            SecretDeliverError::new("git_failed", format!("could not run git rev-parse: {e}"))
        })?;
    if !inside.status.success() || String::from_utf8_lossy(&inside.stdout).trim() != "true" {
        return Err(SecretDeliverError::new(
            "not_a_git_repo",
            "target folder is not inside a git repository",
        ));
    }

    // 2. Refuse tracked files explicitly.
    let tracked = git()?
        .args(["ls-files", "--error-unmatch", "--", rel_str])
        .output()
        .map_err(|e| {
            SecretDeliverError::new("git_failed", format!("could not run git ls-files: {e}"))
        })?;
    if tracked.status.success() {
        return Err(SecretDeliverError::new(
            "env_file_tracked",
            format!("{rel_str} is tracked by git; refusing to write secrets into a tracked file"),
        ));
    }

    // 3. Require strict git check-ignore match (without --no-index, so tracked files also fail).
    let ignored = git()?
        .args(["check-ignore", "-q", "--", rel_str])
        .output()
        .map_err(|e| {
            SecretDeliverError::new("git_failed", format!("could not run git check-ignore: {e}"))
        })?;
    if !ignored.status.success() {
        return Err(SecretDeliverError::new(
            "env_file_not_ignored",
            format!(
                "{rel_str} is not ignored by git; add it to .gitignore before delivering secrets"
            ),
        ));
    }

    Ok(())
}

/// Formats a dotenv value safely. Simple ASCII tokens stay unquoted; values with whitespace,
/// quotes, `#`, `$`, or newlines are double-quoted with standard escapes.
fn format_env_value(value: &str) -> String {
    let is_simple = !value.is_empty()
        && value.bytes().all(|b| {
            b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'/' | b':' | b'@' | b'+')
        });
    if is_simple {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '$' => out.push_str("\\$"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// Extracts `(prefix, key)` from a dotenv assignment line, preserving `export ` if present.
fn parse_env_assignment(line: &str) -> Option<(&str, &str)> {
    let trimmed_start = line.trim_start();
    if trimmed_start.is_empty() || trimmed_start.starts_with('#') {
        return None;
    }
    let indent_len = line.len() - trimmed_start.len();
    let (export_prefix, rest) = if let Some(after) = trimmed_start.strip_prefix("export ") {
        let after_ws = after.trim_start();
        let prefix_len = line.len() - after_ws.len();
        (&line[..prefix_len], after_ws)
    } else {
        (&line[..indent_len], trimmed_start)
    };
    let eq_idx = rest.find('=')?;
    let key = rest[..eq_idx].trim_end();
    if is_valid_var_name(key) {
        Some((export_prefix, key))
    } else {
        None
    }
}

/// Upserts `vars` into `existing` dotenv text, preserving comments, blank lines, and unrelated vars.
pub(crate) fn upsert_env_content(existing: &str, vars: &[SecretVarValue]) -> String {
    let map: HashMap<&str, &str> = vars
        .iter()
        .map(|v| (v.name.as_str(), v.value.as_str()))
        .collect();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut lines: Vec<String> = Vec::new();

    for line in existing.lines() {
        if let Some((prefix, key)) = parse_env_assignment(line)
            && let Some(&val) = map.get(key)
        {
            if seen.insert(key) {
                lines.push(format!("{prefix}{key}={}", format_env_value(val)));
            }
            continue;
        }
        lines.push(line.to_string());
    }

    for var in vars {
        if seen.insert(var.name.as_str()) {
            lines.push(format!("{}={}", var.name, format_env_value(&var.value)));
        }
    }

    let mut result = lines.join("\n");
    if !result.is_empty() {
        result.push('\n');
    }
    result
}

/// Atomically writes `content` to `target` with `0600` permissions using a sibling temp file.
pub(crate) fn atomic_write_0600(target: &Path, content: &str) -> Result<(), SecretDeliverError> {
    let parent = target.parent().ok_or_else(|| {
        SecretDeliverError::new("invalid_env_file", "env_file has no parent directory")
    })?;
    let file_name = target.file_name().and_then(|n| n.to_str()).unwrap_or("env");

    // Pick a unique sibling temp filename to avoid collisions.
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let mut tmp_path = parent.join(format!(".{file_name}.hq-tmp-{pid}-{nanos}"));
    let mut attempt = 0u32;
    let mut file = loop {
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp_path)
        {
            Ok(f) => break f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 16 => {
                attempt += 1;
                tmp_path = parent.join(format!(".{file_name}.hq-tmp-{pid}-{nanos}-{attempt}"));
            }
            Err(e) => {
                return Err(SecretDeliverError::new(
                    "write_failed",
                    format!("could not create temp file: {e}"),
                ));
            }
        }
    };

    let write_res = file
        .write_all(content.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(SecretDeliverError::new(
            "write_failed",
            format!("could not write temp file: {e}"),
        ));
    }

    if let Err(e) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(SecretDeliverError::new(
            "write_failed",
            format!("could not atomically replace {}: {e}", target.display()),
        ));
    }
    let _ = fs::set_permissions(target, fs::Permissions::from_mode(0o600));
    Ok(())
}

/// Validates and delivers `repo_env` secrets, registering them in `redactor` and zeroizing inputs.
pub fn deliver_repo_env_with_redactor(
    workspace_root: &Path,
    req: &mut DeliverRepoEnvRequest,
    redactor: &SecretRedactor,
) -> Result<DeliverOutcome, SecretDeliverError> {
    let outcome = deliver_inner(workspace_root, req, redactor);
    // Promptly zeroize all secret buffers regardless of outcome.
    for v in &mut req.vars {
        v.value.zeroize();
    }
    outcome
}

/// Delivers `repo_env` secrets using the process-global redactor.
pub fn deliver_repo_env(
    workspace_root: &Path,
    req: &mut DeliverRepoEnvRequest,
) -> Result<DeliverOutcome, SecretDeliverError> {
    deliver_repo_env_with_redactor(workspace_root, req, global_redactor())
}

/// Checks the count, names and values of a delivery, whatever its target.
pub(crate) fn validate_vars(vars: &[SecretVarValue]) -> Result<(), SecretDeliverError> {
    if vars.is_empty() || vars.len() > MAX_VARS {
        return Err(SecretDeliverError::new(
            "invalid_vars",
            format!("vars must contain between 1 and {MAX_VARS} entries"),
        ));
    }
    let mut seen_names = HashSet::new();
    for v in vars {
        if !is_valid_var_name(&v.name) {
            return Err(SecretDeliverError::new(
                "invalid_var_name",
                format!("invalid environment variable name {:?}", v.name),
            ));
        }
        if !seen_names.insert(v.name.as_str()) {
            return Err(SecretDeliverError::new(
                "duplicate_var",
                format!("duplicate variable {:?}", v.name),
            ));
        }
        if v.value.len() > MAX_VALUE_BYTES || v.value.contains('\0') {
            return Err(SecretDeliverError::new(
                "invalid_var_value",
                format!("invalid value for variable {:?}", v.name),
            ));
        }
    }
    Ok(())
}

fn deliver_inner(
    workspace_root: &Path,
    req: &DeliverRepoEnvRequest,
    redactor: &SecretRedactor,
) -> Result<DeliverOutcome, SecretDeliverError> {
    if req.target_kind != "repo_env" {
        return Err(SecretDeliverError::new(
            "unsupported_target",
            format!("unsupported target_kind {:?}", req.target_kind),
        ));
    }
    validate_vars(&req.vars)?;

    // Validate cwd is inside the allowed workspace root (rejects .., symlinks out, non-dirs).
    let real_cwd = crate::workspace::resolve_inside(workspace_root, Some(&req.cwd))
        .map_err(|e| SecretDeliverError::new("invalid_cwd", e.to_string()))?;

    let rel_env = validate_env_file(&req.env_file)?;
    let target_path = real_cwd.join(&rel_env);

    // Ensure the parent directory exists and resolves strictly inside real_cwd.
    let target_parent = target_path.parent().ok_or_else(|| {
        SecretDeliverError::new("invalid_env_file", "env_file has no parent directory")
    })?;
    let real_parent = target_parent.canonicalize().map_err(|_| {
        SecretDeliverError::new(
            "invalid_env_file",
            "parent directory of env_file does not exist",
        )
    })?;
    if !real_parent.starts_with(&real_cwd) {
        return Err(SecretDeliverError::new(
            "invalid_env_file",
            "env_file parent escapes cwd via symlink",
        ));
    }

    // Refuse symlinks for the target file itself.
    if let Ok(meta) = fs::symlink_metadata(&target_path) {
        if meta.file_type().is_symlink() {
            return Err(SecretDeliverError::new(
                "invalid_env_file",
                "refusing to write secrets through a symlink",
            ));
        }
        if !meta.file_type().is_file() {
            return Err(SecretDeliverError::new(
                "invalid_env_file",
                "env_file path exists and is not a regular file",
            ));
        }
    }

    // Enforce git ignore check (rejects non-git dirs, tracked files, and non-ignored files).
    verify_git_ignored(&real_cwd, &rel_env)?;

    let mut existing = if target_path.exists() {
        fs::read_to_string(&target_path).map_err(|e| {
            SecretDeliverError::new(
                "read_failed",
                format!("could not read {}: {e}", rel_env.display()),
            )
        })?
    } else {
        String::new()
    };

    let mut updated = upsert_env_content(&existing, &req.vars);
    existing.zeroize();

    let write_res = atomic_write_0600(&target_path, &updated);
    updated.zeroize();
    write_res?;

    // Register delivered secrets in the host's in-memory output redactor.
    let mut vars_delivered = Vec::with_capacity(req.vars.len());
    for v in &req.vars {
        redactor.register(&v.name, &v.value);
        vars_delivered.push(v.name.clone());
    }

    let repo_name = real_cwd
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&req.cwd);
    let target_summary = format!("{repo_name}/{}", rel_env.display());

    Ok(DeliverOutcome {
        vars_delivered,
        target_summary,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn init_git_repo(dir: &Path) {
        let ok = Command::new("git")
            .current_dir(dir)
            .args(["init", "-q"])
            .status()
            .unwrap()
            .success();
        assert!(ok, "git init failed");
        Command::new("git")
            .current_dir(dir)
            .args(["config", "user.email", "test@example.com"])
            .status()
            .unwrap();
        Command::new("git")
            .current_dir(dir)
            .args(["config", "user.name", "Test"])
            .status()
            .unwrap();
    }

    #[test]
    fn delivers_atomically_with_0600_preserving_comments_and_unrelated_vars() {
        let ws = tempfile::tempdir().unwrap();
        let repo = ws.path().join("my-app");
        fs::create_dir_all(&repo).unwrap();
        init_git_repo(&repo);
        fs::write(repo.join(".gitignore"), ".env.local\n").unwrap();
        fs::write(
            repo.join(".env.local"),
            "# Database config\nKEEP_ME=hello\nAPI_KEY=old_val\n\n# Footer\n",
        )
        .unwrap();

        let redactor = SecretRedactor::new();
        let mut req = DeliverRepoEnvRequest {
            target_kind: "repo_env".into(),
            cwd: repo.to_string_lossy().into_owned(),
            env_file: ".env.local".into(),
            vars: vec![
                SecretVarValue {
                    name: "API_KEY".into(),
                    value: "super_secret_token_99".into(),
                },
                SecretVarValue {
                    name: "NEW_SECRET".into(),
                    value: "has spaces & $sign".into(),
                },
            ],
            ..Default::default()
        };

        let out = deliver_repo_env_with_redactor(ws.path(), &mut req, &redactor).unwrap();
        assert_eq!(out.vars_delivered, vec!["API_KEY", "NEW_SECRET"]);
        assert_eq!(out.target_summary, "my-app/.env.local");
        // Ephemeral buffers were zeroized.
        assert!(req.vars.iter().all(|v| v.value.is_empty()));

        let content = fs::read_to_string(repo.join(".env.local")).unwrap();
        assert!(content.contains("# Database config\n"));
        assert!(content.contains("KEEP_ME=hello\n"));
        assert!(content.contains("API_KEY=super_secret_token_99\n"));
        assert!(!content.contains("old_val"));
        assert!(content.contains("# Footer\n"));
        assert!(content.contains("NEW_SECRET=\"has spaces & \\$sign\"\n"));

        // Permissions are strictly 0600.
        let mode = fs::metadata(repo.join(".env.local"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);

        // Redactor masks delivered secrets with [REDACTED:<VAR>].
        let scrubbed = redactor.redact("leaked super_secret_token_99 and has spaces & $sign!");
        assert_eq!(
            scrubbed,
            "leaked [REDACTED:API_KEY] and [REDACTED:NEW_SECRET]!"
        );
    }

    #[test]
    fn refuses_tracked_and_non_ignored_files() {
        let ws = tempfile::tempdir().unwrap();
        let repo = ws.path().join("my-app");
        fs::create_dir_all(&repo).unwrap();
        init_git_repo(&repo);
        // Tracked file, even if later added to .gitignore.
        fs::write(repo.join(".env.tracked"), "A=1\n").unwrap();
        Command::new("git")
            .current_dir(&repo)
            .args(["add", ".env.tracked"])
            .status()
            .unwrap();
        fs::write(repo.join(".gitignore"), ".env.tracked\n").unwrap();

        let redactor = SecretRedactor::new();

        // 1. Tracked file must be refused.
        let mut req_tracked = DeliverRepoEnvRequest {
            target_kind: "repo_env".into(),
            cwd: repo.to_string_lossy().into_owned(),
            env_file: ".env.tracked".into(),
            vars: vec![SecretVarValue {
                name: "SECRET".into(),
                value: "val".into(),
            }],
            ..Default::default()
        };
        let err =
            deliver_repo_env_with_redactor(ws.path(), &mut req_tracked, &redactor).unwrap_err();
        assert_eq!(err.code, "env_file_tracked");

        // 2. Non-ignored file must be refused.
        let mut req_unignored = DeliverRepoEnvRequest {
            target_kind: "repo_env".into(),
            cwd: repo.to_string_lossy().into_owned(),
            env_file: ".env.local".into(),
            vars: vec![SecretVarValue {
                name: "SECRET".into(),
                value: "val".into(),
            }],
            ..Default::default()
        };
        let err =
            deliver_repo_env_with_redactor(ws.path(), &mut req_unignored, &redactor).unwrap_err();
        assert_eq!(err.code, "env_file_not_ignored");
    }

    #[test]
    fn refuses_path_traversal_and_outside_workspace() {
        let ws = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let repo = ws.path().join("my-app");
        fs::create_dir_all(&repo).unwrap();
        init_git_repo(&repo);
        fs::write(repo.join(".gitignore"), "*.local\n").unwrap();

        let redactor = SecretRedactor::new();

        // Traversal in env_file.
        let mut req_trav = DeliverRepoEnvRequest {
            target_kind: "repo_env".into(),
            cwd: repo.to_string_lossy().into_owned(),
            env_file: "../escape.local".into(),
            vars: vec![SecretVarValue {
                name: "SECRET".into(),
                value: "val".into(),
            }],
            ..Default::default()
        };
        let err = deliver_repo_env_with_redactor(ws.path(), &mut req_trav, &redactor).unwrap_err();
        assert_eq!(err.code, "invalid_env_file");

        // cwd outside workspace.
        let mut req_outside = DeliverRepoEnvRequest {
            target_kind: "repo_env".into(),
            cwd: outside.path().to_string_lossy().into_owned(),
            env_file: ".env.local".into(),
            vars: vec![SecretVarValue {
                name: "SECRET".into(),
                value: "val".into(),
            }],
            ..Default::default()
        };
        let err =
            deliver_repo_env_with_redactor(ws.path(), &mut req_outside, &redactor).unwrap_err();
        assert_eq!(err.code, "invalid_cwd");
    }

    #[test]
    fn refuses_symlink_env_file_and_symlink_parent_directory() {
        use std::os::unix::fs::symlink;

        let ws = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside_file = outside.path().join("victim.env");
        fs::write(&outside_file, "KEEP=safe\n").unwrap();

        let repo = ws.path().join("my-app");
        fs::create_dir_all(&repo).unwrap();
        init_git_repo(&repo);
        fs::write(
            repo.join(".gitignore"),
            ".env.link\nlinked_dir/.env.local\n",
        )
        .unwrap();

        // 1. Target env_file itself is a symlink pointing outside the repo.
        symlink(&outside_file, repo.join(".env.link")).unwrap();
        let redactor = SecretRedactor::new();
        let mut req_file_link = DeliverRepoEnvRequest {
            target_kind: "repo_env".into(),
            cwd: repo.to_string_lossy().into_owned(),
            env_file: ".env.link".into(),
            vars: vec![SecretVarValue {
                name: "SECRET_TOKEN".into(),
                value: "should_not_be_written_123".into(),
            }],
            ..Default::default()
        };
        let err =
            deliver_repo_env_with_redactor(ws.path(), &mut req_file_link, &redactor).unwrap_err();
        assert_eq!(err.code, "invalid_env_file");
        assert_eq!(fs::read_to_string(&outside_file).unwrap(), "KEEP=safe\n");

        // 2. Parent directory of env_file is a symlink pointing outside cwd.
        symlink(outside.path(), repo.join("linked_dir")).unwrap();
        let mut req_dir_link = DeliverRepoEnvRequest {
            target_kind: "repo_env".into(),
            cwd: repo.to_string_lossy().into_owned(),
            env_file: "linked_dir/.env.local".into(),
            vars: vec![SecretVarValue {
                name: "SECRET_TOKEN".into(),
                value: "should_not_be_written_123".into(),
            }],
            ..Default::default()
        };
        let err =
            deliver_repo_env_with_redactor(ws.path(), &mut req_dir_link, &redactor).unwrap_err();
        assert_eq!(err.code, "invalid_env_file");
        assert!(!outside.path().join(".env.local").exists());
    }

    #[test]
    fn one_name_with_a_value_per_project_hides_every_value() {
        let redactor = SecretRedactor::new();
        redactor.register("API_KEY", "value-of-the-first-project");
        redactor.register("API_KEY", "value-of-the-second-project");
        redactor.register("API_KEY", "value-of-the-second-project");
        assert_eq!(
            redactor.redact("value-of-the-first-project value-of-the-second-project"),
            "[REDACTED:API_KEY] [REDACTED:API_KEY]"
        );
        assert_eq!(redactor.entries.lock().unwrap().len(), 2);
    }

    #[test]
    fn redactor_enforces_min_length_and_masks_escaped_and_multiline_secrets() {
        let redactor = SecretRedactor::new();

        // Short values below MIN_REDACT_LEN are ignored so they never corrupt output.
        for short in ["1", "true", "dev", "1234567"] {
            redactor.register("SHORT_FLAG", short);
        }
        let benign = "status=true env=dev count=1 id=1234567";
        assert_eq!(redactor.redact(benign), benign);

        // Escaped secret: raw, dotenv-escaped, and JSON-escaped forms are all redacted.
        let special = "has spaces & $sign \"quoted\" \\slash";
        redactor.register("SPECIAL_KEY", special);
        assert_eq!(
            redactor.redact(&format!("raw={special}")),
            "raw=[REDACTED:SPECIAL_KEY]"
        );
        let dotenv_line = format!("SPECIAL_KEY={}", format_env_value(special));
        assert_eq!(
            redactor.redact(&dotenv_line),
            "SPECIAL_KEY=\"[REDACTED:SPECIAL_KEY]\""
        );
        let json_line = format!(
            "{{\"SPECIAL_KEY\":{}}}",
            serde_json::to_string(special).unwrap()
        );
        assert_eq!(
            redactor.redact(&json_line),
            "{\"SPECIAL_KEY\":\"[REDACTED:SPECIAL_KEY]\"}"
        );

        // Multi-line secret: full block, dotenv-escaped, individual lines, and redact_lines.
        let multiline = "first_secret_line_alpha\nsecond_secret_line_beta";
        redactor.register("MULTI_KEY", multiline);
        assert_eq!(
            redactor.redact(&format!("start\n{multiline}\nend")),
            "start\n[REDACTED:MULTI_KEY]\nend"
        );
        let dotenv_multi = format!("MULTI_KEY={}", format_env_value(multiline));
        assert_eq!(
            redactor.redact(&dotenv_multi),
            "MULTI_KEY=\"[REDACTED:MULTI_KEY]\""
        );
        assert_eq!(
            redactor.redact("only second_secret_line_beta leaked"),
            "only [REDACTED:MULTI_KEY] leaked"
        );

        // redact_lines redacts multi-line secrets spanning consecutive rows (agent.read_since).
        global_redactor().register("MULTI_KEY", multiline);
        let scrubbed_lines = redact_lines(vec![
            "header".into(),
            "first_secret_line_alpha".into(),
            "second_secret_line_beta".into(),
            "footer".into(),
        ]);
        assert_eq!(
            scrubbed_lines,
            vec!["header", "[REDACTED:MULTI_KEY]", "footer"]
        );
        assert!(redact_lines(Vec::new()).is_empty());
    }
}
