use super::*;
use crate::{WsState, create_router};
use axum::Router;
use axum::http::Request;
use axum::routing::{any, get};
use tower::ServiceExt;

const MINE: &str = "local-web-token";
const THEIRS: &str = "other-web-token";

/// A stand-in for the other HQ, on loopback: it says who it is, and repeats what it was asked.
async fn other_hq() -> u16 {
    async fn echo(request: axum::extract::Request) -> Response {
        let (parts, body) = request.into_parts();
        let header = |name: &str| {
            parts
                .headers
                .get(name)
                .and_then(|v| v.to_str().ok())
                .unwrap_or("")
                .to_string()
        };
        if header("authorization") != format!("Bearer {THEIRS}") {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        let followed = header(FOLLOWED);
        let body = axum::body::to_bytes(body, 1 << 16).await.unwrap();
        Json(json!({
            "method": parts.method.to_string(),
            "uri": parts.uri.to_string(),
            "followed": followed,
            "body": String::from_utf8_lossy(&body),
        }))
        .into_response()
    }
    async fn socket(ws: WebSocketUpgrade, uri: Uri, headers: HeaderMap) -> Response {
        if headers.get("authorization").and_then(|v| v.to_str().ok())
            != Some(format!("Bearer {THEIRS}").as_str())
        {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        ws.on_upgrade(move |mut socket| async move {
            let _ = socket.send(Message::Text(uri.to_string().into())).await;
            while let Some(Ok(Message::Text(text))) = socket.next().await {
                let _ = socket
                    .send(Message::Text(format!("heard {}", text.as_str()).into()))
                    .await;
            }
        })
    }
    let app = Router::new()
        .route(
            HELLO_PATH,
            get(|| async {
                Json(
                    json!({ "hq_id": "the-other", "edition": "full", "version": "9.9.9",
                    "min_client": 1, "tz": "Etc/UTC", "tz_offset_minutes": 0 }),
                )
            }),
        )
        .route("/ws", get(socket))
        .route("/{*rest}", any(echo));
    serve(app).await
}

async fn serve(app: Router) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    port
}

fn local() -> (tempfile::TempDir, Router) {
    let vault = tempfile::TempDir::new().unwrap();
    let mut state = WsState::new(vault.path().to_path_buf(), None);
    state.web_auth_token = Some(MINE.into());
    // Not the developer's own config.
    state.hq_config = None;
    (vault, create_router(Arc::new(state)))
}

fn asked(method: &str, path: &str, token: &str, body: &str) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:5678")
        .header("authorization", format!("Bearer {token}"))
        .header(SHOWN_HEADER, "1");
    if !body.is_empty() {
        request = request
            .header("content-type", "application/json")
            .header("content-length", body.len());
    }
    request.body(Body::from(body.to_string())).unwrap()
}

async fn answer(app: &Router, request: Request<Body>) -> (StatusCode, Value) {
    let res = app.clone().oneshot(request).await.unwrap();
    let status = res.status();
    let body = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, serde_json::from_slice(&body).unwrap_or(Value::Null))
}

async fn follow(app: &Router, port: u16) -> StatusCode {
    let body = json!({ "port": port, "token": THEIRS }).to_string();
    answer(app, asked("PUT", FOLLOW_PATH, MINE, &body)).await.0
}

#[tokio::test]
async fn nothing_is_passed_on_until_an_hq_is_chosen_and_again_after_it_is_let_go() {
    let port = other_hq().await;
    let (_vault, app) = local();
    let read = || asked("GET", "/api/spaces?view=all", MINE, "");
    let (_, own) = answer(&app, read()).await;
    assert_ne!(own["uri"], "/api/spaces?view=all");

    assert_eq!(follow(&app, port).await, StatusCode::OK);
    let (status, theirs) = answer(&app, read()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(theirs["uri"], "/api/spaces?view=all");
    assert_eq!(theirs["followed"], "1");
    // What does not ask for the shown HQ stays here.
    let mut mine = read();
    mine.headers_mut().remove(SHOWN_HEADER);
    assert_eq!(answer(&app, mine).await.1, own);
    let (_, sent) = answer(&app, asked("POST", "/api/tasks", MINE, r#"{"a":1}"#)).await;
    assert_eq!(sent["method"], "POST");
    assert_eq!(sent["body"], r#"{"a":1}"#);

    answer(&app, asked("DELETE", FOLLOW_PATH, MINE, "")).await;
    let (_, after) = answer(&app, read()).await;
    assert_eq!(after, own);
}

#[tokio::test]
async fn hello_keeps_this_servers_version_under_the_other_hqs_name_for_this_device_only() {
    let port = other_hq().await;
    let (_vault, app) = local();
    let hello = |host: &str| {
        Request::get(HELLO_PATH)
            .header("host", host)
            .header(SHOWN_HEADER, "1")
            .body(Body::empty())
            .unwrap()
    };
    let (_, own) = answer(&app, hello("127.0.0.1:5678")).await;
    follow(&app, port).await;
    let (_, shown) = answer(&app, hello("127.0.0.1:5678")).await;
    assert_eq!(shown["hq_id"], "the-other");
    assert_eq!(shown["version"], own["version"]);
    let (_, visitor) = answer(&app, hello("hq.example.com")).await;
    assert_ne!(visitor["hq_id"], "the-other");
}

#[tokio::test]
async fn only_the_owner_here_chooses_and_only_the_owner_is_passed_on() {
    let port = other_hq().await;
    let (_vault, app) = local();
    let body = json!({ "port": port, "token": THEIRS }).to_string();
    let (status, _) = answer(&app, asked("PUT", FOLLOW_PATH, "wrong", &body)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let mut proxied = asked("PUT", FOLLOW_PATH, MINE, &body);
    proxied
        .headers_mut()
        .insert("x-forwarded-for", HeaderValue::from_static("100.64.0.7"));
    assert_eq!(answer(&app, proxied).await.0, StatusCode::FORBIDDEN);

    follow(&app, port).await;
    let mut proxied = asked("GET", "/api/spaces", MINE, "");
    proxied
        .headers_mut()
        .insert("x-forwarded-for", HeaderValue::from_static("100.64.0.7"));
    assert_eq!(answer(&app, proxied).await.1["followed"], Value::Null);

    // An HQ that was itself asked as the other one answers, and does not pass it further.
    let mut chained = asked("GET", "/api/spaces", MINE, "");
    chained
        .headers_mut()
        .insert(FOLLOWED, HeaderValue::from_static("1"));
    assert_eq!(answer(&app, chained).await.0, StatusCode::CONFLICT);
}

#[tokio::test]
async fn an_hq_that_does_not_answer_is_not_chosen_and_one_that_goes_is_said_to() {
    let (_vault, app) = local();
    let closed = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    assert_eq!(follow(&app, closed).await, StatusCode::BAD_REQUEST);
    let (_, now) = answer(&app, asked("GET", FOLLOW_PATH, MINE, "")).await;
    assert_eq!(now["following"], false);

    // The other HQ stops accepting this device: not a 401, which would sign this device out.
    let port = other_hq().await;
    let body = json!({ "port": port, "token": "taken-back" }).to_string();
    answer(&app, asked("PUT", FOLLOW_PATH, MINE, &body)).await;
    let (status, why) = answer(&app, asked("GET", "/api/spaces", MINE, "")).await;
    assert_eq!(status, StatusCode::BAD_GATEWAY);
    assert_eq!(why["error"], NOT_ACCEPTED);
}

#[tokio::test]
async fn the_chat_socket_reaches_the_other_hq_with_its_sign_in() {
    let port = other_hq().await;
    let (_vault, app) = local();
    follow(&app, port).await;
    let here = serve(app).await;
    let mut ask = format!("ws://127.0.0.1:{here}/ws?thread=a&shown=1")
        .into_client_request()
        .unwrap();
    ask.headers_mut().insert(
        "authorization",
        HeaderValue::from_str(&format!("Bearer {MINE}")).unwrap(),
    );
    let (mut socket, _) = tokio_tungstenite::connect_async(ask).await.unwrap();
    let first = socket.next().await.unwrap().unwrap();
    assert_eq!(first.into_text().unwrap().as_str(), "/ws?thread=a");
    socket
        .send(tungstenite::Message::text("hello"))
        .await
        .unwrap();
    let back = socket.next().await.unwrap().unwrap();
    assert_eq!(back.into_text().unwrap().as_str(), "heard hello");
}

#[test]
fn the_ticket_stays_here() {
    let uri: Uri = "/ws?ticket=abc&thread=a&shown=1".parse().unwrap();
    assert_eq!(socket_url(4000, &uri), "ws://127.0.0.1:4000/ws?thread=a");
    let uri: Uri = "/ws?ticket=abc".parse().unwrap();
    assert_eq!(socket_url(4000, &uri), "ws://127.0.0.1:4000/ws");
}

/// The web app cannot put its token on a socket, so it asks for a ticket first.
#[tokio::test]
async fn a_socket_opened_with_the_owners_ticket_reaches_the_other_hq_too() {
    let port = other_hq().await;
    let (_vault, app) = local();
    follow(&app, port).await;
    let (status, minted) = answer(&app, asked("POST", "/api/ws-ticket", MINE, "")).await;
    assert_eq!(status, StatusCode::OK);
    let here = serve(app).await;
    let ticket = minted["ticket"].as_str().unwrap();
    let (mut socket, _) = tokio_tungstenite::connect_async(format!(
        "ws://127.0.0.1:{here}/ws?ticket={ticket}&thread=a&shown=1"
    ))
    .await
    .unwrap();
    let first = socket.next().await.unwrap().unwrap();
    assert_eq!(first.into_text().unwrap().as_str(), "/ws?thread=a");
}
