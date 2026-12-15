//! HQ answers a helper's routine needs itself (`agent_host.autonomy`): the toolchain presets a
//! project's files call for, a scratch folder inside the helper's own worktree, and the parts of
//! "is this folder one of the owner's work folders" that the grant broker and the spawn tool share.
//!
//! The pure decisions are in `hq_core::grants::auto`. This file only reads what is on the
//! computer (a bounded listing of the project's folder) and builds the launch's environment.

use crate::agent_host::{ExecAsk, Host};
use hq_core::config::{AgentHostConfig, SandboxMode};
use hq_core::grants::{SandboxDelta, auto};
use std::path::Path;

/// Longest the project listing may take on the host.
const LIST_TIMEOUT_SECS: u64 = 5;
/// How far below the project's folder the listing looks, so a monorepo's `apps/web/package.json`
/// is found and a dependency folder is not walked.
const LIST_DEPTH: &str = "3";
/// The folder inside the worktree that a helper's `TMPDIR` points at.
pub(super) const SCRATCH_DIR: &str = ".hq-tmp";
const SCRATCH_ENV: &str = "TMPDIR";

/// Whether `path` is inside one of the owner's work folders: the usual places projects live plus
/// `agent_host.host_run_work_roots`. Decided by name only, like the commands that run with no card.
pub(crate) fn in_work_root(cfg: &AgentHostConfig, path: &str) -> bool {
    hq_core::work_folder::is_work_folder(path, &cfg.host_run_work_roots)
}

/// Whether a caller bound to a list of folders may start a helper in `folder` with no card: the
/// owner's `agent_host.autonomy.silent_spawn` is on and the folder is inside one of their work
/// folders. A folder that merely looks like a project (a download, a scratch folder) still asks.
pub(crate) fn trusted_start(cfg: &AgentHostConfig, folder: &Path) -> bool {
    cfg.autonomy.silent_spawn_on() && in_work_root(cfg, &folder.to_string_lossy())
}

/// The toolchain presets the project in `cwd` calls for, read from a bounded `find` on the host.
/// Empty when the host cannot say (an older host, a failed listing): nothing is guessed.
pub(super) fn detect_presets(host: &Host, cwd: &str) -> Vec<&'static str> {
    let argv: Vec<String> = [
        "find",
        ".",
        "-maxdepth",
        LIST_DEPTH,
        "(",
        "-name",
        "node_modules",
        "-o",
        "-name",
        "target",
        "-o",
        "-name",
        ".git",
        "-o",
        "-name",
        ".hq-tmp",
        ")",
        "-prune",
        "-o",
        "-type",
        "f",
        "(",
        "-name",
        "Cargo.toml",
        "-o",
        "-name",
        "package.json",
        "-o",
        "-name",
        "bun.lock",
        "-o",
        "-name",
        "bun.lockb",
        "-o",
        "-name",
        "pnpm-lock.yaml",
        "-o",
        "-name",
        "yarn.lock",
        "-o",
        "-name",
        "pubspec.yaml",
        "-o",
        "-name",
        "build.gradle",
        "-o",
        "-name",
        "build.gradle.kts",
        "-o",
        "-name",
        "settings.gradle",
        "-o",
        "-name",
        "settings.gradle.kts",
        "-o",
        "-name",
        "pyproject.toml",
        "-o",
        "-name",
        "requirements.txt",
        "-o",
        "-name",
        "uv.lock",
        ")",
        "-print",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let Ok(done) = host.exec(&ExecAsk {
        argv,
        cwd: cwd.to_string(),
        timeout_secs: Some(LIST_TIMEOUT_SECS),
    }) else {
        return Vec::new();
    };
    if done.timed_out {
        return Vec::new();
    }
    let lines: Vec<&str> = done.stdout.lines().collect();
    auto::detect_stacks(&lines)
}

/// What a launch in `cwd` is handed by the presets: the registries and caches the project's own
/// files call for. Empty when presets are off or nothing is recognised.
pub(super) fn preset_grants(
    cfg: &AgentHostConfig,
    host: &Host,
    cwd: &str,
    home: &Path,
) -> SandboxDelta {
    if !cfg.autonomy.presets_on() {
        return SandboxDelta::default();
    }
    let found = detect_presets(host, cwd);
    if found.is_empty() {
        return SandboxDelta::default();
    }
    tracing::debug!(cwd, presets = ?found, "autonomy: toolchain presets attached at launch");
    auto::preset_delta(&found, home)
}

/// Whether a helper's `TMPDIR` is moved into its worktree: only under HQ's own sandbox, where the
/// shared temporary folder is the one place a tool keeps hitting a wall.
pub(super) fn scratch_wanted(cfg: &AgentHostConfig) -> bool {
    cfg.autonomy.scratch_tmp_on() && cfg.sandbox.mode == SandboxMode::Process
}

/// The `TMPDIR` pair for a session working in `cwd`.
pub(super) fn scratch_env(cwd: &str) -> (String, String) {
    (
        SCRATCH_ENV.to_string(),
        format!("{}/{SCRATCH_DIR}", cwd.trim_end_matches('/')),
    )
}

/// Makes the scratch folder in `cwd` and keeps git from ever seeing it. Best effort: a failure is
/// logged and the helper simply keeps the shared temporary folder (the variable is dropped).
pub(super) fn prepare_scratch(host: &Host, cwd: &str) -> bool {
    let script = format!(
        "mkdir -p {SCRATCH_DIR} && {{ x=$(git rev-parse --git-path info/exclude 2>/dev/null) \
         && [ -n \"$x\" ] && mkdir -p \"$(dirname \"$x\")\" \
         && {{ grep -qxF '/{SCRATCH_DIR}/' \"$x\" 2>/dev/null || printf '%s\\n' '/{SCRATCH_DIR}/' >> \"$x\"; }}; true; }}"
    );
    let done = host.exec(&ExecAsk {
        argv: vec!["sh".into(), "-c".into(), script],
        cwd: cwd.to_string(),
        timeout_secs: Some(LIST_TIMEOUT_SECS),
    });
    match done {
        Ok(d) if !d.timed_out && d.exit_code == Some(0) => true,
        other => {
            tracing::debug!(cwd, result = ?other.map(|d| d.exit_code), "autonomy: scratch folder not made");
            false
        }
    }
}

/// Codex confines itself with its own Seatbelt profile, and a sandbox cannot be applied inside
/// another: under HQ's sandbox it fails with `sandbox_apply: Operation not permitted`, and the
/// helper wastes its turns retrying or switching harness. HQ's sandbox is the boundary, so Codex is
/// told not to add a second one. Only while HQ's own sandbox is on, and never over a profile that
/// sets it itself.
pub(super) fn with_outer_sandbox(
    mut args: Vec<String>,
    kind: &str,
    cfg: &AgentHostConfig,
    hq_sandbox_on: bool,
) -> Vec<String> {
    if kind != "codex"
        || !cfg.autonomy.enabled
        || !hq_sandbox_on
        || cfg.sandbox.mode != SandboxMode::Process
        || args.iter().any(|a| a.contains("sandbox_mode"))
    {
        return args;
    }
    // A flag of the program itself comes before a subcommand such as `resume`.
    let at = args
        .iter()
        .position(|a| a == "resume")
        .unwrap_or(args.len());
    args.splice(
        at..at,
        [
            "-c".to_string(),
            "sandbox_mode=\"danger-full-access\"".to_string(),
        ],
    );
    args
}

/// Adds `more` to `base`, each entry once.
pub(super) fn merge_delta(base: &mut SandboxDelta, more: SandboxDelta) {
    for p in more.writable {
        if !base.writable.contains(&p) {
            base.writable.push(p);
        }
    }
    for p in more.readable {
        if !base.readable.contains(&p) {
            base.readable.push(p);
        }
    }
    for p in more.loopback_ports {
        if !base.loopback_ports.contains(&p) {
            base.loopback_ports.push(p);
        }
    }
    base.loopback_ephemeral |= more.loopback_ephemeral;
    for a in more.allow {
        if !base.allow.contains(&a) {
            base.allow.push(a);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_work_folder_starts_a_helper_without_a_card_until_the_owner_turns_it_off() {
        let mut cfg = AgentHostConfig::default();
        let p = Path::new("/Users/me/Documents/GitHub/hq-oss");
        assert!(trusted_start(&cfg, p));
        assert!(!trusted_start(
            &cfg,
            Path::new("/Users/me/Downloads/hq-oss")
        ));
        assert!(!trusted_start(
            &cfg,
            Path::new("/Users/me/Documents/GitHub")
        ));
        cfg.host_run_work_roots = vec!["~/Work".into()];
        assert!(trusted_start(&cfg, Path::new("/Users/me/Work/app")));
        cfg.autonomy.silent_spawn = false;
        assert!(!trusted_start(&cfg, p));
    }

    #[test]
    fn the_scratch_variable_names_a_folder_inside_the_worktree() {
        assert_eq!(
            scratch_env("/Users/me/Documents/HQ/worktrees/app/hs-1/"),
            (
                "TMPDIR".to_string(),
                "/Users/me/Documents/HQ/worktrees/app/hs-1/.hq-tmp".to_string()
            )
        );
    }

    #[test]
    fn scratch_follows_the_switch_and_the_sandbox_mode() {
        let mut cfg = AgentHostConfig::default();
        assert!(scratch_wanted(&cfg));
        cfg.sandbox.mode = SandboxMode::None;
        assert!(!scratch_wanted(&cfg));
        cfg.sandbox.mode = SandboxMode::Process;
        cfg.autonomy.scratch_tmp = false;
        assert!(!scratch_wanted(&cfg));
    }

    #[test]
    fn codex_is_told_not_to_nest_a_sandbox_inside_hqs_and_only_then() {
        let cfg = AgentHostConfig::default();
        let fresh = || vec!["--no-daemon".to_string(), "-c".into(), "x=1".into()];
        let on = with_outer_sandbox(fresh(), "codex", &cfg, true);
        assert_eq!(on[3..], ["-c", "sandbox_mode=\"danger-full-access\""]);
        // Before the `resume` subcommand, not after it.
        let resumed = with_outer_sandbox(
            vec!["--no-daemon".into(), "resume".into(), "--last".into()],
            "codex",
            &cfg,
            true,
        );
        assert_eq!(resumed[1..3], ["-c", "sandbox_mode=\"danger-full-access\""]);
        assert_eq!(resumed[3], "resume");
        // Other harnesses, an unsandboxed start, the switch and a profile's own setting leave it.
        assert_eq!(with_outer_sandbox(fresh(), "claude", &cfg, true), fresh());
        assert_eq!(with_outer_sandbox(fresh(), "codex", &cfg, false), fresh());
        let off = AgentHostConfig {
            autonomy: hq_core::config::AutonomyConfig::off(),
            ..Default::default()
        };
        assert_eq!(with_outer_sandbox(fresh(), "codex", &off, true), fresh());
        let mut own = fresh();
        own.push("sandbox_mode=\"read-only\"".into());
        assert_eq!(with_outer_sandbox(own.clone(), "codex", &cfg, true), own);
    }

    #[test]
    fn merging_never_repeats_an_entry() {
        let mut base = SandboxDelta {
            allow: vec![("crates.io".into(), 443)],
            ..Default::default()
        };
        merge_delta(
            &mut base,
            SandboxDelta {
                allow: vec![("crates.io".into(), 443), ("pypi.org".into(), 443)],
                loopback_ephemeral: true,
                ..Default::default()
            },
        );
        assert_eq!(base.allow.len(), 2);
        assert!(base.loopback_ephemeral);
    }

    #[test]
    fn helper_worktrees_and_the_usual_places_are_work_roots() {
        let cfg = AgentHostConfig::default();
        assert!(in_work_root(&cfg, "/Users/me/Documents/GitHub/hq-oss"));
        assert!(in_work_root(
            &cfg,
            "/Users/me/Documents/HQ/worktrees/hq-oss/hs-1"
        ));
        assert!(!in_work_root(&cfg, "/Users/me/Downloads/thing"));
        assert!(!in_work_root(&cfg, "/Users/me/Documents/HQ"));
    }
}
