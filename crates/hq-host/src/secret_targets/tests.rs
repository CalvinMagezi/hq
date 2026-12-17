use super::*;
use std::os::unix::fs::PermissionsExt;

const TOKEN: &str = "synthetic-test-token-0123456789abcdef";
/// Its own value: the global redactor is shared by every test in the process.
const MAC_TOKEN: &str = "synthetic-mac-keychain-token-fedcba9876543210";

fn request(kind: &str, vars: &[(&str, &str)]) -> DeliverRepoEnvRequest {
    DeliverRepoEnvRequest {
        target_kind: kind.into(),
        cwd: String::new(),
        env_file: ".env.local".into(),
        vars: vars
            .iter()
            .map(|(n, v)| SecretVarValue {
                name: n.to_string(),
                value: v.to_string(),
            })
            .collect(),
        environment: None,
        session_id: None,
        service_name: None,
    }
}

/// A fake CLI in `dir` that records its argv and stdin next to itself and echoes the value.
fn fake_cli(dir: &Path, name: &str, exit: i32) -> OsString {
    let script = format!(
        "#!/bin/sh\nprintf '%s ' \"$@\" > '{d}/{name}.argv'\ncat > '{d}/{name}.stdin'\necho \"stored $(cat '{d}/{name}.stdin')\"\nexit {exit}\n",
        d = dir.display()
    );
    let bin = dir.join(name);
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    std::env::join_paths([dir, Path::new("/usr/bin"), Path::new("/bin")]).unwrap()
}

fn workspace() -> (tempfile::TempDir, String) {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("app");
    fs::create_dir(&cwd).unwrap();
    let cwd = cwd.canonicalize().unwrap().to_string_lossy().into_owned();
    (root, cwd)
}

#[test]
fn convex_value_goes_over_stdin_only_and_echoes_are_redacted() {
    let (root, cwd) = workspace();
    let bin = tempfile::tempdir().unwrap();
    let path = fake_cli(bin.path(), "npx", 0);
    let mut req = request(TARGET_CONVEX_ENV, &[("CONVEX_TEST_KEY", TOKEN)]);
    req.cwd = cwd.clone();
    req.environment = Some("production".into());

    let out = deliver_cli(root.path(), &req, crate::secrets::global_redactor(), &path).unwrap();
    assert_eq!(out.vars_delivered, ["CONVEX_TEST_KEY"]);
    let argv = fs::read_to_string(bin.path().join("npx.argv")).unwrap();
    assert!(
        argv.starts_with("--no-install convex env set CONVEX_TEST_KEY --prod"),
        "{argv}"
    );
    assert!(!argv.contains(TOKEN));
    assert_eq!(
        fs::read_to_string(bin.path().join("npx.stdin")).unwrap(),
        TOKEN
    );

    let call = cli_calls(TARGET_CONVEX_ENV, None, "CONVEX_TEST_KEY").unwrap();
    let report = run_cli(&call[0], &cwd, TOKEN, &path).unwrap();
    assert!(
        report.stdout.contains("[REDACTED:CONVEX_TEST_KEY]"),
        "{}",
        report.stdout
    );
    assert!(!report.stdout.contains(TOKEN));
}

#[test]
fn vercel_value_goes_over_stdin_only_and_failures_do_not_leak_it() {
    let (root, cwd) = workspace();
    let bin = tempfile::tempdir().unwrap();
    let ok = fake_cli(bin.path(), "vercel", 0);
    let mut req = request(TARGET_VERCEL_ENV, &[("VERCEL_TEST_KEY", TOKEN)]);
    req.cwd = cwd.clone();
    req.environment = Some("preview".into());
    deliver_cli(root.path(), &req, crate::secrets::global_redactor(), &ok).unwrap();
    let argv = fs::read_to_string(bin.path().join("vercel.argv")).unwrap();
    assert!(
        argv.starts_with("env add VERCEL_TEST_KEY preview"),
        "{argv}"
    );
    assert!(!argv.contains(TOKEN));
    assert_eq!(
        fs::read_to_string(bin.path().join("vercel.stdin")).unwrap(),
        TOKEN
    );

    let bad = fake_cli(bin.path(), "vercel", 1);
    let err = deliver_cli(root.path(), &req, crate::secrets::global_redactor(), &bad).unwrap_err();
    assert_eq!(err.code, "target_cli_failed");
    assert!(!err.message.contains(TOKEN), "{}", err.message);

    req.environment = None;
    let err = deliver_cli(root.path(), &req, crate::secrets::global_redactor(), &ok).unwrap_err();
    assert_eq!(err.code, "invalid_environment");
}

#[test]
fn a_missing_target_cli_is_a_clean_error() {
    let (root, cwd) = workspace();
    let empty = tempfile::tempdir().unwrap();
    let path = std::env::join_paths([empty.path()]).unwrap();
    for kind in [TARGET_CONVEX_ENV, TARGET_VERCEL_ENV] {
        let mut req = request(kind, &[("MISSING_CLI_KEY", TOKEN)]);
        req.cwd = cwd.clone();
        req.environment = Some("production".into());
        let err = deliver_cli(root.path(), &req, &SecretRedactor::new(), &path).unwrap_err();
        assert_eq!(err.code, "cli_missing", "{kind}");
        assert!(!err.message.contains(TOKEN));
    }
    assert_eq!(
        MacKeychain::locate(&path).err().unwrap().code,
        "cli_missing"
    );
}

#[test]
fn keychain_round_trip_is_scoped_and_owner_only() {
    let dir = tempfile::tempdir().unwrap();
    let vault = FileVault::new(dir.path().join("secrets"));
    let redactor = SecretRedactor::new();
    let mut req = request(TARGET_HOST_KEYCHAIN, &[("KEYCHAIN_TEST_KEY", TOKEN)]);
    req.service_name = Some("demo-app".into());
    req.environment = Some("production".into());

    let out = deliver_keychain(&req, &redactor, &vault).unwrap();
    assert_eq!(
        out.target_summary,
        "keychain:hq.secrets.demo-app.production"
    );
    let got = keychain_lookup(
        &vault,
        Some("demo-app"),
        Some("production"),
        "KEYCHAIN_TEST_KEY",
    );
    assert_eq!(got.unwrap().as_deref(), Some(TOKEN));
    let other = keychain_lookup(
        &vault,
        Some("demo-app"),
        Some("preview"),
        "KEYCHAIN_TEST_KEY",
    );
    assert_eq!(other.unwrap(), None);
    assert!(
        redactor
            .redact(TOKEN)
            .contains("[REDACTED:KEYCHAIN_TEST_KEY]")
    );

    let file = dir
        .path()
        .join("secrets/hq.secrets.demo-app.production/KEYCHAIN_TEST_KEY");
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let folder = file.parent().unwrap();
    assert_eq!(
        fs::metadata(folder).unwrap().permissions().mode() & 0o777,
        0o700
    );

    req.service_name = Some("../escape".into());
    let err = deliver_keychain(&req, &redactor, &vault).unwrap_err();
    assert_eq!(err.code, "invalid_target");
}

/// A fake `security` that keeps `add-generic-password` entries (hex on stdin, as `security -i` takes
/// them) as files and prints them back for `find-generic-password -w`.
fn fake_security(dir: &Path, fail_add: bool) -> OsString {
    let add_exit = if fail_add {
        "echo 'security: refused' >&2; exit 2"
    } else {
        "exit 0"
    };
    let script = format!(
        r#"#!/bin/sh
store='{d}/store'
mkdir -p "$store"
if [ "$1" = "-i" ]; then
  read -r line
  {add_exit_guard}
  set -- $line
  while [ $# -gt 0 ]; do
    case "$1" in -s) s="$2";; -a) a="$2";; -X) x="$2";; esac
    shift
  done
  printf '%s' "$x" > "$store/$s.$a"
  exit 0
fi
s=; a=; w=0
while [ $# -gt 0 ]; do
  case "$1" in -s) s="$2"; shift;; -a) a="$2"; shift;; -w) w=1;; esac
  shift
done
[ -f "$store/$s.$a" ] || exit 44
if [ "$w" = 1 ]; then
  # Hex back to bytes with the shell alone: `xxd` is not on every machine that runs these tests.
  hex=$(cat "$store/$s.$a")
  while [ -n "$hex" ]; do
    byte=${{hex%"${{hex#??}}"}}
    hex=${{hex#??}}
    printf "\\$(printf '%03o' "0x$byte")"
  done
  echo
fi
exit 0
"#,
        d = dir.display(),
        add_exit_guard = if fail_add { add_exit } else { ":" },
    );
    let bin = dir.join("security");
    fs::write(&bin, script).unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    std::env::join_paths([dir, Path::new("/usr/bin"), Path::new("/bin")]).unwrap()
}

#[test]
fn mac_keychain_reads_back_the_real_value_not_a_redaction() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_security(dir.path(), false);
    let keychain = MacKeychain::locate(&path).unwrap();
    // Registered globally, as a delivery does: `exec::run` would now print it as [REDACTED:..].
    crate::secrets::global_redactor().register("MAC_KEYCHAIN_TEST_KEY", MAC_TOKEN);

    keychain
        .put("hq.secrets.demo", "MAC_KEYCHAIN_TEST_KEY", MAC_TOKEN)
        .unwrap();
    let got = keychain.get("hq.secrets.demo", "MAC_KEYCHAIN_TEST_KEY");
    assert_eq!(got.unwrap().as_deref(), Some(MAC_TOKEN));
    assert_eq!(keychain.get("hq.secrets.demo", "OTHER_KEY").unwrap(), None);
}

#[test]
fn mac_keychain_reports_a_refused_add_and_skips_empty_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = fake_security(dir.path(), true);
    let keychain = MacKeychain::locate(&path).unwrap();
    let err = keychain
        .put("hq.secrets.demo", "REFUSED_KEY", TOKEN)
        .unwrap_err();
    assert_eq!(err.code, "keychain_failed");
    assert!(!err.message.contains(TOKEN));
    let err = keychain
        .put("hq.secrets.demo", "EMPTY_KEY", "")
        .unwrap_err();
    assert_eq!(err.code, "invalid_value");
}

#[test]
fn entry_names_that_could_escape_or_act_as_flags_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let vault = FileVault::new(dir.path().join("secrets"));
    let path = fake_security(dir.path(), false);
    let keychain = MacKeychain::locate(&path).unwrap();
    for bad in ["../escape", "a/b", "..", "-w", "-s", "", "1ST"] {
        let msg = format!("{bad:?}");
        assert_eq!(
            keychain_lookup(&vault, None, None, bad).unwrap_err().code,
            "invalid_name",
            "{msg}"
        );
        assert_eq!(
            vault.put("svc", bad, TOKEN).unwrap_err().code,
            "invalid_name",
            "{msg}"
        );
        assert_eq!(
            vault.get("svc", bad).unwrap_err().code,
            "invalid_name",
            "{msg}"
        );
        assert_eq!(
            keychain.put("svc", bad, TOKEN).unwrap_err().code,
            "invalid_name",
            "{msg}"
        );
        assert_eq!(
            keychain.get("svc", bad).unwrap_err().code,
            "invalid_name",
            "{msg}"
        );
    }
    assert!(!dir.path().join("escape").exists());
}

#[test]
fn helper_env_is_injected_at_spawn_registered_and_writes_no_file() {
    let (_root, worktree) = workspace();
    let redactor = SecretRedactor::new();
    let mut req = request(TARGET_HELPER_ENV, &[("HELPER_TEST_KEY", TOKEN)]);
    req.cwd = worktree.clone();
    req.session_id = Some("helper-spawn-test-1".into());

    let out = deliver_helper_env(&req, &redactor).unwrap();
    assert_eq!(out.target_summary, "helper:helper-spawn-test-1");
    let masked = redactor.redact(&format!("x {TOKEN} y"));
    assert!(masked.contains("[REDACTED:HELPER_TEST_KEY]"), "{masked}");
    assert_eq!(
        fs::read_dir(&worktree).unwrap().count(),
        0,
        "worktree stays empty"
    );

    let mut other = vec![("KEEP".to_string(), "1".to_string())];
    apply_staged_env("someone-else", &mut other);
    assert_eq!(other.len(), 1);

    let mut env = vec![("HELPER_TEST_KEY".to_string(), "old".to_string())];
    apply_staged_env("helper-spawn-test-1", &mut env);
    assert_eq!(env, [("HELPER_TEST_KEY".to_string(), TOKEN.to_string())]);
    let mut again = Vec::new();
    apply_staged_env("helper-spawn-test-1", &mut again);
    assert!(again.is_empty(), "staged values are used once");
}

#[test]
fn dispatch_wipes_values_and_refuses_unknown_kinds() {
    let (root, _cwd) = workspace();
    let mut req = request("nope", &[("DISPATCH_KEY", TOKEN)]);
    let err = deliver(root.path(), &mut req, &SecretRedactor::new()).unwrap_err();
    assert_eq!(err.code, "unsupported_target");
    assert!(req.vars[0].value.is_empty());
}
