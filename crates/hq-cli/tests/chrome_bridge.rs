#![cfg(unix)]

use hq_host::chrome_bridge::{
    MAX_NATIVE_MESSAGE_BYTES, ProbeServer, read_json_frame, write_json_frame,
};
use serde_json::json;
use std::io::Write;
use std::process::{Command, Stdio};

fn hq_bin() -> &'static str {
    env!("CARGO_BIN_EXE_hq")
}

#[test]
fn two_simultaneous_chrome_bridge_subprocesses_register_distinct_profiles() {
    let dir = tempfile::Builder::new()
        .prefix("hqcb-")
        .tempdir_in("/tmp")
        .expect("tempdir");
    let sock = dir.path().join("cb.sock");
    let mut server = ProbeServer::bind(sock.clone()).expect("bind probe server");

    let spawn_bridge = || {
        Command::new(hq_bin())
            .args([
                "chrome-bridge",
                "--socket",
                sock.to_str().expect("utf8 socket path"),
                "chrome-extension://jddbookhelkaogbnogonmockhfhafpbn/",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn hq chrome-bridge")
    };

    let mut proc_a = spawn_bridge();
    let mut proc_b = spawn_bridge();

    let mut stdin_a = proc_a.stdin.take().unwrap();
    let mut stdout_a = proc_a.stdout.take().unwrap();
    let mut stdin_b = proc_b.stdin.take().unwrap();
    let mut stdout_b = proc_b.stdout.take().unwrap();

    write_json_frame(
        &mut stdin_a,
        &json!({
            "type": "hello",
            "profile_id": "chrome-prof-1",
            "profile_label": "Profile 1",
            "extension_id": "jddbookhelkaogbnogonmockhfhafpbn",
            "tabs": [{"id": 101, "url": "https://example.com"}]
        }),
    )
    .expect("hello A");
    write_json_frame(
        &mut stdin_b,
        &json!({
            "type": "hello",
            "profile_id": "chrome-prof-2",
            "profile_label": "Profile 2",
            "extension_id": "jddbookhelkaogbnogonmockhfhafpbn",
            "tabs": [{"id": 202, "url": "chrome://settings"}]
        }),
    )
    .expect("hello B");

    let ack_a = read_json_frame(&mut stdout_a)
        .expect("read ack A")
        .expect("ack A frame");
    let ack_b = read_json_frame(&mut stdout_b)
        .expect("read ack B")
        .expect("ack B frame");

    assert_eq!(ack_a["type"], "hello_ack");
    assert_eq!(ack_a["profile_id"], "chrome-prof-1");
    assert_eq!(ack_b["type"], "hello_ack");
    assert_eq!(ack_b["profile_id"], "chrome-prof-2");

    let profiles = server.profiles();
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0].profile_id, "chrome-prof-1");
    assert_eq!(profiles[1].profile_id, "chrome-prof-2");

    // Verify keep-alive ping/pong through the subprocess bridge.
    write_json_frame(
        &mut stdin_a,
        &json!({ "type": "ping", "id": "ka-sub-1", "profile_id": "chrome-prof-1" }),
    )
    .expect("ping A");
    let pong_a = read_json_frame(&mut stdout_a)
        .expect("read pong A")
        .expect("pong A frame");
    assert_eq!(pong_a["type"], "pong");
    assert_eq!(pong_a["id"], "ka-sub-1");

    // Verify oversize frame sent to bridge stdin is rejected cleanly with non-zero exit.
    let oversize_header = ((MAX_NATIVE_MESSAGE_BYTES + 10) as u32).to_le_bytes();
    let _ = stdin_b.write_all(&oversize_header);
    let _ = stdin_b.flush();
    drop(stdin_b);
    let status_b = proc_b.wait().expect("wait proc_b");
    assert!(
        !status_b.success(),
        "oversize frame should cause non-zero exit"
    );

    // Clean EOF on proc_a should exit 0.
    drop(stdin_a);
    let status_a = proc_a.wait().expect("wait proc_a");
    assert!(
        status_a.success(),
        "clean EOF should exit 0, got {status_a}"
    );

    server.shutdown();
}

#[test]
fn bridge_without_a_server_exits_nonzero_and_keeps_stdout_clean() {
    let dir = tempfile::Builder::new()
        .prefix("hqcb-")
        .tempdir_in("/tmp")
        .expect("tempdir");
    let sock = dir.path().join("absent.sock");

    let out = Command::new(hq_bin())
        .args([
            "chrome-bridge",
            "--socket",
            sock.to_str().expect("utf8 path"),
        ])
        .stdin(Stdio::null())
        .output()
        .expect("run hq chrome-bridge");

    assert!(!out.status.success(), "no server must be a failure");
    assert!(
        out.stdout.is_empty(),
        "stdout is the Native Messaging channel and must stay empty"
    );
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("hq chrome-bridge:"),
        "stderr should explain the failure: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn oversize_frame_from_the_socket_ends_the_bridge_without_reaching_stdout() {
    use std::os::unix::net::UnixListener;

    let dir = tempfile::Builder::new()
        .prefix("hqcb-")
        .tempdir_in("/tmp")
        .expect("tempdir");
    let sock = dir.path().join("fake.sock");
    let listener = UnixListener::bind(&sock).expect("bind fake server");

    let mut bridge = Command::new(hq_bin())
        .args([
            "chrome-bridge",
            "--socket",
            sock.to_str().expect("utf8 path"),
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn hq chrome-bridge");
    // stdin stays open: the bridge must exit on the socket-side failure alone.
    let _stdin = bridge.stdin.take().unwrap();

    let (mut conn, _) = listener.accept().expect("accept bridge");
    let header = ((MAX_NATIVE_MESSAGE_BYTES + 1) as u32).to_le_bytes();
    conn.write_all(&header).expect("send oversize header");
    conn.flush().unwrap();

    let out = bridge.wait_with_output().expect("wait for bridge");
    assert!(!out.status.success(), "oversize frame must fail the bridge");
    assert!(
        out.stdout.is_empty(),
        "oversize frame must never be forwarded to stdout"
    );
}
