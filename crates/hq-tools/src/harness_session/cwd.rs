use super::*;

/// Set by the MCP gateway (never by a caller) on calls that arrive on the
/// handoff-scoped key, so `agent_host.handoff_cwd_allow` can bind them.
pub const HANDOFF_SCOPE_ARG: &str = "_hq_handoff_scope";
/// Set by the gateway, never by a caller, on a call that arrived on the tasks scope.
pub const TASKS_SCOPE_ARG: &str = "_hq_tasks_scope";
/// Who a tasks-scope write is attributed to, whatever name the caller supplies.
pub const TASKS_SCOPE_ACTOR: &str = "mcp:tasks";
/// Set by the gateway, never by a caller, on a call from a claude.ai connector grant. Its
/// value is the grant's label.
pub const CONNECTOR_ARG: &str = "_hq_connector";
/// Prefix of the name a connector grant's writes are attributed to.
pub const CONNECTOR_ACTOR: &str = "mcp:connector";

/// The connector grant's label, when the call came in on one.
pub fn connector_label(args: &Value) -> Option<&str> {
    args.get(CONNECTOR_ARG).and_then(Value::as_str)
}

/// The name a connector grant's writes are attributed to: `mcp:connector/<label>`.
pub fn connector_actor(label: &str) -> String {
    format!("{CONNECTOR_ACTOR}/{}", hq_db::tasks::clean_label(label))
}

/// Whether a scoped call may treat `name` as its own: the tasks scope's names, or this
/// connector grant's name. A tasks-scope grant writes and leases under the latter.
pub fn is_own_scope_actor(args: &Value, name: &str) -> bool {
    connector_label(args).is_some_and(|label| name == connector_actor(label))
        || is_tasks_scope_actor(name)
}

/// Whether `name` is of the connector's shape, which only a connector grant may write under.
pub fn is_connector_actor(name: &str) -> bool {
    name.to_ascii_lowercase().starts_with(CONNECTOR_ACTOR)
}

/// Whether `name` is one a tasks-scope caller writes under: the bare scope actor, or the
/// `mcp:tasks/<label>` a work lease taken on that scope is named.
pub fn is_tasks_scope_actor(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name == TASKS_SCOPE_ACTOR
        || name
            .strip_prefix(TASKS_SCOPE_ACTOR)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// Characters a shell would expand inside the path the agent is started in.
pub(super) const CWD_FORBIDDEN: [char; 4] = ['~', '$', '`', '\0'];

/// A launch needs an absolute project directory. `/` and anything shaped like a user's home are
/// refused, whichever host the session runs on, because the agent stops at its folder-trust
/// dialog there and nobody is watching the pane. `..` components and shell-expanding characters
/// are refused so the string that was checked is the string the host receives.
pub fn require_cwd(cwd: Option<&str>) -> Result<PathBuf> {
    let cwd = cwd.map(str::trim).unwrap_or_default();
    if cwd.is_empty() {
        bail!("cwd is required: name the project directory to run the session in");
    }
    if cwd.contains(CWD_FORBIDDEN) {
        bail!("cwd '{cwd}' contains '~', '$', a backtick or a NUL; name the directory literally");
    }
    let path = PathBuf::from(cwd);
    if !path.is_absolute() {
        bail!("cwd '{cwd}' is not an absolute path");
    }
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        bail!("cwd '{cwd}' contains '..'; name the directory without parent references");
    }
    let is_own_home = dirs::home_dir().is_some_and(|home| home == path);
    if is_home_shaped(&path) || is_own_home {
        bail!("cwd '{cwd}' is a home or root directory; name the project directory instead");
    }
    Ok(path)
}

/// Home directories of other machines HQ can start sessions on: `/Users/<name>` (macOS),
/// `/home/<name>` and `/root`, `/var/root`, and the HQ service user's `/opt/hq`. Also the
/// directories that only hold homes, and `/`. Components, not strings, so a trailing or doubled
/// slash cannot get past it, and case-insensitive because macOS volumes are.
pub(super) fn is_home_shaped(path: &Path) -> bool {
    let parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(p) => p.to_str().map(str::to_ascii_lowercase),
            _ => None,
        })
        .collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    matches!(
        parts.as_slice(),
        [] | ["users" | "home" | "root"] | ["users" | "home", _] | ["var", "root"] | ["opt", "hq"]
    )
}

/// Lowercase, collapse repeated slashes and drop trailing ones so `/Clients//Acme/` and
/// `/clients/acme` compare equal.
pub(super) fn normalize_fragment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.trim().to_lowercase().chars() {
        if !(c == '/' && out.ends_with('/')) {
            out.push(c);
        }
    }
    out.trim_end_matches('/').to_string()
}

/// Refuse a working directory that contains any `deny` entry, compared
/// case-insensitively after `.` and `..` are resolved (a case-insensitive
/// filesystem would otherwise let `/Clients/X` past `/clients/x`). Blank
/// entries are ignored and entries are normalized (trailing and doubled
/// slashes). The path is checked as written, so a symlink into a denied
/// directory is not caught.
pub fn check_cwd_allowed(cwd: &str, deny: &[String]) -> Result<()> {
    let normalized = normalize_fragment(
        &hq_tool_api::util::lexically_normalize(Path::new(cwd.trim())).to_string_lossy(),
    );
    let hit = deny
        .iter()
        .map(|d| (d.trim(), normalize_fragment(d)))
        .filter(|(_, n)| !n.is_empty())
        .find(|(_, n)| normalized.contains(n.as_str()));
    if let Some((entry, _)) = hit {
        bail!(
            "cwd '{cwd}' is refused by agent_host.spawn_cwd_deny (matches '{entry}'); no session was started. Pick another folder, or ask the owner to change that setting"
        );
    }
    Ok(())
}

/// A bounded caller asked for a folder outside the ones it may use. Typed so the spawn tools can
/// turn it into a request to the owner instead of a dead end.
#[derive(Debug)]
pub struct OutsideAllowedFolders {
    pub cwd: PathBuf,
}

impl std::fmt::Display for OutsideAllowedFolders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "cwd '{}' is outside agent_host.handoff_cwd_allow and the folders the owner approved; no session was started",
            self.cwd.display()
        )
    }
}

impl std::error::Error for OutsideAllowedFolders {}

/// With `allow` non-empty, the handoff key may only start sessions in or under one of its entries.
pub fn check_handoff_cwd(cwd: &Path, allow: &[String]) -> Result<()> {
    let entries: Vec<&str> = allow
        .iter()
        .map(|a| a.trim())
        .filter(|a| !a.is_empty())
        .collect();
    if entries.is_empty() || entries.iter().any(|a| cwd.starts_with(a)) {
        return Ok(());
    }
    Err(OutsideAllowedFolders {
        cwd: cwd.to_path_buf(),
    }
    .into())
}

/// Which folder list binds a caller starting a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CwdBound {
    /// The owner or a full key: only the deny list applies.
    Any,
    /// The handoff key: `handoff_cwd_allow`, when it lists anything.
    Handoff,
    /// A claude.ai connector grant: the host's own HQ folder plus `handoff_cwd_allow`.
    Connector,
}

impl CwdBound {
    /// The bound the gateway's markers put on this call.
    pub fn of(args: &Value) -> Self {
        if connector_label(args).is_some() {
            Self::Connector
        } else if is_handoff_scope(args) {
            Self::Handoff
        } else {
            Self::Any
        }
    }
}

/// A connector grant starts sessions only in folders the owner chose: an empty list means none,
/// because a hijacked conversation must not choose where an agent with a shell runs.
pub fn check_connector_cwd(cwd: &Path, allow: &[String]) -> Result<()> {
    if connector_may_spawn(allow).is_err() {
        return Err(OutsideAllowedFolders {
            cwd: cwd.to_path_buf(),
        }
        .into());
    }
    check_handoff_cwd(cwd, allow)
}

/// Whether a connector may start any session: only with a folder to start in.
pub fn connector_may_spawn(allow: &[String]) -> Result<()> {
    if allow.iter().all(|a| a.trim().is_empty()) {
        bail!(
            "a claude.ai connector can start coding sessions only in the host's HQ folder \
             (Documents/HQ) or folders listed in agent_host.handoff_cwd_allow; this host has no \
             HQ folder and the list is empty, so no session was started"
        );
    }
    Ok(())
}

/// The folders a connector may start sessions in on one host: that host's own HQ folder, the
/// same place HQ starts a session given no folder, plus whatever the owner listed.
pub fn connector_folders(
    agent_host: &hq_core::config::AgentHostConfig,
    host_hq_folder: Option<&str>,
) -> hq_core::config::AgentHostConfig {
    let mut bounded = agent_host.clone();
    let root = host_hq_folder.map(str::trim).filter(|r| !r.is_empty());
    bounded.handoff_cwd_allow.extend(root.map(str::to_string));
    bounded
}

/// `require_cwd` plus the deny list and, for a bounded caller, its allow list, from an already
/// loaded config.
pub fn require_cwd_in(
    cwd: Option<&str>,
    agent_host: &hq_core::config::AgentHostConfig,
    bound: CwdBound,
) -> Result<PathBuf> {
    let path = require_cwd(cwd)?;
    check_cwd_allowed(&path.to_string_lossy(), &agent_host.spawn_cwd_deny)?;
    match bound {
        CwdBound::Any => {}
        CwdBound::Handoff => check_handoff_cwd(&path, &agent_host.handoff_cwd_allow)?,
        CwdBound::Connector => check_connector_cwd(&path, &agent_host.handoff_cwd_allow)?,
    }
    Ok(path)
}

/// `require_cwd_in` with the config read from disk. A config that cannot be
/// read fails the check rather than skipping it.
pub fn require_allowed_cwd(cwd: Option<&str>) -> Result<PathBuf> {
    let cfg = hq_core::config::HqConfig::load().map_err(|e| {
        anyhow::anyhow!("cannot read the config to check agent_host.spawn_cwd_deny: {e}")
    })?;
    require_cwd_in(cwd, &cfg.agent_host, CwdBound::Any)
}

/// What the host says when a session's folder is not there. A remote host cannot be asked
/// beforehand, so the launch error is how a missing folder shows.
pub const MISSING_DIR_MARKER: &str = "is not an existing absolute directory";

/// Where a session starts, and why if that is not the folder that was asked for.
pub struct StartDir {
    pub path: PathBuf,
    pub note: Option<String>,
}

/// A folder name for an agent given no folder: the label or harness and the time, so two agents
/// never share one write scope.
fn own_folder_name(label: &str, harness: &str) -> String {
    let base = if label.trim().is_empty() {
        harness
    } else {
        label
    };
    let safe: String = base
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_') {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!(
        "{} {}",
        safe.trim(),
        chrono::Local::now().format("%Y-%m-%d %H%M")
    )
}

/// The name of the folder that was asked for, when it is fit to recreate inside the HQ folder.
fn requested_name(wanted: &Path) -> Option<String> {
    let name = wanted.file_name()?.to_str()?;
    hq_host::check_folder_name(name).ok().map(str::to_string)
}

/// The name the fallback folder gets: the missing folder's own name, else one unique to the agent.
fn fallback_folder_name(wanted: Option<&Path>, label: &str, harness: &str) -> String {
    wanted
        .and_then(requested_name)
        .unwrap_or_else(|| own_folder_name(label, harness))
}

/// A folder inside the machine's own HQ folder (`Documents/HQ`), made on that machine if it is
/// missing. The host resolves and creates it, so a path is never judged by this machine's OS.
/// `wanted` is the folder the caller asked for and could not have; its name is kept so one
/// project keeps one folder. With no `wanted`, the agent gets a new folder of its own.
pub fn workspace_start_dir(
    host: &dyn crate::agent_host::HostBackend,
    wanted: Option<&Path>,
    label: &str,
    harness: &str,
) -> Result<StartDir> {
    let name = fallback_folder_name(wanted, label, harness);
    let made = host.make_dir(None, &name).map_err(|e| {
        anyhow::anyhow!(
            "no usable folder was given and host '{}' could not prepare its HQ folder ({e}); pass cwd",
            host.name()
        )
    })?;
    let path = made["path"].as_str().map(PathBuf::from).ok_or_else(|| {
        anyhow::anyhow!("host '{}' did not say which folder it made", host.name())
    })?;
    let note = match wanted {
        Some(w) => format!(
            "{} does not exist on host '{}', so the session started in {} instead.",
            w.display(),
            host.name(),
            path.display()
        ),
        None => format!(
            "No cwd was given, so the session started in {} on host '{}'.",
            path.display(),
            host.name()
        ),
    };
    Ok(StartDir {
        path,
        note: Some(note),
    })
}

/// Whether a launch error says the folder was missing.
pub fn is_missing_dir_error(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains(MISSING_DIR_MARKER)
}

/// Whether a tool call arrived on the tasks scope. That scope may file and edit tasks but
/// must not reach anything else, so task tools that would otherwise write to an agent's
/// mailbox, attribute a write to a name the caller picked, or set routing tags skip it.
pub fn is_tasks_scope(args: &Value) -> bool {
    args.get(TASKS_SCOPE_ARG).and_then(Value::as_bool) == Some(true)
}

/// Whether a task write must mail no one: not an agent mailbox behind a tag or assignee, and
/// not the owner's chat. The tasks scope and every claude.ai connector grant write this way, so
/// text from a Claude conversation (which may have read a hostile page) reaches an agent only
/// when the agent looks at the task, never as a message pushed at it. The owner needs no
/// approval for these writes because of it.
pub fn writes_no_mail(args: &Value) -> bool {
    is_tasks_scope(args) || connector_label(args).is_some()
}

/// Whether a tool call arrived on the handoff-scoped key.
pub fn is_handoff_scope(args: &Value) -> bool {
    args.get(HANDOFF_SCOPE_ARG).and_then(Value::as_bool) == Some(true)
}

/// Vault folders that hold the owner's identity, threads and databases.
const VAULT_PRIVATE_DIRS: [&str; 3] = ["_system", "_threads", "_data"];

fn absolute_normalized(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    hq_tool_api::util::lexically_normalize(&absolute)
}

fn lowercase_parts(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            std::path::Component::Normal(p) => Some(p.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect()
}

/// Case-insensitive `starts_with`, because macOS volumes are.
fn is_inside(path: &Path, root: &Path) -> bool {
    let (path, root) = (lowercase_parts(path), lowercase_parts(root));
    path.len() >= root.len() && path[..root.len()] == root[..]
}

/// A session on the machine that holds the vault may not start in the vault, in HQ's config
/// directory, or in a private vault folder: the agent could rewrite identity files or the config.
/// A folder that merely contains the vault is refused too, unless it is a git checkout (a repo
/// with its vault in `.vault/` is the normal development layout). Sessions on other hosts are
/// unaffected, since the vault path means nothing on another machine. Paths are compared as
/// written, so a symlink into the vault is not caught.
pub fn check_cwd_outside_vault(
    cwd: &Path,
    host: &str,
    default_host: &str,
    vault: &Path,
) -> Result<()> {
    let host = if host.is_empty() { default_host } else { host };
    if host != hq_core::config::NATIVE_HOST && host != hq_core::config::LOCAL_HOST {
        return Ok(());
    }
    let cwd = absolute_normalized(cwd);
    let vault = absolute_normalized(vault);
    let hq_dir = absolute_normalized(&hq_core::config::HqConfig::hq_dir());
    let private = VAULT_PRIVATE_DIRS
        .iter()
        .any(|d| is_inside(&cwd, &vault.join(d)));
    let is_vault = lowercase_parts(&cwd) == lowercase_parts(&vault);
    let holds_vault = is_inside(&vault, &cwd) && !cwd.join(".git").is_dir();
    if private || is_vault || holds_vault || is_inside(&cwd, &hq_dir) {
        bail!(
            "cwd '{}' is the HQ vault, HQ's config directory, a folder that holds the vault, or one of its private folders; name the project directory instead. No session was started.",
            cwd.display()
        );
    }
    Ok(())
}

#[cfg(test)]
mod vault_guard_tests {
    use super::*;

    const VAULT: &str = "/srv/hq/.vault";

    fn check(cwd: &str, host: &str) -> Result<()> {
        check_cwd_outside_vault(Path::new(cwd), host, "native", Path::new(VAULT))
    }

    #[test]
    fn the_vault_its_ancestors_and_its_private_folders_are_refused_on_the_vault_host() {
        for cwd in [
            VAULT,
            "/srv/hq",
            "/srv",
            "/srv/hq/.vault/_system",
            "/srv/hq/.vault/_threads/x",
            "/srv/hq/.vault/../.vault",
            "/SRV/HQ/.Vault/_System",
        ] {
            assert!(check(cwd, "").is_err(), "{cwd}");
            assert!(check(cwd, "local").is_err(), "{cwd}");
        }
        let hq_dir = hq_core::config::HqConfig::hq_dir();
        assert!(
            check(&hq_dir.display().to_string(), "").is_err(),
            "HQ's config directory"
        );
    }

    #[test]
    fn project_directories_and_other_hosts_are_unaffected() {
        assert!(check("/srv/hq/.vault/Notebooks/Projects/site", "").is_ok());
        assert!(check("/srv/projects/app", "").is_ok());
        assert!(check("/srv/hq-oss", "native").is_ok());
        assert!(
            check(VAULT, "laptop").is_ok(),
            "a remote host's paths are its own"
        );
        assert!(check("/workspace/projects/app", "laptop").is_ok());
    }

    #[test]
    fn a_git_checkout_that_contains_the_vault_is_allowed_but_its_vault_is_not() {
        let repo = tempfile::TempDir::new().unwrap();
        std::fs::create_dir(repo.path().join(".git")).unwrap();
        let vault = repo.path().join(".vault");
        std::fs::create_dir(&vault).unwrap();
        assert!(check_cwd_outside_vault(repo.path(), "", "native", &vault).is_ok());
        assert!(check_cwd_outside_vault(&vault, "", "native", &vault).is_err());
        assert!(check_cwd_outside_vault(&vault.join("_system"), "", "native", &vault).is_err());
        let plain = tempfile::TempDir::new().unwrap();
        let inner = plain.path().join("vault");
        assert!(check_cwd_outside_vault(plain.path(), "", "native", &inner).is_err());
    }
}

#[cfg(test)]
mod fallback_tests {
    use super::*;

    #[test]
    fn a_missing_folder_keeps_its_name_so_one_project_keeps_one_folder() {
        let name =
            fallback_folder_name(Some(Path::new("/srv/clients/Agent-HQ")), "", "claude-code");
        assert_eq!(name, "Agent-HQ");
    }

    #[test]
    fn no_folder_gives_each_agent_a_folder_of_its_own_named_for_its_label_or_harness() {
        let labelled = fallback_folder_name(None, "auth/refactor", "claude-code");
        assert!(labelled.starts_with("auth-refactor "), "{labelled}");
        let bare = fallback_folder_name(None, "  ", "codex");
        assert!(bare.starts_with("codex "), "{bare}");
        assert!(
            hq_host::check_folder_name(&labelled).is_ok()
                && hq_host::check_folder_name(&bare).is_ok()
        );
    }

    #[test]
    fn an_unfit_missing_name_falls_back_to_the_agent_folder() {
        let name = fallback_folder_name(Some(Path::new("/srv/we$ird")), "job", "pi");
        assert!(name.starts_with("job "), "{name}");
    }

    #[test]
    fn the_host_launch_error_for_a_missing_folder_is_recognised() {
        let e = anyhow::anyhow!("working directory /nope is not an existing absolute directory");
        assert!(is_missing_dir_error(&e));
        assert!(!is_missing_dir_error(&anyhow::anyhow!(
            "harness binary not found"
        )));
    }
}
