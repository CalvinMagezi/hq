//! HQ answers a helper's routine needs itself (`agent_host.autonomy`): the toolchain presets a
//! project's files call for, a scratch folder inside the helper's own worktree, and the parts of
//! "is this folder one of the owner's work folders" that the grant broker and the spawn tool share.
//!
//! The pure decisions are in `hq_core::grants::auto`. This file only reads what is on the
//! computer (a bounded listing of the project's folder) and builds the launch's environment.

use crate::agent_host::{ExecAsk, ExecWall, Host};
use hq_core::config::{AgentHostConfig, SandboxMode};
use hq_core::grants::{SandboxDelta, auto};
use std::path::Path;

/// Longest the project listing may take on the host.
const LIST_TIMEOUT_SECS: u64 = 5;
/// Longest the Gradle wrapper seed may take: it copies one distribution, about 130 MB.
const SEED_TIMEOUT_SECS: u64 = 60;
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

/// The project's files that name a toolchain, read from a bounded `find` on the host. `None` when
/// the host cannot say (an older host, a failed or timed-out listing): nothing is guessed.
fn project_files(host: &Host, cwd: &str) -> Option<Vec<String>> {
    let mut argv: Vec<String> = [
        "find",
        ".",
        "-maxdepth",
        LIST_DEPTH,
        "(",
        "-name",
        "node_modules",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    for pruned in ["target", ".git", ".hq-tmp"] {
        argv.extend(["-o".to_string(), "-name".to_string(), pruned.to_string()]);
    }
    argv.extend([")", "-prune", "-o", "-type", "f", "("].map(String::from));
    for (i, name) in PROJECT_FILES.iter().enumerate() {
        if i > 0 {
            argv.push("-o".to_string());
        }
        argv.extend(["-name".to_string(), (*name).to_string()]);
    }
    argv.extend([")", "-print"].map(String::from));
    let done = host
        .exec(&ExecAsk {
            argv,
            cwd: cwd.to_string(),
            timeout_secs: Some(LIST_TIMEOUT_SECS),
            wall: Some(ExecWall::Closed),
        })
        .ok()?;
    if done.timed_out {
        return None;
    }
    Some(done.stdout.lines().map(str::to_string).collect())
}

/// The file names `project_files` looks for: one per toolchain the presets know.
const PROJECT_FILES: &[&str] = &[
    "Cargo.toml",
    "package.json",
    "bun.lock",
    "bun.lockb",
    "pnpm-lock.yaml",
    "yarn.lock",
    "pubspec.yaml",
    "build.gradle",
    "build.gradle.kts",
    "settings.gradle",
    "settings.gradle.kts",
    "gradlew",
    "pyproject.toml",
    "requirements.txt",
    "uv.lock",
];

/// The toolchain presets the project in `cwd` calls for. Empty when the host cannot say.
pub(super) fn detect_presets(host: &Host, cwd: &str) -> Vec<&'static str> {
    let Some(files) = project_files(host, cwd) else {
        return Vec::new();
    };
    let lines: Vec<&str> = files.iter().map(String::as_str).collect();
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
        wall: Some(ExecWall::Closed),
    });
    match done {
        Ok(d) if !d.timed_out && d.exit_code == Some(0) => true,
        other => {
            tracing::debug!(cwd, result = ?other.map(|d| d.exit_code), "autonomy: scratch folder not made");
            false
        }
    }
}

/// The folder inside the worktree that a helper's Gradle uses as its user home.
const GRADLE_HOME_DIR: &str = ".hq-tmp/gradle";

/// The environment that gives a helper's Gradle a home inside its own worktree, so a build never
/// writes under the owner's `~/.gradle`. Gradle keeps its daemon registry, native libraries, lock
/// files and caches there, and the owner's folder also holds `init.d` scripts and credentials
/// that run or leak outside any sandbox, so it is never handed over whole. The owner's
/// downloaded dependencies stay usable through Gradle's read-only dependency cache, so a build
/// does not fetch them again.
pub(super) fn gradle_env(cwd: &str, home: Option<&Path>) -> Vec<(String, String)> {
    let mut env = vec![(
        "GRADLE_USER_HOME".to_string(),
        format!("{}/{GRADLE_HOME_DIR}", cwd.trim_end_matches('/')),
    )];
    if let Some(home) = home {
        env.push((
            "GRADLE_RO_DEP_CACHE".to_string(),
            format!(
                "{}/.gradle/caches",
                home.to_string_lossy().trim_end_matches('/')
            ),
        ));
    }
    env
}

/// Copies the Gradle distribution each wrapper file in the project names from the owner's
/// `~/.gradle/wrapper/dists` into the helper's Gradle home, so `./gradlew` does not download it
/// again for every worktree. A copy on write where the filesystem has one. Best effort: a miss
/// only means the wrapper downloads it (`services.gradle.org` is in the Gradle preset).
const SEED_WRAPPER: &str = r#"
src="$1/.gradle/wrapper/dists"
dst="$(pwd)/.hq-tmp/gradle/wrapper/dists"
[ -d "$src" ] || exit 0
find . -maxdepth 6 \( -name node_modules -o -name .git -o -name .hq-tmp -o -name build \) -prune -o \
    -name gradle-wrapper.properties -type f -print 2>/dev/null |
while IFS= read -r props; do
  dist=$(sed -n 's#^distributionUrl=.*/\(gradle-[^/]*\)\.zip.*$#\1#p' "$props" | head -n 1)
  [ -n "$dist" ] || continue
  [ -d "$src/$dist" ] || continue
  [ -e "$dst/$dist" ] && continue
  mkdir -p "$dst" || continue
  cp -cR "$src/$dist" "$dst/" 2>/dev/null || cp -R "$src/$dist" "$dst/" 2>/dev/null || true
done
exit 0
"#;

/// Makes the helper's Gradle home and seeds its wrapper distribution. Best effort, like
/// [`prepare_scratch`], which must have run first.
pub(super) fn prepare_gradle_home(host: &Host, cwd: &str, home: &Path) -> bool {
    let done = host.exec(&ExecAsk {
        argv: vec![
            "sh".into(),
            "-c".into(),
            format!("mkdir -p {GRADLE_HOME_DIR} && {{ {SEED_WRAPPER}\n}}"),
            "sh".into(),
            home.to_string_lossy().into_owned(),
        ],
        cwd: cwd.to_string(),
        timeout_secs: Some(SEED_TIMEOUT_SECS),
        wall: Some(ExecWall::Closed),
    });
    match done {
        Ok(d) if !d.timed_out && d.exit_code == Some(0) => true,
        other => {
            tracing::debug!(cwd, result = ?other.map(|d| d.exit_code), "autonomy: gradle home not made");
            false
        }
    }
}

/// What a launch in `cwd` adds to the helper's environment for Gradle: nothing unless the project
/// is a Gradle project, the scratch folder is in use, and the host answered. Resolved here, on
/// the host's own view of `cwd` and home, because that is where the build runs.
pub(super) fn gradle_launch_env(
    cfg: &AgentHostConfig,
    host: &Host,
    cwd: &str,
) -> Vec<(String, String)> {
    if !scratch_wanted(cfg) {
        return Vec::new();
    }
    let Some(files) = project_files(host, cwd) else {
        return Vec::new();
    };
    if !auto::uses_gradle(&files) {
        return Vec::new();
    }
    let home = host
        .realpaths(&[])
        .map(|r| std::path::PathBuf::from(r.home));
    // The read-only cache is a read of the owner's folder, which only the Gradle preset opens.
    let ro_home = home.as_deref().filter(|_| cfg.autonomy.presets_on());
    if let Some(home) = &home
        && !prepare_gradle_home(host, cwd, home)
    {
        // No Gradle home: the helper keeps the owner's, as before this existed.
        return Vec::new();
    }
    gradle_env(cwd, ro_home)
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
    fn a_gradle_helper_gets_a_home_in_its_worktree_and_the_owners_downloads_read_only() {
        let env = gradle_env("/w/app/", Some(Path::new("/Users/me")));
        assert_eq!(
            env,
            vec![
                (
                    "GRADLE_USER_HOME".to_string(),
                    "/w/app/.hq-tmp/gradle".to_string()
                ),
                (
                    "GRADLE_RO_DEP_CACHE".to_string(),
                    "/Users/me/.gradle/caches".to_string()
                ),
            ]
        );
        // Never the owner's own folder as the user home, which would hand over `init.d`.
        assert!(!env[0].1.contains("/Users/me"));
        assert_eq!(gradle_env("/w/app", None).len(), 1);
    }

    #[test]
    fn only_gradle_project_files_ask_for_a_gradle_home() {
        assert!(auto::uses_gradle(&["./apps/android/settings.gradle.kts"]));
        assert!(auto::uses_gradle(&["./android/gradlew", "./pubspec.yaml"]));
        assert!(!auto::uses_gradle(&["./Cargo.toml", "./package.json"]));
        assert!(!auto::uses_gradle::<&str>(&[]));
    }

    #[test]
    fn the_wrapper_seed_copies_only_the_distribution_the_project_names() {
        use std::process::Command;
        let root = std::env::temp_dir().join(format!("hq-gradle-seed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (home, work) = (root.join("home"), root.join("work"));
        let dists = home.join(".gradle/wrapper/dists");
        for (dir, file) in [
            ("gradle-8.9-bin/abc123", "gradle-8.9/bin/gradle"),
            ("gradle-7.0-bin/def456", "gradle-7.0/bin/gradle"),
        ] {
            let path = dists.join(dir).join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "x").unwrap();
        }
        let props = work.join("apps/android/gradle/wrapper");
        std::fs::create_dir_all(&props).unwrap();
        std::fs::write(
            props.join("gradle-wrapper.properties"),
            "distributionUrl=https\\://services.gradle.org/distributions/gradle-8.9-bin.zip\n",
        )
        .unwrap();
        let run = || {
            Command::new("sh")
                .args([
                    "-c",
                    &format!("mkdir -p {GRADLE_HOME_DIR} && {{ {SEED_WRAPPER}\n}}"),
                    "sh",
                ])
                .arg(&home)
                .current_dir(&work)
                .status()
                .unwrap()
        };
        assert!(run().success());
        let seeded = work.join(GRADLE_HOME_DIR).join("wrapper/dists");
        assert!(
            seeded
                .join("gradle-8.9-bin/abc123/gradle-8.9/bin/gradle")
                .is_file()
        );
        assert!(!seeded.join("gradle-7.0-bin").exists());
        // A second run leaves what is there alone and still succeeds.
        assert!(run().success());
        // No owner distributions at all is not an error.
        std::fs::remove_dir_all(home.join(".gradle")).unwrap();
        assert!(run().success());
        let _ = std::fs::remove_dir_all(&root);
    }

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
