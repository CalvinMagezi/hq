//! What HQ may grant a helper by itself (`agent_host.autonomy`), and which toolchain presets a
//! project's own files call for.
//!
//! `classify` decides from the owner's profile. This module answers the rest: a request that is
//! outside any profile but is plainly routine for the helper's own project (a package registry, a
//! build cache, a scratch folder, a test port) is approved by a fixed rule, and everything else
//! still goes to the owner. Nothing here reads the helper's reason, and nothing here can approve
//! what `classify` refused: the caller only asks it about requests `classify` answered with `Ask`.
//!
//! The rules, in the order they are applied:
//! 1. A request that matches the hard deny-list is never approved here (secret files by name,
//!    HQ's own and other agents' folders, git hooks, and the owner's `deny_paths` and `deny_hosts`).
//! 2. A host is approved when a toolchain preset lists it or the owner added it to `allow_hosts`,
//!    on the port the entry names (443 for a bare name). A raw address or `localhost` never is.
//! 3. A test or dev-server port is approved when it is not one of HQ's own, adb, Ollama or SSH.
//! 4. A path is approved when it is a scratch folder, a toolchain cache a preset lists, or inside
//!    the helper's own project folder while that folder sits in one of the owner's work folders.

use super::{
    AskReason, Capability, Decision, GrantProfile, GrantRequest, PROTECTED_LOCAL_PORTS,
    STARTER_PROFILES, SandboxDelta, expand_resource, normalize, rule_covers, split_host,
    starter_profile,
};
use crate::config::AutonomyConfig;
use std::path::{Component, Path, PathBuf};

/// Names, compared without regard to case, that mark a file as a secret wherever it sits.
const SECRET_NAMES: &[&str] = &[
    ".env",
    "secret",
    "credential",
    "private_key",
    "privatekey",
    "id_rsa",
    "id_ed25519",
    "id_ecdsa",
    ".pem",
    ".p12",
    ".pfx",
    ".keystore",
    ".jks",
    ".netrc",
    ".npmrc",
    ".pypirc",
    "service-account",
    "serviceaccount",
    "token",
    "keychain",
];

/// Scratch folders a helper may always use. The user's own `/var/folders` is not here: the
/// sandbox already shares it, and it holds other programs' temporary files.
const SCRATCH_ROOTS: &[&str] = &["/tmp", "/private/tmp", "/var/tmp", "/private/var/tmp"];

/// Inside a repository, writing these plants code that runs later, outside any sandbox.
const GIT_RUN_LATER: &[&str] = &["hooks", "config", "config.worktree"];

/// The starter profile names whose project files appear in `paths`: what a directory listing of
/// the helper's folder, or a bounded `find` below it, returned. File names only are read.
pub fn detect_stacks<S: AsRef<str>>(paths: &[S]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    let mut add = |name: &'static str| {
        if !out.contains(&name) {
            out.push(name);
        }
    };
    for raw in paths {
        let base = raw
            .as_ref()
            .trim()
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        match base.as_str() {
            "cargo.toml" => add("rust-build"),
            "package.json" | "bun.lock" | "bun.lockb" | "pnpm-lock.yaml" | "yarn.lock"
            | "package-lock.json" => add("node-build"),
            "pubspec.yaml"
            | "build.gradle"
            | "build.gradle.kts"
            | "settings.gradle"
            | "settings.gradle.kts"
            | "gradlew" => add("mobile-dev"),
            "pyproject.toml" | "requirements.txt" | "setup.py" | "pipfile" | "uv.lock" => {
                add("python-build")
            }
            _ => {}
        }
    }
    out.sort_by_key(|n| STARTER_PROFILES.iter().position(|s| s == n));
    out
}

/// Whether any of `paths` is a Gradle project file, which is when a helper's Gradle needs a home
/// of its own (`harness_session::autonomy::gradle_env`). Flutter's Android folder counts: its
/// build runs the same Gradle.
pub fn uses_gradle<S: AsRef<str>>(paths: &[S]) -> bool {
    paths.iter().any(|raw| {
        let base = raw
            .as_ref()
            .trim()
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        matches!(
            base.as_str(),
            "build.gradle"
                | "build.gradle.kts"
                | "settings.gradle"
                | "settings.gradle.kts"
                | "gradlew"
        )
    })
}

/// The sandbox change the presets in `names` stand for, resolved against `home`. An unknown name
/// adds nothing.
pub fn preset_delta(names: &[&str], home: &Path) -> SandboxDelta {
    let mut delta = SandboxDelta::default();
    for name in names {
        let Some(p) = starter_profile(name) else {
            continue;
        };
        let d = p.delta(home);
        delta.writable.extend(d.writable);
        delta.readable.extend(d.readable);
        delta.loopback_ports.extend(d.loopback_ports);
        delta.loopback_ephemeral |= d.loopback_ephemeral;
        delta.allow.extend(d.allow);
    }
    delta
}

/// What the judge knows about the session asking.
pub struct AutoContext<'a> {
    /// The home of the computer the session runs on.
    pub home: &'a Path,
    /// The folder the helper works in (its worktree), canonical.
    pub worktree: &'a Path,
    /// The repository the worktree was made from: its own folder, else the worktree.
    pub repo: &'a Path,
    /// Whether `repo` sits inside one of the owner's work folders.
    pub in_work_root: bool,
    pub cfg: &'a AutonomyConfig,
}

impl AutoContext<'_> {
    /// The folder a helper may write under: the repository when the helper works inside it (a
    /// monorepo's package folder reaches `../../node_modules`), else its own worktree. A helper in
    /// a worktree never reaches the owner's main checkout this way.
    fn project_root(&self) -> &Path {
        if self.worktree.starts_with(self.repo) {
            self.repo
        } else {
            self.worktree
        }
    }
}

/// Whether `resource`, a path, is on the hard deny-list: never approved by HQ, asked of the owner.
pub fn hard_denied_path(path: &Path, cfg: &AutonomyConfig) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    if cfg
        .deny_paths
        .iter()
        .map(|d| d.trim().to_ascii_lowercase())
        .any(|d| !d.is_empty() && lower.contains(&d))
    {
        return true;
    }
    let names: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    if names
        .iter()
        .any(|n| SECRET_NAMES.iter().any(|s| n.contains(s)))
    {
        return true;
    }
    // A repository's own folder, which holds them, and `hooks` and `config` anywhere below it: a
    // linked worktree and a submodule each have their own.
    names.iter().position(|n| n == ".git").is_some_and(|at| {
        let below = &names[at + 1..];
        below.is_empty() || below.iter().any(|n| GIT_RUN_LATER.contains(&n.as_str()))
    })
}

fn host_denied(host: &str, cfg: &AutonomyConfig) -> bool {
    cfg.deny_hosts.iter().any(|d| {
        let d = d.trim().trim_start_matches("*.").to_ascii_lowercase();
        !d.is_empty() && (host == d || host.ends_with(&format!(".{d}")))
    })
}

fn raw_address(host: &str) -> bool {
    host == "localhost"
        || host.parse::<std::net::IpAddr>().is_ok()
        || host.chars().all(|c| c.is_ascii_digit() || c == '.')
        || host.ends_with(".local")
        || host.ends_with(".internal")
}

/// Hosts the presets list, with the extra ones the owner allowed, as `(host, port)`.
fn allowed_hosts(cfg: &AutonomyConfig) -> Vec<(String, u16)> {
    let mut out: Vec<(String, u16)> = Vec::new();
    for name in STARTER_PROFILES {
        if let Some(p) = starter_profile(name) {
            out.extend(p.egress.iter().filter_map(|e| split_host(e)));
        }
    }
    out.extend(cfg.allow_hosts.iter().filter_map(|e| split_host(e)));
    out
}

fn judge_egress(req: &GrantRequest, cfg: &AutonomyConfig) -> Option<SandboxDelta> {
    let (host, port) = split_host(&req.resource)?;
    if host_denied(&host, cfg) || raw_address(&host) {
        return None;
    }
    allowed_hosts(cfg)
        .iter()
        .any(|(h, p)| *h == host && *p == port)
        .then(|| SandboxDelta {
            allow: vec![(host, port)],
            ..Default::default()
        })
}

fn judge_loopback(req: &GrantRequest) -> Option<SandboxDelta> {
    if req.resource == super::EPHEMERAL_PORTS {
        return Some(SandboxDelta {
            loopback_ephemeral: true,
            ..Default::default()
        });
    }
    let port: u16 = req.resource.trim().parse().ok()?;
    if port < 1024 || PROTECTED_LOCAL_PORTS.contains(&port) {
        return None;
    }
    Some(SandboxDelta {
        loopback_ports: vec![port],
        ..Default::default()
    })
}

fn judge_path(req: &GrantRequest, ctx: &AutoContext) -> Option<SandboxDelta> {
    let path = PathBuf::from(&req.resource);
    if hard_denied_path(&path, ctx.cfg) {
        return None;
    }
    let write = req.capability == Capability::FsWrite;
    // A home that itself sits under a scratch folder (a test machine) is still a home.
    let in_scratch =
        SCRATCH_ROOTS.iter().any(|r| path.starts_with(r)) && !path.starts_with(ctx.home);
    let in_project = ctx.in_work_root && path.starts_with(ctx.project_root());
    let in_cache = STARTER_PROFILES
        .iter()
        .filter_map(|n| starter_profile(n))
        .any(|p| covered_by_preset(&p, req, ctx.home));
    if !(in_scratch || in_project || in_cache) {
        return None;
    }
    Some(if write {
        SandboxDelta {
            writable: vec![path],
            ..Default::default()
        }
    } else {
        SandboxDelta {
            readable: vec![path],
            ..Default::default()
        }
    })
}

fn covered_by_preset(p: &GrantProfile, req: &GrantRequest, home: &Path) -> bool {
    let covers = |cap: Capability, items: &[String]| {
        items.iter().any(|raw| {
            let r = normalize(&GrantRequest {
                capability: cap,
                resource: expand_resource(cap, raw, home),
            });
            rule_covers(cap, &r.resource, req)
        })
    };
    match req.capability {
        Capability::FsWrite => covers(Capability::FsWrite, &p.writable),
        Capability::FsRead => {
            covers(Capability::FsRead, &p.readable) || covers(Capability::FsWrite, &p.writable)
        }
        _ => false,
    }
}

/// What HQ approves by itself for `req` (already normalized, its paths canonical), or `None` when
/// the owner must be asked. Call it only for a request `classify` answered with `Ask` that was
/// not a saved login.
pub fn judge(req: &GrantRequest, ctx: &AutoContext) -> Option<SandboxDelta> {
    if !ctx.cfg.auto_grants_on() {
        return None;
    }
    match req.capability {
        Capability::Egress => judge_egress(req, ctx.cfg),
        Capability::Loopback => judge_loopback(req),
        Capability::FsWrite | Capability::FsRead => judge_path(req, ctx),
    }
}

/// Whether HQ may answer an `Ask` of this kind at all: a login folder and an unsupported kind of
/// request are the owner's.
pub fn may_answer(why: AskReason) -> bool {
    matches!(why, AskReason::NoProfile | AskReason::OutsideProfile)
}

/// What `classify` said, with the judge's answer applied: an `Ask` the policy covers becomes an
/// approval. Refusals and every other ask stand.
pub fn apply(decision: Decision, req: &GrantRequest, ctx: &AutoContext) -> Decision {
    match decision {
        Decision::Ask(why) if may_answer(why) => match judge(req, ctx) {
            Some(delta) => Decision::Approve(delta),
            None => Decision::Ask(why),
        },
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> AutonomyConfig {
        AutonomyConfig::default()
    }

    fn ctx<'a>(cfg: &'a AutonomyConfig, in_work_root: bool) -> AutoContext<'a> {
        AutoContext {
            home: Path::new("/Users/me"),
            worktree: Path::new("/Users/me/Documents/HQ/worktrees/app-1"),
            repo: Path::new("/Users/me/Documents/GitHub/app"),
            in_work_root,
            cfg,
        }
    }

    fn req(capability: Capability, resource: &str) -> GrantRequest {
        normalize(&GrantRequest {
            capability,
            resource: resource.into(),
        })
    }

    #[test]
    fn project_files_pick_the_presets_in_a_fixed_order() {
        let found = detect_stacks(&[
            "./apps/web/package.json",
            "./Cargo.toml",
            "./README.md",
            "./app/build.gradle.kts",
            "pyproject.toml",
        ]);
        assert_eq!(
            found,
            vec!["mobile-dev", "node-build", "python-build", "rust-build"]
        );
        assert!(detect_stacks(&["notes.txt", "Makefile"]).is_empty());
        assert_eq!(
            detect_stacks(&["Cargo.toml", "x/Cargo.toml"]),
            ["rust-build"]
        );
    }

    #[test]
    fn a_preset_opens_its_registries_and_nothing_else() {
        let d = preset_delta(&["rust-build"], Path::new("/Users/me"));
        let hosts: Vec<_> = d.allow.iter().map(|(h, _)| h.as_str()).collect();
        assert!(hosts.contains(&"crates.io") && !hosts.contains(&"registry.npmjs.org"));
        assert!(preset_delta(&["nonsense"], Path::new("/Users/me")).is_empty());
    }

    #[test]
    fn registries_in_a_preset_are_granted_and_other_hosts_still_ask() {
        let c = cfg();
        let x = ctx(&c, true);
        for host in [
            "registry.npmjs.org",
            "crates.io",
            "pypi.org",
            "files.pythonhosted.org",
            "pub.dev",
        ] {
            assert!(
                judge(&req(Capability::Egress, host), &x).is_some(),
                "{host}"
            );
        }
        for host in [
            "example.org",
            "github.com",
            "10.0.0.5",
            "localhost",
            "169.254.169.254",
            "evil.example.com:8443",
        ] {
            assert!(
                judge(&req(Capability::Egress, host), &x).is_none(),
                "{host}"
            );
        }
    }

    #[test]
    fn the_owners_lists_extend_and_veto() {
        let mut c = cfg();
        c.allow_hosts = vec!["registry.internal-mirror.dev".into()];
        c.deny_hosts = vec!["npmjs.org".into()];
        let x = ctx(&c, true);
        assert!(judge(&req(Capability::Egress, "registry.internal-mirror.dev"), &x).is_some());
        assert!(judge(&req(Capability::Egress, "registry.npmjs.org"), &x).is_none());
    }

    #[test]
    fn test_ports_are_granted_but_hq_adb_ssh_and_low_ports_are_not() {
        let c = cfg();
        let x = ctx(&c, true);
        assert!(judge(&req(Capability::Loopback, "ephemeral"), &x).is_some());
        assert!(judge(&req(Capability::Loopback, "3000"), &x).is_some());
        for port in ["22", "5037", "11434", "80", "47480"] {
            assert!(
                judge(&req(Capability::Loopback, port), &x).is_none(),
                "{port}"
            );
        }
    }

    #[test]
    fn paths_scratch_caches_and_the_own_project_are_granted() {
        let c = cfg();
        let x = ctx(&c, true);
        for p in [
            "/tmp/build-1",
            "/private/tmp/x",
            "/Users/me/.gradle/caches",
            "/Users/me/.pub-cache/hosted/pub.dev",
            "/Users/me/Documents/HQ/worktrees/app-1/node_modules",
            "/Users/me/Documents/HQ/worktrees/app-1/apps/web/.next",
        ] {
            assert!(
                judge(&req(Capability::FsWrite, p), &x).is_some(),
                "{p} should be approved"
            );
        }
        // A helper in a worktree never reaches the owner's main checkout this way.
        assert!(
            judge(
                &req(Capability::FsWrite, "/Users/me/Documents/GitHub/app/src"),
                &x
            )
            .is_none()
        );
        // One that works inside the repository itself reaches up to its root.
        let inside = AutoContext {
            worktree: Path::new("/Users/me/Documents/GitHub/app/apps/web"),
            ..ctx(&c, true)
        };
        assert!(
            judge(
                &req(
                    Capability::FsWrite,
                    "/Users/me/Documents/GitHub/app/node_modules"
                ),
                &inside
            )
            .is_some()
        );
        assert!(
            judge(
                &req(Capability::FsRead, "/Users/me/Android/Sdk/platforms"),
                &x
            )
            .is_some()
        );
    }

    #[test]
    fn secrets_other_projects_hooks_and_system_places_always_ask() {
        let c = cfg();
        let x = ctx(&c, true);
        for p in [
            "/Users/me/Documents/HQ/worktrees/app-1/.env",
            "/Users/me/Documents/HQ/worktrees/app-1/.env.production",
            "/Users/me/Documents/HQ/worktrees/app-1/config/secrets.yaml",
            "/Users/me/Documents/HQ/worktrees/app-1/deploy/server.pem",
            "/Users/me/Documents/GitHub/app/.git/hooks/pre-commit",
            "/Users/me/Documents/GitHub/app/.git/config",
            "/Users/me/Documents/HQ/worktrees/app-1/.git/hooks/x",
            "/Users/me/Documents/GitHub/other-app/src",
            "/Users/me/Documents/Taxes",
            "/etc/hosts",
            "/tmp/service-account.json",
        ] {
            assert!(
                judge(&req(Capability::FsWrite, p), &x).is_none(),
                "{p} must ask"
            );
        }
        // Reading the git log inside the project is fine; hooks and config are not.
        assert!(
            judge(
                &req(
                    Capability::FsRead,
                    "/Users/me/Documents/HQ/worktrees/app-1/.git-notes"
                ),
                &x
            )
            .is_some()
        );
    }

    #[test]
    fn a_project_outside_the_work_folders_gets_no_project_wide_grant() {
        let c = cfg();
        let x = ctx(&c, false);
        assert!(
            judge(
                &req(
                    Capability::FsWrite,
                    "/Users/me/Documents/HQ/worktrees/app-1/node_modules"
                ),
                &x
            )
            .is_none()
        );
        assert!(judge(&req(Capability::FsWrite, "/tmp/x"), &x).is_some());
    }

    #[test]
    fn the_owners_deny_paths_win_and_the_switch_turns_the_judge_off() {
        let mut c = cfg();
        c.deny_paths = vec!["/Infra/".into()];
        let x = ctx(&c, true);
        assert!(
            judge(
                &req(
                    Capability::FsWrite,
                    "/Users/me/Documents/HQ/worktrees/app-1/infra/x"
                ),
                &x
            )
            .is_none()
        );
        let off = AutonomyConfig::off();
        let x = ctx(&off, true);
        assert!(judge(&req(Capability::Egress, "crates.io"), &x).is_none());
    }

    #[test]
    fn only_a_plain_ask_is_ever_turned_into_an_approval() {
        let c = cfg();
        let x = ctx(&c, true);
        let r = req(Capability::Egress, "crates.io");
        assert!(matches!(
            apply(Decision::Ask(AskReason::NoProfile), &r, &x),
            Decision::Approve(_)
        ));
        assert!(matches!(
            apply(Decision::Ask(AskReason::Credentials), &r, &x),
            Decision::Ask(AskReason::Credentials)
        ));
        assert!(matches!(
            apply(Decision::Ask(AskReason::Unsupported), &r, &x),
            Decision::Ask(AskReason::Unsupported)
        ));
        assert!(matches!(
            apply(
                Decision::Refuse(super::super::RefuseReason::Credentials),
                &r,
                &x
            ),
            Decision::Refuse(_)
        ));
    }

    #[test]
    fn a_repositorys_own_folder_and_what_runs_from_it_are_always_asked() {
        let c = cfg();
        let repo = Path::new("/Users/me/Documents/GitHub/app");
        let x = AutoContext {
            worktree: &repo.join("packages/a"),
            repo,
            ..ctx(&c, true)
        };
        let write = |path: &str| {
            let path = repo.join(path);
            judge(&req(Capability::FsWrite, &path.to_string_lossy()), &x).is_some()
        };
        for path in [
            ".git",
            ".git/hooks",
            ".git/config",
            ".git/worktrees/w/config.worktree",
            ".git/modules/sub/hooks/post-checkout",
        ] {
            assert!(!write(path), "{path}");
        }
        for path in ["node_modules", "packages/b", ".git/objects"] {
            assert!(write(path), "{path}");
        }
    }
}
