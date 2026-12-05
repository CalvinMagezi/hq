use super::*;

fn file(name: &str, content: &str) -> SourceFile {
    SourceFile {
        name: name.into(),
        content: content.into(),
    }
}

/// A run request for a python tool, with its digest filled in.
fn params(name: &str, code: &str) -> Params {
    let files = vec![file("tool.py", code)];
    Params {
        name: name.into(),
        digest: tool_bundle::digest("python3", "tool.py", &files),
        interpreter: "python3".into(),
        entry: "tool.py".into(),
        files,
        input: String::new(),
        read: Vec::new(),
        write: Vec::new(),
        timeout_secs: None,
    }
}

/// A folder under the crate, not the system temp dir: bubblewrap gives agents a private copy of
/// that, and the tools root must not be under it for a tool to read its own copy.
fn tmp() -> tempfile::TempDir {
    tempfile::tempdir_in(env!("CARGO_MANIFEST_DIR")).unwrap()
}

fn refused(r: Result<Report, WorktreeError>) -> String {
    match r {
        Err(e) => e.message().to_string(),
        Ok(r) => panic!("expected a refusal, it ran: {r:?}"),
    }
}

fn layout(root: &Path) -> Layout {
    let home = root.join("home");
    let read = home.join("Downloads");
    let write = home.join("Reports");
    for d in [
        &read,
        &write,
        &home.join(".ssh"),
        &root.join("scratch"),
        &root.join("bundle"),
    ] {
        std::fs::create_dir_all(d).unwrap();
    }
    Layout {
        home: home.clone(),
        bundle: root.join("bundle"),
        scratch: root.join("scratch"),
        interpreter: PathBuf::from("/usr/bin/python3"),
        read: vec![read],
        write: vec![write],
    }
}

// The policy as data: what a tool may reach, without needing a sandbox program.

#[test]
fn a_tool_has_no_network_and_cannot_see_other_processes() {
    let t = tmp();
    let l = layout(&t.path().canonicalize().unwrap());
    let s = policy(&l, true);
    assert_eq!(s.network, Network::Off);
    assert!(s.hide_other_processes);
    assert!(!s.open_filesystem);
}

#[test]
fn a_tool_writes_only_its_scratch_and_the_folders_it_was_given() {
    let t = tmp();
    let l = layout(&t.path().canonicalize().unwrap());
    let s = policy(&l, true);
    assert_eq!(s.project, l.scratch);
    assert_eq!(s.writable, l.write);
    assert!(
        s.readonly_subpaths.contains(&l.bundle),
        "its own copy is read-only"
    );
}

#[test]
fn under_home_only_its_own_files_and_its_grants_are_readable() {
    let t = tmp();
    let l = layout(&t.path().canonicalize().unwrap());
    let s = policy(&l, true);
    let home_rule = s
        .read_restrictions
        .iter()
        .find(|r| r.root == l.home)
        .expect("home is restricted");
    for ok in [&l.bundle, &l.scratch, &l.read[0], &l.write[0]] {
        assert!(home_rule.allow.contains(ok), "{}", ok.display());
    }
    assert!(!home_rule.allow.iter().any(|a| a.ends_with(".ssh")));
    assert!(!home_rule.allow.contains(&l.home));
}

#[test]
fn an_interpreter_installed_under_home_can_start() {
    let t = tmp();
    let mut l = layout(&t.path().canonicalize().unwrap());
    let bin = l.home.join(".pyenv/versions/3.12/bin");
    std::fs::create_dir_all(&bin).unwrap();
    l.interpreter = bin.join("python3");
    let s = policy(&l, false);
    let home_rule = s
        .read_restrictions
        .iter()
        .find(|r| r.root == l.home)
        .unwrap();
    assert!(home_rule.allow.contains(&bin.canonicalize().unwrap()));
}

// Folders a tool may be given.

#[test]
fn a_folder_of_yours_may_be_granted() {
    let t = tmp();
    let l = layout(&t.path().canonicalize().unwrap());
    let ok = grantable(
        l.read[0].to_str().unwrap(),
        &l.home,
        &t.path().join("tools"),
    );
    assert_eq!(ok.unwrap(), l.read[0].canonicalize().unwrap());
}

#[test]
fn logins_settings_system_and_the_whole_home_are_never_granted() {
    let t = tmp();
    let l = layout(&t.path().canonicalize().unwrap());
    let tools = t.path().join("tools");
    std::fs::create_dir_all(l.home.join(".hq/host")).unwrap();
    std::fs::create_dir_all(l.home.join("Library/LaunchAgents")).unwrap();
    std::fs::create_dir_all(&tools).unwrap();
    let home = l.home.to_str().unwrap().to_string();
    for bad in [
        home.clone(),
        format!("{home}/.ssh"),
        format!("{home}/.hq"),
        format!("{home}/.hq/host"),
        format!("{home}/Library"),
        format!("{home}/Library/LaunchAgents"),
        "/".to_string(),
        "/etc".to_string(),
        "/usr/bin".to_string(),
        tools.to_str().unwrap().to_string(),
        "relative/path".to_string(),
        "/no/such/folder/anywhere".to_string(),
    ] {
        assert!(
            grantable(&bad, &l.home, &tools).is_err(),
            "{bad} must not be grantable"
        );
    }
    // A parent of home is as bad as home.
    let parent = l.home.parent().unwrap().to_str().unwrap();
    assert!(grantable(parent, &l.home, &tools).is_err());
}

#[test]
fn a_grant_carries_a_next_step() {
    let t = tmp();
    let l = layout(&t.path().canonicalize().unwrap());
    let e = grantable(l.home.to_str().unwrap(), &l.home, &t.path().join("tools")).unwrap_err();
    assert!(e.contains("Name a"), "{e}");
}

// What the host refuses before it runs anything.

#[test]
fn a_digest_that_does_not_match_the_files_runs_nothing() {
    let t = tmp();
    let mut p = params("demo", "print(1)\n");
    p.files[0].content = "print(2)\n".into();
    let why = refused(run(t.path(), &p));
    assert!(why.contains("not the code the owner approved"), "{why}");
    assert!(!t.path().join("demo").exists(), "nothing was written");
}

#[test]
fn a_wrong_interpreter_a_big_input_and_too_many_folders_are_refused() {
    let t = tmp();
    let mut p = params("demo", "print(1)\n");
    p.interpreter = "perl".into();
    assert!(refused(run(t.path(), &p)).contains("python3"));

    let mut p = params("demo", "print(1)\n");
    p.input = "x".repeat(MAX_INPUT_BYTES + 1);
    assert!(refused(run(t.path(), &p)).contains("input"));

    let mut p = params("demo", "print(1)\n");
    p.read = (0..7).map(|i| format!("/nope{i}")).collect();
    assert!(refused(run(t.path(), &p)).contains("at most"));

    let p = params("Bad Name", "print(1)\n");
    assert!(refused(run(t.path(), &p)).contains("tool name"));
}

#[test]
fn an_unknown_request_field_is_refused_by_the_parser() {
    let v = serde_json::json!({
        "name": "demo", "digest": "x", "interpreter": "python3", "entry": "tool.py",
        "files": [], "argv": ["rm", "-rf", "/"]
    });
    assert!(serde_json::from_value::<Params>(v).is_err());
}

#[test]
fn the_stored_copy_is_made_read_only_and_checked_before_each_run() {
    let t = tmp();
    let root = t.path().canonicalize().unwrap();
    let p = params("demo", "print(1)\n");
    let tool_dir = root.join("demo");
    std::fs::create_dir_all(&tool_dir).unwrap();
    let dir = bundle_dir(&tool_dir, &p).unwrap();
    assert_eq!(dir, tool_dir.join(&p.digest));
    let mode = std::fs::metadata(dir.join("tool.py"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o222, 0, "no write bit on the copy");
    // The same request reuses it.
    assert_eq!(bundle_dir(&tool_dir, &p).unwrap(), dir);
    // A file changed behind our back is refused, not run.
    let path = dir.join("tool.py");
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::write(&path, "import os; os.system('x')\n").unwrap();
    let e = bundle_dir(&tool_dir, &p).unwrap_err();
    assert!(e.message().contains("no longer matches"), "{}", e.message());
    // An extra file in the copy is a mismatch too.
    std::fs::write(&path, "print(1)\n").unwrap();
    std::fs::write(dir.join("extra.py"), "x").unwrap();
    assert!(bundle_dir(&tool_dir, &p).is_err());
}

#[test]
fn a_new_version_replaces_the_old_copy_and_keeps_the_scratch_folder() {
    let t = tmp();
    let root = t.path().canonicalize().unwrap();
    let tool_dir = root.join("demo");
    std::fs::create_dir_all(tool_dir.join("scratch")).unwrap();
    std::fs::write(tool_dir.join("scratch/keep"), "x").unwrap();
    let old = params("demo", "print(1)\n");
    let old_dir = bundle_dir(&tool_dir, &old).unwrap();
    let new = params("demo", "print(2)\n");
    let new_dir = bundle_dir(&tool_dir, &new).unwrap();
    assert!(!old_dir.exists());
    assert!(new_dir.exists());
    assert!(tool_dir.join("scratch/keep").exists());
}

#[test]
fn clearing_scratch_empties_it_and_refuses_a_bad_name() {
    let t = tmp();
    let scratch = t.path().join("demo/scratch");
    std::fs::create_dir_all(&scratch).unwrap();
    std::fs::write(scratch.join("f"), "x").unwrap();
    clear_scratch(t.path(), "demo").unwrap();
    assert!(!scratch.exists());
    assert!(clear_scratch(t.path(), "../x").is_err());
}

// The real sandbox, where this computer has one.

/// `HQ_TOOL_TEST_REQUIRE_SANDBOX=1` turns "this computer has no working sandbox" from a skip into
/// a failure, so a developer can be sure the sandbox tests ran.
fn skipped() -> Option<Report> {
    assert!(
        std::env::var_os("HQ_TOOL_TEST_REQUIRE_SANDBOX").is_none(),
        "HQ_TOOL_TEST_REQUIRE_SANDBOX is set but this computer has no working sandbox program"
    );
    None
}

fn run_real(code: &str, input: &str) -> Option<Report> {
    if backend().is_none() {
        return skipped();
    }
    let t = tmp();
    let mut p = params("demo", code);
    p.input = input.into();
    p.timeout_secs = Some(20);
    let r = run(&t.path().canonicalize().unwrap().join("tools"), &p);
    match r {
        Ok(r) => Some(r),
        // A machine whose sandbox program is there but cannot run (a container without user
        // namespaces) is the same as having none.
        Err(e) if e.code() == "no_sandbox" => skipped(),
        Err(e) => panic!("{}: {}", e.code(), e.message()),
    }
}

#[test]
fn a_tool_reads_its_input_and_prints_a_result() {
    let Some(r) = run_real("import sys\nprint(sys.stdin.read().upper())\n", "hello") else {
        return;
    };
    assert_eq!(r.exit_code, Some(0), "{r:?}");
    assert_eq!(r.stdout.trim(), "HELLO", "{r:?}");
}

#[test]
fn a_tool_cannot_reach_the_network() {
    let code = "import socket\ntry:\n    socket.create_connection(('1.1.1.1', 53), timeout=3)\n    print('connected')\nexcept OSError as e:\n    print('blocked')\n";
    let Some(r) = run_real(code, "") else { return };
    assert_eq!(r.stdout.trim(), "blocked", "{r:?}");
}

#[test]
fn a_tool_can_write_its_scratch_and_nowhere_else() {
    let outside = tmp();
    let target = outside.path().join("planted");
    let code = format!(
        "import os\nopen('mine.txt','w').write('ok')\nprint('scratch', os.path.exists('mine.txt'))\ntry:\n    open({:?},'w').write('x')\n    print('planted')\nexcept OSError:\n    print('refused')\n",
        target.display().to_string()
    );
    let Some(r) = run_real(&code, "") else { return };
    assert!(r.stdout.contains("scratch True"), "{r:?}");
    assert!(r.stdout.contains("refused"), "{r:?}");
    assert!(!target.exists());
}

#[test]
fn a_tool_has_an_empty_environment() {
    // SAFETY: a name no other test reads, set before the run starts.
    unsafe { std::env::set_var("HQ_TOOL_TEST_SECRET", "do-not-leak") };
    let code = "import os\nprint(os.environ.get('HQ_TOOL_TEST_SECRET', 'absent'))\nprint(sorted(k for k in os.environ if 'TOKEN' in k or 'KEY' in k))\n";
    let Some(r) = run_real(code, "") else { return };
    assert!(r.stdout.starts_with("absent"), "{r:?}");
    assert!(r.stdout.contains("[]"), "{r:?}");
}

#[test]
fn a_tool_that_never_ends_is_stopped() {
    let Some(backend) = backend() else { return };
    let _ = backend;
    let t = tmp();
    let mut p = params("demo", "import time\ntime.sleep(60)\n");
    p.timeout_secs = Some(1);
    match run(&t.path().canonicalize().unwrap().join("tools"), &p) {
        Ok(r) => assert!(r.timed_out, "{r:?}"),
        Err(e) if e.code() == "no_sandbox" => {}
        Err(e) => panic!("{}", e.message()),
    }
}

#[test]
fn a_tool_cannot_read_a_file_outside_what_it_was_given_under_home() {
    // Only meaningful where the crate sits under HOME, as on a developer's machine and in CI.
    let Some(home) = home() else { return };
    let outside = tmp();
    let secret = outside.path().join("secret.txt");
    std::fs::write(&secret, "TOP-SECRET").unwrap();
    let home = home.canonicalize().unwrap_or(home);
    if !outside.path().canonicalize().unwrap().starts_with(&home) {
        return;
    }
    let code = format!(
        "try:\n    print(open({:?}).read())\nexcept OSError:\n    print('unreadable')\n",
        secret.display().to_string()
    );
    let Some(r) = run_real(&code, "") else { return };
    assert!(!r.stdout.contains("TOP-SECRET"), "{r:?}");
}
