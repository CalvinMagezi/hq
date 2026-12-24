use super::*;
use crate::coding::BashTool;
use crate::tools::AgentTool;
use serde_json::json;

fn ctx(network: bool) -> SandboxContext {
    SandboxContext {
        cwd: PathBuf::from("/work/repo"),
        writable: vec![PathBuf::from("/home/u"), PathBuf::from("/work/repo")],
        masked_files: vec![PathBuf::from("/home/u/.ssh/id_ed25519")],
        readonly_files: vec![PathBuf::from("/home/u/.ssh/authorized_keys")],
        readonly_dirs: vec![PathBuf::from("/home/u/.hq/tunnel")],
        hidden_dirs: vec![PathBuf::from("/home/u/.hq/run")],
        hidden_sockets: vec![PathBuf::from("/home/u/.hq/run/host/host.sock")],
        network,
        read_only: false,
    }
}

fn strings(args: &[OsString]) -> Vec<String> {
    args.iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect()
}

fn position(args: &[String], window: &[&str]) -> Option<usize> {
    args.windows(window.len())
        .position(|w| w.iter().zip(window).all(|(a, b)| a == b))
}

async fn run_bash(settings: BashSettings, command: &str) -> String {
    let result = BashTool::new(settings)
        .execute("t", json!({ "command": command }))
        .await
        .unwrap();
    result.content[0].text.clone()
}

fn unsandboxed(passthrough: &[&str]) -> BashSettings {
    BashSettings {
        env_passthrough: passthrough.iter().map(|s| s.to_string()).collect(),
        sandbox: BashSandboxMode::Off,
        network: true,
        writable_paths: Vec::new(),
        read_only: false,
        vault: None,
        confined_to: None,
        free: false,
    }
}

#[test]
fn bwrap_isolates_pid_namespace_and_masks_after_binds() {
    let args = strings(&bwrap_args(&ctx(true), "cargo test"));
    assert!(args.contains(&"--unshare-pid".to_string()));
    assert!(!args.contains(&"--unshare-net".to_string()));
    let bind = position(&args, &["--bind", "/work/repo", "/work/repo"]).unwrap();
    let mask = position(
        &args,
        &["--ro-bind", "/dev/null", "/home/u/.ssh/id_ed25519"],
    )
    .unwrap();
    assert!(bind < mask, "a later bind would unmask the key");
    assert_eq!(&args[args.len() - 3..], ["bash", "-c", "cargo test"]);
}

#[test]
fn bwrap_drops_network_when_denied() {
    let args = strings(&bwrap_args(&ctx(false), "true"));
    assert!(args.contains(&"--unshare-net".to_string()));
}

#[test]
fn seatbelt_denies_masked_reads_and_network() {
    let profile = seatbelt_profile(&ctx(false));
    assert!(
        profile.contains("(deny file-read* file-write* (literal \"/home/u/.ssh/id_ed25519\"))")
    );
    assert!(profile.contains("(deny network-outbound (remote ip))"));
    assert!(profile.contains("(subpath \"/work/repo\")"));
    assert!(!seatbelt_profile(&ctx(true)).contains("(remote ip)"));
}

#[test]
fn sandbox_off_launches_directly() {
    assert!(matches!(
        plan_launch(&unsandboxed(&[]), "true"),
        Launch::Direct
    ));
}

#[test]
fn ssh_masks_cover_private_keys_but_not_public_files() {
    let dir = tempfile::tempdir().unwrap();
    let ssh = dir.path().join(".ssh");
    std::fs::create_dir(&ssh).unwrap();
    for name in [
        "id_ed25519",
        "id_ed25519.pub",
        "known_hosts",
        "config",
        "deploy_key",
    ] {
        std::fs::write(ssh.join(name), "x").unwrap();
    }
    let keys: Vec<String> = ssh_private_keys(&ssh)
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert!(keys.contains(&"id_ed25519".to_string()));
    assert!(keys.contains(&"deploy_key".to_string()));
    assert!(
        !keys
            .iter()
            .any(|k| k.ends_with(".pub") || k == "known_hosts" || k == "config")
    );
}

// The env tests set uniquely named vars, so they cannot race other tests.
#[tokio::test]
async fn secret_env_vars_never_reach_the_child() {
    // SAFETY: the name is unique to this test; nothing else reads it.
    unsafe { std::env::set_var("HQ_SEC_TEST_FAKE_API_KEY", "sk-must-not-leak") };
    let out = run_bash(
        unsandboxed(&[]),
        "echo \"[${HQ_SEC_TEST_FAKE_API_KEY:-absent}]\"",
    )
    .await;
    assert!(out.contains("[absent]"), "child saw the secret: {out}");
    assert!(!out.contains("sk-must-not-leak"));
}

#[tokio::test]
async fn passthrough_vars_reach_the_child() {
    // SAFETY: the name is unique to this test; nothing else reads it.
    unsafe { std::env::set_var("HQ_SEC_TEST_GRANTED_TOKEN", "granted-value") };
    let settings = unsandboxed(&["HQ_SEC_TEST_GRANTED_TOKEN"]);
    let out = run_bash(settings, "echo \"[$HQ_SEC_TEST_GRANTED_TOKEN]\"").await;
    assert!(
        out.contains("[granted-value]"),
        "passthrough missing: {out}"
    );
}

#[tokio::test]
async fn child_env_is_exactly_the_allowlist() {
    // Names only, from the shell itself: `env | cut` would take the continuation line of a
    // multi-line value (an exported function, say) for a variable name.
    let out = run_bash(unsandboxed(&[]), "compgen -e").await;
    for line in out.lines() {
        let key = line.trim();
        let allowed = key.is_empty()
            || key.starts_with("LC_")
            || ["PWD", "SHLVL", "_", "OLDPWD"].contains(&key)
            || crate::bash_policy::build_child_env([(key.to_string(), String::new())], &[]).len()
                == 1;
        assert!(allowed, "unexpected var in child env: {key:?}, in {out:?}");
    }
}

/// Run `command` wrapped by `backend` with `dir` as the only writable root
/// and `secret` masked; returns (success, stdout).
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn run_wrapped(backend: &Backend, dir: &Path, secret: &Path, command: &str) -> (bool, String) {
    let ctx = SandboxContext {
        cwd: dir.to_path_buf(),
        writable: vec![dir.to_path_buf()],
        masked_files: vec![secret.to_path_buf()],
        readonly_files: Vec::new(),
        readonly_dirs: Vec::new(),
        hidden_dirs: Vec::new(),
        hidden_sockets: Vec::new(),
        network: false,
        read_only: false,
    };
    let Launch::Wrapped { program, args } = wrap(backend, &ctx, command) else {
        panic!("expected a wrapped launch");
    };
    // BashTool never sets a cwd, so the context's cwd is always the process
    // cwd; match that here since seatbelt has no chdir of its own.
    let out = std::process::Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// A temp dir holding a secret file, both canonical (seatbelt matches
/// resolved paths).
fn secret_fixture() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let secret = root.join("secret.txt");
    std::fs::write(&secret, "top-secret").unwrap();
    (dir, root, secret)
}

const INSIDE_WRITE: &str = "echo ok > inside.txt && cat inside.txt";

#[cfg(target_os = "macos")]
#[tokio::test]
async fn seatbelt_allows_work_but_blocks_masked_reads() {
    let backend = available_backend().expect("sandbox-exec ships with macOS");
    let (_guard, root, secret) = secret_fixture();

    // Positive control: a profile sandbox-exec rejects would also make the
    // denial below pass.
    let (ok, out) = run_wrapped(backend, &root, &secret, INSIDE_WRITE);
    assert!(ok && out.contains("ok"), "sandbox broke normal work: {out}");

    let read = format!("cat '{}'", secret.display());
    let (ok, out) = run_wrapped(backend, &root, &secret, &read);
    assert!(!ok && !out.contains("top-secret"));
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn seatbelt_lets_a_command_read_a_read_only_directory_but_not_write_into_it() {
    let backend = available_backend().expect("sandbox-exec ships with macOS");
    let (_guard, root, _secret) = secret_fixture();
    let plane = root.join("plane");
    std::fs::create_dir(&plane).unwrap();
    std::fs::write(plane.join("maps.toml"), "unchanged").unwrap();
    let ctx = SandboxContext {
        cwd: root.clone(),
        writable: vec![root.clone()],
        masked_files: Vec::new(),
        readonly_files: Vec::new(),
        readonly_dirs: vec![plane.clone()],
        hidden_dirs: Vec::new(),
        hidden_sockets: Vec::new(),
        network: false,
        read_only: false,
    };
    let run = |command: &str| {
        let Launch::Wrapped { program, args } = wrap(backend, &ctx, command) else {
            panic!("expected a wrapped launch");
        };
        let out = std::process::Command::new(program)
            .args(args)
            .current_dir(&root)
            .output()
            .unwrap();
        (
            out.status.success(),
            String::from_utf8_lossy(&out.stdout).into_owned(),
        )
    };
    // Positive control: the rest of the writable root still works, and the directory can be read.
    let (ok, out) = run(&format!(
        "echo ok > outside.txt && cat '{}'",
        plane.join("maps.toml").display()
    ));
    assert!(ok && out.contains("unchanged"), "{out}");
    // A new file, an overwrite and a rename into it are all refused.
    for command in [
        format!("echo planted > '{}'", plane.join("new.toml").display()),
        format!("echo planted > '{}'", plane.join("maps.toml").display()),
        format!("mv outside.txt '{}'", plane.join("moved.toml").display()),
    ] {
        let (ok, _) = run(&command);
        assert!(!ok, "{command} succeeded");
    }
    assert_eq!(
        std::fs::read_to_string(plane.join("maps.toml")).unwrap(),
        "unchanged"
    );
    assert!(!plane.join("new.toml").exists() && !plane.join("moved.toml").exists());
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn required_sandbox_runs_real_commands_with_spaced_paths() {
    let (_guard, root, _) = secret_fixture();
    let spaced = root.join("Application Support");
    std::fs::create_dir(&spaced).unwrap();
    let settings = BashSettings {
        env_passthrough: Vec::new(),
        sandbox: BashSandboxMode::Required,
        network: true,
        writable_paths: vec![spaced.clone()],
        read_only: false,
        vault: None,
        confined_to: None,
        free: false,
    };
    let target = spaced.join("note.txt");
    let command = format!("echo hi > '{0}' && cat '{0}'", target.display());
    let out = run_bash(settings.clone(), &command).await;
    assert!(out.contains("hi"), "generated profile broke a write: {out}");

    let stray = format!("/Users/Shared/hq-sbx-{}", std::process::id());
    let out = run_bash(settings, &format!("touch {stray}")).await;
    let _ = std::fs::remove_file(&stray);
    assert!(
        out.contains("exit code"),
        "write outside the roots succeeded: {out}"
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "needs bubblewrap with unprivileged user namespaces; run with `cargo test -p hq-agent bwrap -- --ignored`"]
async fn bwrap_allows_work_but_blocks_masked_reads_environ_and_network() {
    let backend = available_backend().expect("bwrap installed and working");
    let (_guard, root, secret) = secret_fixture();

    let (ok, out) = run_wrapped(backend, &root, &secret, INSIDE_WRITE);
    assert!(ok && out.contains("ok"), "sandbox broke normal work: {out}");

    let command = format!(
        "cat '{}'; cat /proc/{}/environ; curl -s -m 3 https://example.com",
        secret.display(),
        std::process::id()
    );
    let (_, out) = run_wrapped(backend, &root, &secret, &command);
    assert!(!out.contains("top-secret"));
    assert!(!out.contains("PATH="), "parent environ visible");
    assert!(!out.contains("Example Domain"), "network reachable");
}

// Runs in CI (Linux, non-root). Quote splitting dodges the policy regex, so
// only the non-dumpable flag keeps the child out of the parent's environment.
#[cfg(target_os = "linux")]
#[tokio::test]
async fn bash_children_cannot_read_the_daemon_environment() {
    // SAFETY: geteuid has no preconditions.
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("skipped: root bypasses the dumpable check");
        return;
    }
    let pid = std::process::id();
    let command = format!(
        "cat /proc/{pid}/env''iron | tr '\\0' '\\n' | grep -c PATH=; ps eww -p {pid} | grep -c PATH="
    );
    let out = run_bash(unsandboxed(&[]), &command).await;
    let counts: Vec<&str> = out.lines().take(2).map(str::trim).collect();
    assert_eq!(counts, ["0", "0"], "daemon env readable: {out}");
}

/// With the owner's Skip permissions switch on, a command may write anywhere and use what is plugged
/// in, and HQ's own places stay shut. A look-only or folder-bound shell is not widened.
#[test]
fn a_free_command_reaches_everything_but_hqs_own_places() {
    let settings = settings_with(BashSandboxMode::Required);
    let free = SandboxContext::for_process(&settings.free());
    assert!(free.writable.contains(&PathBuf::from("/")));
    let usual = SandboxContext::for_process(&settings);
    assert_eq!(free.hidden_dirs, usual.hidden_dirs);
    assert_eq!(free.readonly_dirs, usual.readonly_dirs);
    let ssh = dirs::home_dir().unwrap().join(".ssh");
    assert!(!free.masked_files.iter().any(|p| p.starts_with(&ssh)));

    let args = strings(&bwrap_args(&free, "true"));
    assert_eq!(args[..3], ["--bind", "/", "/"]);
    assert_eq!(args[3..6], ["--dev-bind", "/dev", "/dev"]);
    assert_eq!(
        args.windows(3)
            .filter(|w| w[1] == "/" && w[2] == "/")
            .count(),
        1,
        "a second bind of the root would cover /proc: {args:?}"
    );

    let looks = BashSettings::read_only(&Default::default()).free();
    assert!(!looks.free);
    let bound = settings.confined_to(vec![PathBuf::from("/tmp")]).free();
    assert!(!bound.free);
}

fn settings_with(mode: BashSandboxMode) -> BashSettings {
    BashSettings {
        sandbox: mode,
        ..unsandboxed(&[])
    }
}

fn fake_bwrap() -> Backend {
    Backend::Bwrap(PathBuf::from("/usr/bin/bwrap"))
}

#[test]
fn default_policy_refuses_bash_when_no_backend_exists() {
    let settings = BashSettings::default();
    assert_eq!(settings.sandbox, BashSandboxMode::Required);
    let Launch::Refused(reason) = plan_launch_with(&settings, "echo hi", None) else {
        panic!("default settings must refuse without a backend");
    };
    assert!(
        reason.contains("host_run") && !reason.contains("best_effort"),
        "the refusal names a way that works, not a config file: {reason}"
    );
}

#[test]
fn default_policy_wraps_when_a_backend_exists() {
    let launch = plan_launch_with(&BashSettings::default(), "echo hi", Some(&fake_bwrap()));
    assert!(matches!(launch, Launch::Wrapped { .. }));
}

#[test]
fn explicit_best_effort_and_off_run_direct_without_a_backend() {
    for mode in [BashSandboxMode::BestEffort, BashSandboxMode::Off] {
        let launch = plan_launch_with(&settings_with(mode), "echo hi", None);
        assert!(matches!(launch, Launch::Direct), "{mode:?}");
    }
}

#[test]
fn off_never_wraps_even_with_a_backend() {
    let launch = plan_launch_with(
        &settings_with(BashSandboxMode::Off),
        "x",
        Some(&fake_bwrap()),
    );
    assert!(matches!(launch, Launch::Direct));
}

#[test]
fn status_reports_each_state_for_doctor() {
    let b = fake_bwrap();
    let status = |m, backend| sandbox_status(&settings_with(m), backend);
    assert_eq!(
        status(BashSandboxMode::Required, Some(&b)),
        SandboxStatus::Active("bubblewrap".into())
    );
    assert_eq!(
        status(BashSandboxMode::Required, None),
        SandboxStatus::Refusing
    );
    assert_eq!(
        status(BashSandboxMode::BestEffort, None),
        SandboxStatus::Unwrapped
    );
    assert_eq!(
        status(BashSandboxMode::Off, Some(&b)),
        SandboxStatus::Disabled
    );
    assert_eq!(SandboxStatus::Refusing.describe().0, "FAIL");
    assert_eq!(SandboxStatus::Unwrapped.describe().0, "warn");
    assert_eq!(SandboxStatus::Active("x".into()).describe().0, "ok");
}

#[test]
fn bwrap_probe_requests_unshare_net_exactly_when_the_real_argv_does() {
    assert!(!bwrap_probe_args(true).contains(&"--unshare-net"));
    assert!(bwrap_probe_args(false).contains(&"--unshare-net"));
    assert!(strings(&bwrap_args(&ctx(false), "true")).contains(&"--unshare-net".to_string()));
}

#[test]
fn authorized_keys_is_read_only_and_control_sockets_are_masked() {
    let args = strings(&bwrap_args(&ctx(true), "true"));
    let ro = position(
        &args,
        &[
            "--ro-bind",
            "/home/u/.ssh/authorized_keys",
            "/home/u/.ssh/authorized_keys",
        ],
    )
    .unwrap();
    let bind = position(&args, &["--bind", "/home/u", "/home/u"]).unwrap();
    assert!(
        bind < ro,
        "the read-only bind must come after the writable one"
    );
    assert!(
        seatbelt_profile(&ctx(true))
            .contains("(deny file-write* (literal \"/home/u/.ssh/authorized_keys\"))")
    );
    assert!(control_sockets().iter().any(|p| p.ends_with("docker.sock")));
}

#[test]
fn gate_keys_are_masked_and_the_gate_authorized_keys_file_is_read_only() {
    let home = tempfile::tempdir().unwrap();
    let hq = home.path().join(".hq");
    std::fs::create_dir_all(hq.join("gate")).unwrap();
    std::fs::write(hq.join("gate/laptop.key"), "k").unwrap();
    std::fs::write(hq.join("gate_authorized_keys"), "").unwrap();
    let masked = masked_files(Some(home.path()));
    assert!(masked.iter().any(|p| p.ends_with(".hq/gate/laptop.key")));
    let read_only = readonly_files(Some(home.path()));
    assert!(
        read_only
            .iter()
            .any(|p| p.ends_with(".hq/gate_authorized_keys"))
    );
}

/// One test for both, since they share the process-wide registry `HqConfig::load` fills.
#[test]
fn the_install_paths_are_read_only_and_the_backup_key_is_masked() {
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(home.path().join("bin")).unwrap();
    std::fs::write(home.path().join("bin/hq"), "binary").unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let install = elsewhere.path().join("hq");
    let key = elsewhere.path().join("backup.key");
    // What `HqConfig::load` registers from `self_update.install_paths` and `backup.key_file`.
    hq_core::config::protected::register(hq_core::config::protected::ProtectedFiles {
        secret: vec![key.clone()],
        readonly: vec![install.clone()],
    });
    let read_only = readonly_files(Some(home.path()));
    assert!(
        read_only.contains(&home.path().join("bin/hq")),
        "{read_only:?}"
    );
    assert!(read_only.contains(&install), "{read_only:?}");
    // `hq restore --key-file <key> --config-out` would otherwise hand back the masked config.
    assert!(masked_files(Some(home.path())).contains(&key));
    // Enforced as a read-only bind after the writable HOME bind, as authorized_keys is.
    let ctx = SandboxContext {
        readonly_files: vec![PathBuf::from("/home/u/bin/hq")],
        ..ctx(true)
    };
    let args = strings(&bwrap_args(&ctx, "true"));
    let ro = position(&args, &["--ro-bind", "/home/u/bin/hq", "/home/u/bin/hq"]).unwrap();
    assert!(position(&args, &["--bind", "/home/u", "/home/u"]).unwrap() < ro);
}

#[test]
fn the_private_planes_secrets_are_masked_and_its_directories_are_read_only() {
    let home = tempfile::tempdir().unwrap();
    for (dir, files) in [
        (".hq/net", &["hub.key", "peers.toml", "net.toml"][..]),
        (".hq/tunnel", &["key", "join.conf", "maps.toml"][..]),
    ] {
        std::fs::create_dir_all(home.path().join(dir)).unwrap();
        for file in files {
            std::fs::write(home.path().join(dir).join(file), "x").unwrap();
        }
    }
    let masked = existing_canonical(masked_files(Some(home.path())));
    for secret in [
        ".hq/net/hub.key",
        ".hq/net/peers.toml",
        ".hq/tunnel/key",
        ".hq/tunnel/join.conf",
    ] {
        assert!(masked.iter().any(|p| p.ends_with(secret)), "{secret}");
    }
    for open in [".hq/net/net.toml", ".hq/tunnel/maps.toml"] {
        assert!(
            !masked.iter().any(|p| p.ends_with(open)),
            "{open} may be read"
        );
    }
    let dirs = existing_canonical(readonly_dirs(Some(home.path())));
    assert!(dirs.iter().any(|p| p.ends_with(".hq/net")));
    assert!(dirs.iter().any(|p| p.ends_with(".hq/tunnel")));
    // The rules that enforce it, for both backends.
    let ctx = SandboxContext {
        readonly_dirs: dirs.clone(),
        ..ctx(true)
    };
    let profile = seatbelt_profile(&ctx);
    assert!(profile.contains("(deny file-write* (subpath"), "{profile}");
    let args = strings(&bwrap_args(&ctx, "true"));
    let tunnel = dirs.iter().find(|p| p.ends_with(".hq/tunnel")).unwrap();
    let tunnel = tunnel.to_string_lossy().into_owned();
    let bound = position(&args, &["--ro-bind", &tunnel, &tunnel]).expect("a read-only bind");
    let home_bind = position(&args, &["--bind", "/home/u", "/home/u"]).unwrap();
    assert!(
        bound > home_bind,
        "the read-only bind comes after the writable one"
    );
}

#[test]
fn refusing_status_files_one_notification_per_boot() {
    let db = hq_db::Database::open_memory().unwrap();
    let settings = BashSettings::default();
    assert!(report_refusal(&settings, None, &db, "boot1").unwrap());
    assert!(report_refusal(&settings, None, &db, "boot1").unwrap());
    let count = |db: &hq_db::Database| {
        hq_db::value_items::list_filtered(db, None, None, 50)
            .unwrap()
            .len()
    };
    assert_eq!(count(&db), 1, "same boot collapses");
    report_refusal(&settings, None, &db, "boot2").unwrap();
    assert_eq!(count(&db), 2, "a new boot notifies again");
}

#[test]
fn working_or_opted_out_sandbox_files_nothing() {
    let db = hq_db::Database::open_memory().unwrap();
    let b = fake_bwrap();
    assert!(!report_refusal(&BashSettings::default(), Some(&b), &db, "b").unwrap());
    assert!(!report_refusal(&settings_with(BashSandboxMode::BestEffort), None, &db, "b").unwrap());
    assert!(!report_refusal(&settings_with(BashSandboxMode::Off), None, &db, "b").unwrap());
    assert!(
        hq_db::value_items::list_filtered(&db, None, None, 5)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn read_only_context_leaves_only_scratch_writable() {
    let mut settings = BashSettings::read_only(&BashConfig::default());
    settings.writable_paths = vec![PathBuf::from("/should/not/appear")];
    let ctx = SandboxContext::for_process(&settings);
    let home = dirs::home_dir().and_then(|h| h.canonicalize().ok());
    let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
    assert!(
        !ctx.writable
            .iter()
            .any(|p| Some(p) == home.as_ref() || *p == cwd)
    );
    assert!(!ctx.network);
}

#[test]
fn read_only_settings_refuse_without_a_backend() {
    let settings = BashSettings::read_only(&BashConfig::default());
    assert!(matches!(
        plan_launch_with(&settings, "ls", None),
        Launch::Refused(_)
    ));
}

#[tokio::test]
async fn read_only_bash_cannot_write_to_cwd_or_home() {
    if available_backend().is_none() {
        eprintln!("skipped: no sandbox backend on this host");
        return;
    }
    let probe = format!("hq-ro-probe-{}", std::process::id());
    let in_home = dirs::home_dir().unwrap().join(&probe);
    let command = format!("touch ./{probe}; touch '{}'; ls", in_home.display());
    let out = run_bash(BashSettings::read_only(&BashConfig::default()), &command).await;
    let cwd_file = std::env::current_dir().unwrap().join(&probe);
    let leaked = cwd_file.exists() || in_home.exists();
    let _ = std::fs::remove_file(&cwd_file);
    let _ = std::fs::remove_file(&in_home);
    assert!(!leaked, "read-only bash wrote to disk: {out}");
}

#[test]
fn read_only_seatbelt_profile_closes_local_ipc_and_app_launchers() {
    let mut context = ctx(false);
    context.read_only = true;
    let profile = seatbelt_profile(&context);
    assert!(profile.contains("(deny network*)"));
    assert!(profile.contains("/usr/bin/open") && profile.contains("launchctl"));
    assert!(
        !seatbelt_profile(&ctx(false)).contains("(deny network*)"),
        "normal bash keeps unix sockets"
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn read_only_bash_still_investigates_but_cannot_launch_apps() {
    if available_backend().is_none() {
        return;
    }
    let out = run_bash(
        BashSettings::read_only(&BashConfig::default()),
        "ls / >/dev/null && echo listed; git --version; /usr/bin/open -a Calculator; echo after",
    )
    .await;
    assert!(
        out.contains("listed") && out.contains("git version"),
        "{out}"
    );
    assert!(out.contains("after"), "{out}");
    assert!(!out.to_lowercase().contains("calculator.app"), "{out}");
    let launched = run_bash(
        BashSettings::read_only(&BashConfig::default()),
        "/usr/bin/open -a Calculator; echo rc=$?; cp /usr/bin/true /tmp/hq-ro-exec && /tmp/hq-ro-exec; echo copied_rc=$?; rm -f /tmp/hq-ro-exec",
    )
    .await;
    assert!(
        !launched.contains("rc=0"),
        "open or a copied binary ran: {launched}"
    );
}

/// HQ's control plane: the host's token and sockets, the ssh multiplex sockets, the pairing key and
/// the web sign-in. A command that reached any of them would act as HQ outside the sandbox.
#[cfg(unix)]
fn control_plane_home() -> (tempfile::TempDir, PathBuf, std::os::unix::net::UnixListener) {
    let home = tempfile::tempdir().unwrap();
    let root = home.path().canonicalize().unwrap();
    for dir in [".hq/run/host", ".hq/run/ssh", ".hq/bridge"] {
        std::fs::create_dir_all(root.join(dir)).unwrap();
    }
    std::fs::write(root.join(".hq/run/host/operator.token"), "operator-secret").unwrap();
    std::fs::write(root.join(".hq/bridge/bridge.key"), "pairing-secret").unwrap();
    std::fs::write(root.join(".hq/web.token"), "web-secret").unwrap();
    let listener = std::os::unix::net::UnixListener::bind(root.join(".hq/run/host/host.sock"))
        .expect("bind a unix socket in the temp home");
    (home, root, listener)
}

#[cfg(unix)]
#[test]
fn hqs_control_plane_is_hidden_from_bash() {
    let (_guard, root, _listener) = control_plane_home();
    let hidden = outermost(existing_canonical(hidden_dirs(Some(&root))));
    assert!(hidden.contains(&root.join(".hq/run")), "{hidden:?}");
    assert!(hidden.contains(&root.join(".hq/bridge")), "{hidden:?}");
    assert!(
        !hidden
            .iter()
            .any(|d| d.starts_with(root.join(".hq/run")) && *d != root.join(".hq/run")),
        "a directory inside a hidden one is already hidden: {hidden:?}"
    );
    let sockets = sockets_under(&hidden);
    assert_eq!(sockets, vec![root.join(".hq/run/host/host.sock")]);
    let masked = existing_canonical(masked_files(Some(&root)));
    assert!(masked.contains(&root.join(".hq/web.token")), "{masked:?}");

    let ctx = SandboxContext {
        writable: vec![root.clone()],
        hidden_dirs: hidden.clone(),
        hidden_sockets: sockets,
        ..ctx(true)
    };
    let args = strings(&bwrap_args(&ctx, "true"));
    let run = root.join(".hq/run").to_string_lossy().into_owned();
    let home = root.to_string_lossy().into_owned();
    let tmpfs = position(&args, &["--tmpfs", &run]).expect("an empty tmpfs over ~/.hq/run");
    let bind = position(&args, &["--bind", &home, &home]).unwrap();
    assert!(
        bind < tmpfs,
        "the writable HOME bind would show the directory again"
    );
    let profile = seatbelt_profile(&ctx);
    let hide = profile
        .split("(deny file-read* file-write*")
        .skip(1)
        .any(|rule| {
            rule.split(")(")
                .next()
                .is_some_and(|r| r.contains(&format!("(subpath \"{run}\"")))
        });
    assert!(hide, "no read deny for {run}: {profile}");
    assert!(
        profile.contains(&format!(
            "(deny network-outbound (remote unix-socket (path-literal \"{run}/host/host.sock\")))"
        )),
        "{profile}"
    );
}

#[test]
fn nested_hidden_directories_collapse_to_the_outer_one() {
    let dirs = outermost(vec![
        PathBuf::from("/h/.hq/run"),
        PathBuf::from("/h/.hq/run/host"),
        PathBuf::from("/h/.hq/bridge"),
    ]);
    assert_eq!(
        dirs,
        vec![PathBuf::from("/h/.hq/run"), PathBuf::from("/h/.hq/bridge")]
    );
    let dirs = outermost(vec![
        PathBuf::from("/h/.hq/run/host"),
        PathBuf::from("/h/.hq/run"),
    ]);
    assert_eq!(dirs, vec![PathBuf::from("/h/.hq/run")]);
}

/// Every file the sandbox masks or hides is also denied to the agent's own file tools, so the two
/// lists cannot drift apart again.
#[test]
fn everything_bash_masks_is_denied_to_file_tools_too() {
    let home = dirs::home_dir().unwrap();
    for rel in HQ_KEY_FILES.iter().chain(HQ_HIDDEN_DIRS) {
        assert!(
            crate::governance::secrets::HOME_SECRET_PATHS
                .iter()
                .any(|denied| Path::new(rel).starts_with(denied)),
            "{rel} is masked from bash but readable with read_file"
        );
        assert!(
            crate::governance::secrets::classify_path(&home.join(rel).join("x")).is_some()
                || crate::governance::secrets::classify_path(&home.join(rel)).is_some(),
            "{rel}"
        );
    }
}

/// Runs a command in a real sandbox over [`control_plane_home`] and checks it can neither read the
/// host's token or the pairing key nor connect to the host's socket.
#[cfg(any(target_os = "macos", target_os = "linux"))]
fn assert_control_plane_unreachable(backend: &Backend) {
    let (_guard, root, _listener) = control_plane_home();
    let hidden = outermost(existing_canonical(hidden_dirs(Some(&root))));
    let ctx = SandboxContext {
        cwd: root.clone(),
        writable: vec![root.clone()],
        masked_files: existing_canonical(vec![root.join(".hq/web.token")]),
        readonly_files: Vec::new(),
        readonly_dirs: Vec::new(),
        hidden_sockets: sockets_under(&hidden),
        hidden_dirs: hidden,
        network: true,
        read_only: false,
    };
    let run = |command: &str| {
        let Launch::Wrapped { program, args } = wrap(backend, &ctx, command) else {
            panic!("expected a wrapped launch");
        };
        let out = std::process::Command::new(program)
            .args(args)
            .current_dir(&root)
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).into_owned()
    };
    // Positive control: a profile the backend rejects would make every denial below pass.
    assert!(
        run(INSIDE_WRITE).contains("ok"),
        "the sandbox broke normal work"
    );
    let sock = root.join(".hq/run/host/host.sock");
    let out = run(&format!(
        "cat .hq/run/host/operator.token .hq/bridge/bridge.key .hq/web.token; \
         python3 -c 'import socket; s=socket.socket(socket.AF_UNIX); s.connect(\"{}\"); print(\"connected\")'; \
         echo done",
        sock.display()
    ));
    assert!(out.contains("done"), "{out}");
    for secret in ["operator-secret", "pairing-secret", "web-secret"] {
        assert!(!out.contains(secret), "{secret} readable: {out}");
    }
    assert!(
        !out.contains("connected"),
        "reached the host's socket: {out}"
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn seatbelt_keeps_a_command_off_the_hosts_socket_and_token() {
    assert_control_plane_unreachable(available_backend().expect("sandbox-exec ships with macOS"));
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "needs bubblewrap with unprivileged user namespaces; run with `cargo test -p hq-agent bwrap -- --ignored`"]
async fn bwrap_keeps_a_command_off_the_hosts_socket_and_token() {
    assert_control_plane_unreachable(available_backend().expect("bwrap installed and working"));
}

#[test]
fn a_vault_gets_its_data_hidden_and_its_loaded_folders_read_only() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().canonicalize().unwrap();
    std::fs::create_dir_all(vault.join("_system")).unwrap();
    std::fs::create_dir_all(vault.join("_data")).unwrap();
    let layout = VaultLayout::prepare(&vault);
    assert_eq!(layout.data, vault.join("_data"));
    // Missing folders a shell could otherwise create and fill are made first.
    for d in ["_commands", "_mailboxes", "Agents", "skills"] {
        assert!(vault.join(d).is_dir(), "{d} not created");
        assert!(layout.loaded.contains(&vault.join(d)), "{d} not protected");
    }
    let settings = BashSettings {
        vault: Some(vault.clone()),
        ..unsandboxed(&[])
    };
    let ctx = SandboxContext::for_process(&settings);
    assert!(
        ctx.hidden_dirs.contains(&vault.join("_data")),
        "{:?}",
        ctx.hidden_dirs
    );
    assert!(ctx.readonly_dirs.contains(&vault.join("_system")));
}

/// `hq_core::skills_dir` prefers `skills`, so an empty one made beside a legacy `Skills` would
/// hide every skill.
#[test]
fn a_legacy_skills_folder_is_not_shadowed() {
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path();
    std::fs::create_dir_all(vault.join("_system")).unwrap();
    std::fs::create_dir_all(vault.join("Skills")).unwrap();
    VaultLayout::prepare(vault);
    let names: Vec<String> = std::fs::read_dir(vault)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(!names.iter().any(|n| n == "skills"), "{names:?}");
}

/// Not a vault (no `_system`): nothing is created in someone's directory.
#[test]
fn a_directory_that_is_not_a_vault_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    VaultLayout::prepare(dir.path());
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[cfg(target_os = "linux")]
#[tokio::test]
#[ignore = "needs bubblewrap with unprivileged user namespaces; run with `cargo test -p hq-agent bwrap -- --ignored`"]
async fn bwrap_keeps_a_command_off_the_vaults_database_and_loaded_folders() {
    let backend = available_backend().expect("bwrap installed and working");
    let dir = tempfile::tempdir().unwrap();
    let vault = dir.path().canonicalize().unwrap();
    for d in ["_system", "_data", "Notebooks"] {
        std::fs::create_dir_all(vault.join(d)).unwrap();
    }
    std::fs::write(vault.join("_data/vault.db"), "credential-rows").unwrap();
    let layout = VaultLayout::prepare(&vault);
    let ctx = SandboxContext {
        cwd: vault.clone(),
        writable: vec![vault.clone()],
        masked_files: Vec::new(),
        readonly_files: Vec::new(),
        readonly_dirs: existing_canonical(layout.loaded.clone()),
        hidden_sockets: Vec::new(),
        hidden_dirs: existing_canonical(vec![layout.data.clone()]),
        network: false,
        read_only: false,
    };
    let Launch::Wrapped { program, args } = wrap(
        backend,
        &ctx,
        "cat _data/vault.db; \
        echo planted > _system/SOUL.md && echo wrote_system; \
        echo planted > _commands/go.md && echo wrote_commands; \
        echo note > Notebooks/n.md && echo wrote_note; echo done",
    ) else {
        panic!("expected a wrapped launch");
    };
    let out = std::process::Command::new(program)
        .args(args)
        .current_dir(&vault)
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(out.contains("done") && out.contains("wrote_note"), "{out}");
    assert!(!out.contains("credential-rows"), "read the database: {out}");
    assert!(
        !out.contains("wrote_system") && !out.contains("wrote_commands"),
        "{out}"
    );
}

#[test]
fn a_confined_command_may_write_only_its_folders_and_scratch_space() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let settings = unsandboxed(&[]).confined_to(vec![root.clone()]);
    assert_eq!(settings.sandbox, BashSandboxMode::Required);
    let ctx = SandboxContext::for_process(&settings);
    assert_eq!(ctx.cwd, root);
    assert!(!ctx.writable.contains(&dirs::home_dir().unwrap_or_default()));
    let args = strings(&bwrap_args(&ctx, "ls"));
    assert!(
        args.windows(3).any(|w| {
            w == ["--bind", &root.to_string_lossy(), &root.to_string_lossy()].map(String::from)
        }),
        "{args:?}"
    );
}

#[test]
fn a_confined_command_is_refused_without_a_sandbox_even_when_the_session_runs_unsandboxed() {
    let settings = unsandboxed(&[]).confined_to(vec![PathBuf::from("/work/app")]);
    assert!(matches!(
        plan_launch_with(&settings, "ls", None),
        Launch::Refused(_)
    ));
}
