use super::*;
use std::io::Write;
use std::net::TcpListener;
use std::os::unix::net::UnixListener;
use std::process::{Command, Stdio};

fn sandbox(project: &Path) -> AgentSandbox {
    AgentSandbox {
        project: project.to_path_buf(),
        open_filesystem: false,
        readonly_project: false,
        alone: false,
        writable: vec![],
        writable_files: vec![],
        readonly_files: vec![],
        readonly_subpaths: vec![],
        pinned_dirs: vec![],
        denied_programs: vec![],
        denied_services: vec![],
        masked_files: vec![],
        hidden_dirs: vec![],
        private_tmp: vec![],
        read_restrictions: vec![],
        hide_other_processes: false,
        denied_sockets: vec![],
        network: Network::Full,
    }
}

fn argv(script: &str) -> Vec<String> {
    vec!["/bin/sh".into(), "-c".into(), script.into()]
}

/// Runs `script` inside the sandbox and returns its combined output.
fn inside(backend: &Backend, s: &AgentSandbox, script: &str) -> String {
    let wrapped = wrap(backend, s, &argv(script)).expect("the policy can be enforced here");
    let out = Command::new(&wrapped.program)
        .args(&wrapped.args)
        .stdin(Stdio::null())
        .output()
        .expect("the sandbox program starts");
    format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

/// A host directory like the real one: an operator token, a socket, and the
/// config files of this agent and a sibling.
struct Host {
    _tmp: tempfile::TempDir,
    dir: PathBuf,
    project: PathBuf,
    socket: PathBuf,
    own: PathBuf,
    sibling: PathBuf,
    _listener: UnixListener,
}

fn host() -> Host {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let dir = root.join("run");
    std::fs::create_dir_all(dir.join("mcp")).unwrap();
    std::fs::write(dir.join("operator.token"), "OPERATOR-TOKEN").unwrap();
    std::fs::write(dir.join("mcp/own.json"), "OWN-CONFIG").unwrap();
    std::fs::write(dir.join("mcp/sibling.json"), "SIBLING-TOKEN").unwrap();
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let socket = dir.join("host.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let accept = listener.try_clone().unwrap();
    std::thread::spawn(move || {
        while let Ok((mut c, _)) = accept.accept() {
            let _ = c.write_all(b"hello-from-host");
        }
    });
    Host {
        own: dir.join("mcp/own.json"),
        sibling: dir.join("mcp/sibling.json"),
        _tmp: tmp,
        dir,
        project,
        socket,
        _listener: listener,
    }
}

fn hiding(h: &Host) -> AgentSandbox {
    let mut s = sandbox(&h.project);
    s.hidden_dirs = vec![HiddenDir {
        dir: h.dir.clone(),
        allow: vec![h.socket.clone(), h.own.clone()],
    }];
    s
}

macro_rules! need_backend {
    () => {
        match backend() {
            Some(b) => b,
            None => return,
        }
    };
}

#[test]
fn the_operator_token_and_a_siblings_config_cannot_be_read() {
    let backend = need_backend!();
    let h = host();
    let s = hiding(&h);
    let token = inside(
        backend,
        &s,
        &format!("cat {}", h.dir.join("operator.token").display()),
    );
    assert!(!token.contains("OPERATOR-TOKEN"), "{token}");
    let sibling = inside(backend, &s, &format!("cat {}", h.sibling.display()));
    assert!(!sibling.contains("SIBLING-TOKEN"), "{sibling}");
}

#[test]
fn the_agents_own_config_and_the_host_socket_stay_usable() {
    let backend = need_backend!();
    let h = host();
    let s = hiding(&h);
    let own = inside(backend, &s, &format!("cat {}", h.own.display()));
    assert!(own.contains("OWN-CONFIG"), "{own}");
    let sock = inside(
        backend,
        &s,
        &format!(
            "python3 -c \"import socket; c=socket.socket(socket.AF_UNIX); c.connect('{}'); print(c.recv(50).decode())\"",
            h.socket.display()
        ),
    );
    assert!(sock.contains("hello-from-host"), "{sock}");
}

#[test]
fn writes_land_in_the_project_and_nowhere_else() {
    let backend = need_backend!();
    let h = host();
    let outside = tempfile::tempdir().unwrap().keep().canonicalize().unwrap();
    let mut s = sandbox(&h.project);
    s.hidden_dirs = vec![];
    let ok = inside(
        backend,
        &s,
        &format!(
            "echo yes > {0}/new.txt && cat {0}/new.txt",
            h.project.display()
        ),
    );
    assert!(ok.contains("yes"), "{ok}");
    let _ = inside(
        backend,
        &s,
        &format!("echo no > {}/escaped.txt", outside.display()),
    );
    assert!(
        !outside.join("escaped.txt").exists(),
        "a write outside the project got through"
    );
    let _ = std::fs::remove_dir_all(&outside);
}

#[test]
fn other_processes_and_their_environments_are_hidden() {
    let backend = need_backend!();
    let h = host();
    let mut victim = Command::new("python3")
        .args(["-c", "import time; time.sleep(60)"])
        .env("VICTIM_MARKER", "victim-secret-xyz")
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(400));
    let mut s = sandbox(&h.project);
    s.hide_other_processes = true;
    let script = if cfg!(target_os = "macos") {
        "ps eww -ax | grep -c victim-secret-xyz; true"
    } else {
        "cat /proc/[0-9]*/environ 2>/dev/null | tr '\\0' '\\n' | grep -c victim-secret-xyz; true"
    };
    // Positive control: without the sandbox the same command does see it.
    let outside = Command::new("/bin/sh")
        .args(["-c", script])
        .output()
        .unwrap();
    let outside = String::from_utf8_lossy(&outside.stdout).trim().to_string();
    let seen = inside(backend, &s, script);
    let _ = victim.kill();
    let _ = victim.wait();
    assert!(
        outside.parse::<u32>().is_ok_and(|n| n >= 1),
        "the control found nothing: {outside:?}"
    );
    let count = seen
        .trim()
        .lines()
        .last()
        .unwrap_or("")
        .trim()
        .parse::<u32>()
        .unwrap_or(0);
    assert_eq!(count, 0, "a sibling's environment was visible: {seen}");
}

#[test]
fn network_off_refuses_a_direct_connection() {
    let backend = need_backend!();
    let h = host();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || while listener.accept().is_ok() {});
    let mut s = sandbox(&h.project);
    s.network = Network::Off;
    let out = inside(
        backend,
        &s,
        &format!(
            "python3 -c \"import socket; socket.create_connection(('127.0.0.1',{port}),3); print('CONN'+'ECTED')\" 2>&1"
        ),
    );
    assert!(!out.contains("CONNECTED"), "{out}");
}

#[test]
fn the_proxy_network_reaches_only_the_proxy_port() {
    let backend = need_backend!();
    if !matches!(backend, Backend::SandboxExec(_)) {
        return; // bubblewrap has no relay yet; see `bubblewrap_refuses_a_proxy_network`
    }
    let h = host();
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let other = TcpListener::bind("127.0.0.1:0").unwrap();
    let (proxy_port, other_port) = (
        proxy.local_addr().unwrap().port(),
        other.local_addr().unwrap().port(),
    );
    std::thread::spawn(move || {
        while let Ok((mut c, _)) = proxy.accept() {
            let _ = c.write_all(b"proxy-here");
        }
    });
    std::thread::spawn(move || while other.accept().is_ok() {});
    let mut s = sandbox(&h.project);
    s.network = Network::Proxy {
        port: proxy_port,
        unix_sockets: vec![],
        relay: None,
        loopback_ports: vec![],
        loopback_except: None,
    };
    let connect = |port: u16| {
        inside(
            backend,
            &s,
            &format!(
                "python3 -c \"import socket; c=socket.create_connection(('127.0.0.1',{port}),3); print(c.recv(20).decode() or 'CONN'+'ECTED')\" 2>&1"
            ),
        )
    };
    assert!(
        connect(proxy_port).contains("proxy-here"),
        "the proxy port must work"
    );
    let blocked = connect(other_port);
    assert!(
        !blocked.contains("CONNECTED") && !blocked.contains("proxy-here"),
        "{blocked}"
    );
}

#[test]
fn a_listed_loopback_port_is_reachable_directly_and_others_stay_closed() {
    let backend = need_backend!();
    if !matches!(backend, Backend::SandboxExec(_)) {
        return; // bubblewrap refuses loopback ports; see the test below
    }
    let h = host();
    let listen = || {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            while let Ok((mut c, _)) = l.accept() {
                let _ = c.write_all(b"service-here");
            }
        });
        port
    };
    let (proxy_port, service_port, other_port) = (listen(), listen(), listen());
    let mut s = sandbox(&h.project);
    s.network = Network::Proxy {
        port: proxy_port,
        unix_sockets: vec![],
        relay: None,
        loopback_ports: vec![service_port],
        loopback_except: None,
    };
    let connect = |port: u16| {
        inside(
            backend,
            &s,
            &format!(
                "python3 -c \"import socket; c=socket.create_connection(('127.0.0.1',{port}),3); print(c.recv(20).decode())\" 2>&1"
            ),
        )
    };
    assert!(
        connect(service_port).contains("service-here"),
        "the listed port must work"
    );
    assert!(
        !connect(other_port).contains("service-here"),
        "an unlisted port stays closed"
    );
}

#[test]
fn bubblewrap_refuses_loopback_ports_it_cannot_open() {
    let mut s = sandbox(Path::new("/p"));
    s.network = Network::Proxy {
        port: 18080,
        unix_sockets: vec![],
        relay: Some(Relay {
            program: "/bin/hq".into(),
            unix_socket: "/run/eg.sock".into(),
        }),
        loopback_ports: vec![11434],
        loopback_except: None,
    };
    let err = bwrap_args(&s, &argv("true")).unwrap_err();
    assert!(err.0.contains("loopback"), "{err}");
}

#[test]
fn a_file_can_be_replaced_atomically_when_it_and_its_temp_siblings_are_writable() {
    let backend = need_backend!();
    if !matches!(backend, Backend::SandboxExec(_)) {
        return;
    }
    let h = host();
    let home = h.project.parent().unwrap().join("home");
    std::fs::create_dir_all(&home).unwrap();
    let config = home.join(".tool.json");
    std::fs::write(&config, "old").unwrap();
    let mut s = sandbox(&h.project);
    s.writable_files = vec![config.clone()];
    let script = format!(
        "echo new > {0}.tmp.123 && mv {0}.tmp.123 {0} && cat {0}; echo stray > {1}/stray.txt",
        config.display(),
        home.display()
    );
    let out = inside(backend, &s, &script);
    assert!(out.contains("new"), "{out}");
    assert!(
        !home.join("stray.txt").exists(),
        "only that file and its siblings were writable"
    );
}

#[test]
fn bubblewrap_refuses_a_proxy_network_instead_of_pretending() {
    let mut s = sandbox(Path::new("/p"));
    s.network = Network::Proxy {
        port: 1,
        unix_sockets: vec![],
        relay: None,
        loopback_ports: vec![],
        loopback_except: None,
    };
    let err = bwrap_args(&s, &argv("true")).unwrap_err();
    assert!(err.0.contains("relay"), "{err}");
}

#[test]
fn the_profile_denies_before_it_allows_and_lists_every_rule() {
    let mut s = sandbox(Path::new("/proj"));
    s.writable = vec!["/w".into()];
    s.writable_files = vec!["/h/.c.json".into()];
    s.readonly_files = vec!["/w/ro".into()];
    s.masked_files = vec!["/m/secret".into()];
    s.hidden_dirs = vec![HiddenDir {
        dir: "/run".into(),
        allow: vec!["/run/sock".into()],
    }];
    s.hide_other_processes = true;
    s.network = Network::Proxy {
        port: 18080,
        unix_sockets: vec!["/run/sock".into()],
        relay: None,
        loopback_ports: vec![],
        loopback_except: None,
    };
    let p = seatbelt_profile(&s);
    let at = |needle: &str| {
        p.find(needle)
            .unwrap_or_else(|| panic!("{needle} missing in {p}"))
    };
    assert!(at("(deny file-write*)") < at("(allow file-write*"));
    assert!(
        at("(deny file-read-data (subpath \"/run\"))")
            < at("(allow file-read-data (literal \"/run/sock\"))")
    );
    assert!(p.contains("(subpath \"/proj\")") && p.contains("(subpath \"/w\")"));
    assert!(
        p.contains("(literal \"/h/.c.json\")") && p.contains("(regex #\"^/h/\\.c\\.json\\..*\")")
    );
    assert!(p.contains("(deny file-write* (literal \"/w/ro\"))"));
    assert!(p.contains("(deny file-read* file-write* (literal \"/m/secret\"))"));
    assert!(p.contains("(deny process-info* (target others))"));
    assert!(
        at("(deny network-outbound)")
            < at("(allow network-outbound (remote ip \"localhost:18080\")")
    );
    assert!(p.contains("(literal \"/run/sock\")"));
    assert!(
        !p.contains("localhost:11434"),
        "no loopback port unless listed"
    );
    s.network = Network::Proxy {
        port: 18080,
        unix_sockets: vec![],
        relay: None,
        loopback_ports: vec![11434],
        loopback_except: None,
    };
    let p = seatbelt_profile(&s);
    assert!(p.contains("(allow network-outbound (remote ip \"localhost:18080\") (remote ip \"localhost:11434\"))"), "{p}");
}

#[test]
fn hiding_a_directory_never_hides_it_from_stat() {
    // Claude Code stats every parent of a file it reads and refuses what it cannot
    // examine, so only reading data is denied, never `file-read*` as a whole.
    let mut s = sandbox(Path::new("/proj"));
    s.hidden_dirs = vec![HiddenDir {
        dir: "/run".into(),
        allow: vec![],
    }];
    let p = seatbelt_profile(&s);
    assert!(
        p.contains("file-read-data") && !p.contains("(deny file-read* (subpath"),
        "{p}"
    );
}

#[test]
fn bubblewrap_hides_a_directory_with_an_empty_tmpfs_and_binds_back_only_the_allowed_files() {
    let mut s = sandbox(Path::new("/proj"));
    s.hidden_dirs = vec![HiddenDir {
        dir: "/run".into(),
        allow: vec!["/run/sock".into()],
    }];
    s.network = Network::Off;
    let args: Vec<String> = bwrap_args(&s, &argv("true"))
        .unwrap()
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let at = |a: &[&str]| {
        args.windows(a.len())
            .position(|w| w == a)
            .unwrap_or_else(|| panic!("{a:?} not in {args:?}"))
    };
    assert!(at(&["--tmpfs", "/run"]) < at(&["--bind", "/run/sock", "/run/sock"]));
    assert!(
        args.contains(&"--unshare-net".to_string()) && args.contains(&"--unshare-pid".to_string())
    );
    assert_eq!(args[args.len() - 3..], ["/bin/sh", "-c", "true"]);
}

#[test]
fn bubblewrap_binds_an_allowed_file_back_read_only() {
    let tmp = tempfile::tempdir().unwrap();
    let policy = tmp.path().join("a.policy.json");
    std::fs::write(&policy, "{}").unwrap();
    let mut s = sandbox(Path::new("/proj"));
    s.hidden_dirs = vec![HiddenDir {
        dir: tmp.path().into(),
        allow: vec![policy.clone()],
    }];
    let args: Vec<String> = bwrap_args(&s, &argv("true"))
        .unwrap()
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let policy = policy.to_string_lossy().into_owned();
    assert!(
        args.windows(3)
            .any(|w| w == ["--ro-bind", policy.as_str(), policy.as_str()]),
        "{args:?}"
    );
}

#[test]
fn canonical_resolves_dedups_and_puts_parents_first() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    let got = canonical([
        root.join("a/b"),
        root.join("a"),
        root.join("a/b/../b"),
        root.join("missing"),
    ]);
    assert_eq!(got, vec![root.join("a"), root.join("a/b")]);
}

#[test]
fn a_sandboxed_process_that_reads_nothing_still_exits_cleanly() {
    let backend = need_backend!();
    let h = host();
    let out = inside(backend, &sandbox(&h.project), "echo fine");
    assert!(out.contains("fine"), "{out}");
}

#[test]
fn an_allowance_inside_a_hidden_dir_survives_a_hidden_parent_listed_later() {
    let backend = need_backend!();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let inner = root.join("run");
    std::fs::create_dir(&inner).unwrap();
    std::fs::write(inner.join("mine.json"), "MINE-OK").unwrap();
    std::fs::write(inner.join("theirs.json"), "THEIRS-SECRET").unwrap();
    let mut s = sandbox(&root);
    s.hidden_dirs = vec![
        HiddenDir {
            dir: inner.clone(),
            allow: vec![inner.join("mine.json")],
        },
        HiddenDir {
            dir: root.clone(),
            allow: vec![],
        },
    ];
    let out = inside(
        backend,
        &s,
        &format!(
            "cat {i}/mine.json; cat {i}/theirs.json",
            i = inner.display()
        ),
    );
    assert!(out.contains("MINE-OK"), "{out}");
    assert!(!out.contains("THEIRS-SECRET"), "{out}");
}

#[test]
fn readonly_subpaths_and_denied_programs_are_enforced() {
    let backend = need_backend!();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    std::fs::create_dir(root.join("hooks")).unwrap();
    let mut s = sandbox(&root);
    s.readonly_subpaths = vec![root.join("hooks")];
    let out = inside(
        backend,
        &s,
        &format!(
            "echo x > {r}/hooks/pre-commit; echo y > {r}/ok && echo WROTE",
            r = root.display()
        ),
    );
    assert!(!root.join("hooks/pre-commit").exists(), "{out}");
    assert!(out.contains("WROTE"), "{out}");
    if matches!(backend, Backend::SandboxExec(_)) {
        s.denied_programs = vec!["/usr/bin/open".into()];
        let out = inside(backend, &s, "/usr/bin/open -h && echo STARTED");
        assert!(!out.contains("STARTED"), "{out}");
    }
}

#[test]
fn reads_under_a_restricted_root_are_limited_to_the_allowed_paths() {
    let backend = need_backend!();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    for sub in ["tools", "private", "tools/secret"] {
        std::fs::create_dir_all(root.join(sub)).unwrap();
    }
    std::fs::write(root.join("tools/bin"), "TOOL-OK").unwrap();
    std::fs::write(root.join("private/diary"), "PRIVATE-DATA").unwrap();
    std::fs::write(root.join("tools/secret/key"), "KEY-DATA").unwrap();
    let project = root.join("tools/proj");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(project.join("src"), "SRC-OK").unwrap();
    let mut s = sandbox(&project);
    s.read_restrictions = vec![ReadRestriction {
        root: root.clone(),
        allow: vec![root.join("tools"), project.clone()],
        list_root: true,
    }];
    // The names in it, and not one folder more.
    let profile = seatbelt_profile(&s);
    let listed = format!("(literal {})", sbpl_string(&root));
    assert_eq!(profile.matches(&listed).count(), 1, "{profile}");
    s.read_restrictions[0].list_root = false;
    assert!(!seatbelt_profile(&s).contains(&listed));
    s.read_restrictions[0].list_root = true;
    s.hidden_dirs = vec![HiddenDir {
        dir: root.join("tools/secret"),
        allow: vec![],
    }];
    let out = inside(
        backend,
        &s,
        &format!(
            "cat {r}/tools/bin; cat {r}/tools/proj/src; cat {r}/private/diary; cat {r}/tools/secret/key",
            r = root.display()
        ),
    );
    assert!(out.contains("TOOL-OK") && out.contains("SRC-OK"), "{out}");
    assert!(!out.contains("PRIVATE-DATA"), "{out}");
    assert!(
        !out.contains("KEY-DATA"),
        "a hidden dir inside an allowed path stays hidden: {out}"
    );
}

#[test]
fn bubblewrap_with_a_relay_unshares_the_network_and_starts_the_relay_first() {
    let mut s = sandbox(Path::new("/p"));
    s.network = Network::Proxy {
        port: 18080,
        unix_sockets: vec![],
        relay: Some(Relay {
            program: "/bin/hq".into(),
            unix_socket: "/run/eg.sock".into(),
        }),
        loopback_ports: vec![],
        loopback_except: None,
    };
    s.private_tmp = vec!["/tmp".into()];
    let args: Vec<String> = bwrap_args(&s, &argv("true"))
        .unwrap()
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(args.contains(&"--unshare-net".to_string()));
    let at = |w: &str| {
        args.iter()
            .position(|a| a == w)
            .unwrap_or_else(|| panic!("{w} missing in {args:?}"))
    };
    assert!(at("--tmpfs") < at("--chdir"));
    let tail = &args[at("--") + 1..];
    assert_eq!(
        &tail[..8],
        [
            "/bin/hq",
            "host",
            "sandbox-init",
            "--port",
            "18080",
            "--unix",
            "/run/eg.sock",
            "--"
        ]
    );
    assert_eq!(&tail[8..], ["/bin/sh", "-c", "true"]);
}

#[test]
fn an_open_filesystem_writes_anywhere_but_keeps_what_the_rules_protect() {
    let backend = need_backend!();
    let h = host();
    let outside = tempfile::tempdir().unwrap().keep().canonicalize().unwrap();
    std::fs::write(outside.join("pinned.cfg"), "ORIGINAL").unwrap();
    std::fs::create_dir(outside.join("locked")).unwrap();
    let mut s = hiding(&h);
    s.open_filesystem = true;
    s.readonly_files = vec![outside.join("pinned.cfg")];
    s.readonly_subpaths = vec![outside.join("locked")];
    let out = inside(
        backend,
        &s,
        &format!(
            "echo a > {o}/free.txt && echo FREE-OK; echo b >> {o}/pinned.cfg; \
             echo c > {o}/locked/x; cat {d}/operator.token; echo DONE",
            o = outside.display(),
            d = h.dir.display()
        ),
    );
    assert!(
        out.contains("FREE-OK") && outside.join("free.txt").exists(),
        "a write outside the project should land: {out}"
    );
    assert_eq!(
        std::fs::read_to_string(outside.join("pinned.cfg")).unwrap(),
        "ORIGINAL",
        "a read-only file stays read-only: {out}"
    );
    assert!(!outside.join("locked/x").exists(), "{out}");
    assert!(
        !out.contains("OPERATOR-TOKEN"),
        "hiding still applies: {out}"
    );
    let _ = std::fs::remove_dir_all(&outside);
}

#[test]
fn a_masked_unix_socket_cannot_be_connected_to_while_a_sibling_stays_open() {
    let backend = need_backend!();
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let (ctrl, sibling) = (dir.join("ctrl.sock"), dir.join("agent.sock"));
    let l1 = UnixListener::bind(&ctrl).unwrap();
    let l2 = UnixListener::bind(&sibling).unwrap();
    for l in [l1, l2] {
        std::thread::spawn(move || while l.accept().is_ok() {});
    }
    let project = dir.join("project");
    std::fs::create_dir(&project).unwrap();
    let mut s = sandbox(&project);
    // The open profile masks control sockets while leaving the rest of /run shared.
    s.open_filesystem = true;
    s.masked_files = vec![ctrl.clone()];
    let probe = |p: &Path| {
        format!(
            "python3 -c \"import socket; c=socket.socket(socket.AF_UNIX); c.connect('{}'); print('C'+'ONN')\" 2>&1",
            p.display()
        )
    };
    let out = inside(
        backend,
        &s,
        &format!("{}; {}", probe(&ctrl), probe(&sibling)),
    );
    assert_eq!(
        out.matches("CONN").count(),
        1,
        "the masked socket must refuse and the sibling must connect: {out}"
    );
}

#[test]
fn a_denied_socket_is_refused_even_under_an_open_network() {
    let mut s = sandbox(Path::new("/p"));
    s.network = Network::Full;
    s.denied_sockets = vec!["/run/hq/host.sock".into()];
    let p = seatbelt_profile(&s);
    assert!(
        p.contains("(deny network-outbound (literal \"/run/hq/host.sock\"))"),
        "{p}"
    );
    // The open network itself adds nothing, so the deny stands.
    assert!(!p.contains("agent.sock"), "only host.sock is denied: {p}");
    // Under a proxy network the deny comes after the allow list, so nothing
    // re-opens it, while the agent socket stays allowed.
    s.network = Network::Proxy {
        port: 1,
        unix_sockets: vec!["/run/hq/agent.sock".into()],
        relay: None,
        loopback_ports: vec![],
        loopback_except: None,
    };
    let p = seatbelt_profile(&s);
    let deny = p
        .rfind("(deny network-outbound (literal \"/run/hq/host.sock\"))")
        .expect("the host socket is denied");
    let allow = p
        .find("(allow network-outbound")
        .expect("agent.sock allowed");
    assert!(allow < deny, "the socket deny must come last: {p}");
    assert!(p.contains("/run/hq/agent.sock"));
}

#[test]
fn an_open_filesystem_leaves_the_network_and_shared_directories_alone() {
    let backend = need_backend!();
    let h = host();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        while let Ok((mut c, _)) = listener.accept() {
            let _ = c.write_all(b"reached");
        }
    });
    let shared = tempfile::tempdir().unwrap();
    std::fs::write(shared.path().join("f"), "SHARED-DATA").unwrap();
    let mut s = sandbox(&h.project);
    s.open_filesystem = true;
    let out = inside(
        backend,
        &s,
        &format!(
            "python3 -c \"import socket; c=socket.create_connection(('127.0.0.1',{port})); print(c.recv(20).decode())\"; cat {}/f",
            shared.path().display()
        ),
    );
    assert!(
        out.contains("reached"),
        "loopback is the machine's own: {out}"
    );
    assert!(out.contains("SHARED-DATA"), "{out}");
}

#[test]
fn moving_a_parent_cannot_expose_a_hidden_directory() {
    let backend = need_backend!();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let parent = root.join("config");
    let hidden = parent.join("gh");
    std::fs::create_dir_all(&hidden).unwrap();
    std::fs::write(hidden.join("hosts.yml"), "GH-TOKEN").unwrap();
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    let mut s = sandbox(&project);
    s.open_filesystem = true;
    s.hidden_dirs = vec![HiddenDir {
        dir: hidden.clone(),
        allow: vec![],
    }];
    s.readonly_subpaths = vec![hidden.clone()];
    s.pinned_dirs = vec![parent.clone()];
    let moved = root.join("moved");
    let out = inside(
        backend,
        &s,
        &format!(
            "mkdir {p}/sibling && echo SIBLING-OK; mv {p} {m}; cat {m}/gh/hosts.yml; cat {p}/gh/hosts.yml; echo DONE",
            p = parent.display(),
            m = moved.display()
        ),
    );
    assert!(!out.contains("GH-TOKEN"), "{out}");
    assert!(
        out.contains("SIBLING-OK"),
        "pinning a directory must not stop work inside it: {out}"
    );
}

#[test]
fn moving_a_parent_cannot_free_a_read_only_path_for_a_planted_copy() {
    let backend = need_backend!();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let parent = root.join("vault");
    let locked = parent.join("_system");
    std::fs::create_dir_all(&locked).unwrap();
    std::fs::write(locked.join("SOUL.md"), "ORIGINAL").unwrap();
    let project = root.join("project");
    std::fs::create_dir(&project).unwrap();
    let mut s = sandbox(&project);
    s.open_filesystem = true;
    s.readonly_subpaths = vec![locked.clone()];
    s.pinned_dirs = vec![parent.clone()];
    let out = inside(
        backend,
        &s,
        &format!(
            "echo x > {p}/note.md && echo INSIDE-OK; mv {p} {r}/moved; \
             mkdir -p {p}/_system; echo PLANTED > {p}/_system/SOUL.md; echo DONE",
            p = parent.display(),
            r = root.display()
        ),
    );
    assert!(out.contains("DONE"), "{out}");
    assert!(
        out.contains("INSIDE-OK"),
        "pinning must not stop writes inside: {out}"
    );
    assert!(
        !root.join("moved").exists(),
        "the pinned directory moved: {out}"
    );
    assert_eq!(
        std::fs::read_to_string(locked.join("SOUL.md")).unwrap(),
        "ORIGINAL",
        "{out}"
    );
}

#[test]
fn bubblewrap_pins_only_what_a_read_only_root_leaves_movable() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let (project, outside) = (root.join("p"), root.join("h"));
    let inner = project.join(".vault");
    for d in [&inner, &outside] {
        std::fs::create_dir_all(d).unwrap();
    }
    let mut s = sandbox(&project);
    s.pinned_dirs = vec![inner.clone(), outside.clone()];
    let args: Vec<String> = bwrap_args(&s, &argv("true"))
        .unwrap()
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let bound = |d: &Path| {
        let d = d.to_string_lossy().into_owned();
        args.windows(3)
            .any(|w| w[0] == "--bind" && w[1] == d && w[2] == d)
    };
    assert!(bound(&inner), "a pin inside the project: {args:?}");
    assert!(
        !bound(&outside),
        "a pin outside every writable root would open it: {args:?}"
    );
    s.open_filesystem = true;
    let args: Vec<String> = bwrap_args(&s, &argv("true"))
        .unwrap()
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let o = outside.to_string_lossy().into_owned();
    assert!(args.windows(3).any(|w| w == ["--bind", &o, &o]), "{args:?}");
}

#[test]
fn an_open_filesystem_binds_the_real_root_and_devices_writable() {
    let mut s = sandbox(Path::new("/p"));
    s.open_filesystem = true;
    let args: Vec<String> = bwrap_args(&s, &argv("true"))
        .unwrap()
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let has = |seq: &[&str]| args.windows(seq.len()).any(|w| w == seq);
    assert!(has(&["--bind", "/", "/"]), "{args:?}");
    assert!(has(&["--dev-bind", "/dev", "/dev"]), "{args:?}");
    assert!(!args.contains(&"--ro-bind".to_string()), "{args:?}");
    assert!(
        !args.contains(&"--unshare-net".to_string()),
        "the network is the machine's own: {args:?}"
    );
    s.open_filesystem = false;
    let args: Vec<String> = bwrap_args(&s, &argv("true"))
        .unwrap()
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    assert!(args.windows(3).any(|w| w == ["--ro-bind", "/", "/"]));
    assert!(args.windows(2).any(|w| w == ["--dev", "/dev"]));
}

#[test]
fn an_open_seatbelt_profile_has_no_blanket_write_denial_but_keeps_every_carve_out() {
    let mut s = sandbox(Path::new("/proj"));
    s.open_filesystem = true;
    s.readonly_files = vec!["/h/.zshrc".into()];
    s.readonly_subpaths = vec!["/h/.hq".into()];
    s.pinned_dirs = vec!["/h/.config".into()];
    s.hidden_dirs = vec![HiddenDir {
        dir: "/h/.config/gh".into(),
        allow: vec![],
    }];
    let p = seatbelt_profile(&s);
    assert!(!p.contains("(deny file-write*)"), "{p}");
    assert!(!p.contains("(allow file-write*"), "{p}");
    assert!(p.contains("(deny file-write* (literal \"/h/.zshrc\"))"));
    assert!(p.contains("(deny file-write* (subpath \"/h/.hq\"))"));
    assert!(p.contains("(deny file-write-unlink (literal \"/h/.config\"))"));
    assert!(p.contains("(deny file-read-data (subpath \"/h/.config/gh\"))"));
    s.open_filesystem = false;
    assert!(seatbelt_profile(&s).contains("(deny file-write*)(allow file-write*"));
}

#[test]
fn a_program_is_taken_only_from_a_place_only_root_can_write() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    // The shell is root's on every system these tests run on.
    let sh =
        trusted_in("sh", ["/bin", "/usr/bin"].iter().map(PathBuf::from)).expect("a root-owned sh");
    assert!(sh.is_absolute() && sh.is_file());
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap();
    let planted = dir.join("git");
    std::fs::write(&planted, "#!/bin/sh\n").unwrap();
    std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o755)).unwrap();
    let as_root = std::fs::metadata(&dir).unwrap().uid() == 0;
    // A directory anyone can write is never trusted, whoever owns it.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(trusted_in("git", std::iter::once(dir.clone())), None);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    // Nor a file anyone can write.
    std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o777)).unwrap();
    assert_eq!(trusted_in("git", std::iter::once(dir.clone())), None);
    std::fs::set_permissions(&planted, std::fs::Permissions::from_mode(0o755)).unwrap();
    // A directory the user owns is the case that matters: an agent runs as the user.
    if !as_root {
        assert_eq!(trusted_in("git", std::iter::once(dir.clone())), None);
    }
    // A relative PATH entry names nothing.
    assert_eq!(
        trusted_in("sh", std::iter::once(PathBuf::from("bin"))),
        None
    );
}

#[test]
fn any_loopback_port_is_allowed_except_the_listed_ones_and_never_the_proxy_port() {
    let mut s = sandbox(Path::new("/proj"));
    s.network = Network::Proxy {
        port: 18080,
        unix_sockets: vec![],
        relay: None,
        loopback_ports: vec![],
        loopback_except: Some(vec![5037, 18080, 5678]),
    };
    let p = seatbelt_profile(&s);
    let at = |needle: &str| {
        p.find(needle)
            .unwrap_or_else(|| panic!("{needle} missing: {p}"))
    };
    assert!(p.contains("(remote ip \"localhost:*\")"), "{p}");
    assert!(
        at("(deny network-outbound (remote ip \"localhost:5037\"))")
            > at("(remote ip \"localhost:*\")")
    );
    assert!(p.contains("(deny network-outbound (remote ip \"localhost:5678\"))"));
    assert!(
        !p.contains("(deny network-outbound (remote ip \"localhost:18080\"))"),
        "{p}"
    );
}

#[test]
fn a_program_from_path_is_warned_about_once() {
    let p = Path::new("/example/bin/once-only-tool");
    assert!(first_time_seen(p), "the first sighting is reported");
    assert!(
        !first_time_seen(p),
        "the same program is not reported again"
    );
    assert!(first_time_seen(Path::new("/example/bin/another-tool")));
}

#[test]
fn a_command_that_may_only_look_is_given_nothing_to_write() {
    let mut s = sandbox(Path::new("/project"));
    s.readonly_project = true;
    s.alone = true;
    let profile = seatbelt_profile(&s);
    assert!(profile.contains("(deny file-write*)"), "{profile}");
    assert!(!profile.contains("(allow file-write*"), "{profile}");
    s.writable = vec!["/scratch".into()];
    assert!(seatbelt_profile(&s).contains("(allow file-write* (subpath \"/scratch\") )"));
    for closed in [
        r##"(regex #"^/dev/(cu|tty)\.")"##,
        "(deny iokit-open)",
        "(deny signal)(allow signal (target same-sandbox))",
        "(deny mach-lookup)(allow mach-lookup (global-name ",
    ] {
        assert!(profile.contains(closed), "{profile}");
    }
    let project = s.project.clone().into_os_string();
    let args = bwrap_args(&s, &["true".into()]).unwrap();
    assert!(args.windows(2).any(|w| w[0] == "--dev" && w[1] == "/dev"));
    assert!(!args.windows(2).any(|w| w[0] == "--bind" && w[1] == project));
}
