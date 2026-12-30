use super::*;
use crate::chrome_bridge::ProbeServer;
use tungstenite::client::IntoClientRequest;

struct Host {
    _dir: tempfile::TempDir,
    socket: PathBuf,
    server: ProbeServer,
    port: u16,
}

/// A bridge and its link on a port of the test's own.
fn host() -> Host {
    // A Unix socket path has a short limit.
    let dir = tempfile::Builder::new()
        .prefix("hql")
        .tempdir_in("/tmp")
        .expect("tempdir");
    let socket = dir.path().join("b.sock");
    let server = ProbeServer::bind(socket.clone()).expect("bind bridge");
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind link");
    let port = listener.local_addr().expect("addr").port();
    let at = socket.clone();
    std::thread::spawn(move || serve(&listener, &at));
    Host {
        _dir: dir,
        socket,
        server,
        port,
    }
}

type Client = WebSocket<TcpStream>;

fn dial(port: u16, origin: &str) -> Result<Client, String> {
    let stream = TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .map_err(|e| e.to_string())?;
    let mut request = format!("ws://127.0.0.1:{port}/")
        .into_client_request()
        .map_err(|e| e.to_string())?;
    request
        .headers_mut()
        .insert("origin", origin.parse().expect("origin"));
    tungstenite::client(request, stream)
        .map(|(ws, _)| ws)
        .map_err(|e| e.to_string())
}

fn hear_one(ws: &mut Client) -> Option<Value> {
    loop {
        match ws.read() {
            Ok(Message::Text(t)) => return serde_json::from_str(&t).ok(),
            Ok(Message::Ping(_) | Message::Pong(_)) => {}
            _ => return None,
        }
    }
}

const NONCE: &str = "0123456789abcdef0123456789abcdef";

/// The extension's half of the handshake, with whatever key it holds.
fn greet(ws: &mut Client, key: &str) -> Option<Value> {
    ws.send(Message::text(
        json!({ "type": "auth_hello", "nonce": NONCE }).to_string(),
    ))
    .expect("hello");
    let challenge = hear_one(ws)?;
    let theirs = challenge["nonce"].as_str()?;
    let key = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
    let proof = hmac::sign(&key, proof_text("hq-browser", NONCE, theirs).as_bytes());
    ws.send(Message::text(
        json!({ "type": "auth_proof", "proof": hex::encode(proof) }).to_string(),
    ))
    .expect("proof");
    hear_one(ws)
}

const ORIGIN: &str = "moz-extension://4a1c0f2e-0000-4000-8000-000000000000";

#[test]
fn a_paired_browser_reaches_the_bridge_and_answers_it() {
    let host = host();
    let key = pair(&host.socket).expect("pair");
    let mut ws = dial(host.port, ORIGIN).expect("dial");
    assert_eq!(greet(&mut ws, &key).expect("ok")["type"], "auth_ok");

    ws.send(Message::text(
        json!({ "type": "hello", "profile_id": "p1", "profile_label": "tablet" }).to_string(),
    ))
    .expect("hello");
    assert_eq!(hear_one(&mut ws).expect("ack")["type"], "hello_ack");
    assert_eq!(host.server.profiles()[0].profile_label, "tablet");

    let asked = std::thread::spawn(move || {
        let reply =
            host.server
                .send_command(Some("p1"), "tabs", &json!({}), Duration::from_secs(10));
        (reply, host)
    });
    let cmd = hear_one(&mut ws).expect("command");
    assert_eq!(cmd["op"], "tabs");
    ws.send(Message::text(
        json!({ "type": "cmd_result", "id": cmd["id"], "profile_id": "p1", "ok": true,
                "result": { "tabs": [] } })
        .to_string(),
    ))
    .expect("result");
    let (reply, _host) = asked.join().expect("join");
    assert_eq!(reply.expect("reply")["ok"], true);
}

#[test]
fn the_wrong_code_is_turned_away_and_the_server_proves_itself() {
    let host = host();
    let key = pair(&host.socket).expect("pair");

    let mut wrong = dial(host.port, ORIGIN).expect("dial");
    assert!(greet(&mut wrong, "not-the-code-not-the-code-not-the-code").is_none());
    assert!(host.server.profiles().is_empty());

    let mut ws = dial(host.port, ORIGIN).expect("dial");
    ws.send(Message::text(
        json!({ "type": "auth_hello", "nonce": NONCE }).to_string(),
    ))
    .expect("hello");
    let challenge = hear_one(&mut ws).expect("challenge");
    let theirs = challenge["nonce"].as_str().expect("nonce");
    let signed = hex::decode(challenge["proof"].as_str().expect("proof")).expect("hex");
    let k = hmac::Key::new(hmac::HMAC_SHA256, key.as_bytes());
    let text = proof_text("hq-server", NONCE, theirs);
    assert!(hmac::verify(&k, text.as_bytes(), &signed).is_ok());
    assert!(
        !challenge.to_string().contains(&key),
        "the key never travels"
    );
}

#[test]
fn a_command_sent_before_the_proof_goes_nowhere() {
    let host = host();
    pair(&host.socket).expect("pair");
    let mut ws = dial(host.port, ORIGIN).expect("dial");
    ws.send(Message::text(
        json!({ "type": "hello", "profile_id": "p1" }).to_string(),
    ))
    .expect("send");
    assert!(hear_one(&mut ws).is_none());
    assert!(host.server.profiles().is_empty());
}

#[test]
fn a_web_page_and_an_unpaired_host_are_refused() {
    let host = host();
    let unpaired = dial(host.port, ORIGIN).map(|mut ws| {
        ws.send(Message::text(
            json!({ "type": "auth_hello", "nonce": NONCE }).to_string(),
        ))
        .ok();
        hear_one(&mut ws)
    });
    assert!(!matches!(unpaired, Ok(Some(_))), "{unpaired:?}");

    pair(&host.socket).expect("pair");
    assert!(dial(host.port, "https://example.com").is_err());
}

#[test]
fn unpairing_closes_an_open_link() {
    let host = host();
    let key = pair(&host.socket).expect("pair");
    let mut ws = dial(host.port, ORIGIN).expect("dial");
    assert_eq!(greet(&mut ws, &key).expect("ok")["type"], "auth_ok");
    assert!(unpair(&host.socket).expect("unpair"));
    assert!(hear_one(&mut ws).is_none(), "the link should close");
    assert!(!unpair(&host.socket).expect("again"));
}

#[test]
fn the_key_file_is_private_and_stays_the_same() {
    use std::os::unix::fs::PermissionsExt;
    let host = host();
    let first = pair(&host.socket).expect("pair");
    assert_eq!(pair(&host.socket).expect("again"), first);
    assert_eq!(first.len(), 64);
    let mode = std::fs::metadata(key_path(&host.socket))
        .expect("key")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600);
}
