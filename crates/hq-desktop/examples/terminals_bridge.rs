//! Runs the Terminals window's page in an ordinary browser against the real terminal logic, so
//! the window can be checked without the Tauri shell: a host in this process, real shells, the
//! real layout code, and the page's files served from a folder.
//!
//! `cargo run -p hq-desktop --example terminals_bridge -- <ui/dist folder> <port>`
//!
//! The page talks to it through `ui/dev/terminals-http.ts` (POST `/api/<command>`, and the pane
//! events as a server-sent stream at `/events`). It binds loopback only and keeps its layout and
//! host in a throwaway folder, which is deleted when it stops. Not part of the app.

use axum::extract::{Path as UrlPath, State};
use axum::http::{StatusCode, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hq_desktop::mods::Mods;
use hq_desktop::terminals::app::{Action, App};
use hq_desktop::terminals::own_host;
use hq_desktop::terminals::wire::wire;
use hq_host::{Host, Server};
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::broadcast;

/// The page's policy, as in `tauri.conf.json`, with this server's own origin allowed to connect.
const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; font-src 'self'; connect-src 'self'; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

struct Shared {
    app: Arc<App>,
    mods: Arc<Mods>,
    dist: PathBuf,
    events: broadcast::Sender<String>,
}

#[tokio::main]
async fn main() {
    let mut args = std::env::args().skip(1);
    let dist = PathBuf::from(args.next().expect("the ui/dist folder"));
    let port: u16 = args.next().and_then(|p| p.parse().ok()).unwrap_or(0);
    let work = tempfile::tempdir().expect("a work folder");
    let desktop_dir = work.path().join("desktop");
    let host_dir = own_host::host_dir(&desktop_dir);
    let server = Server::bind(&host_dir, Arc::new(Host::new())).expect("a host");
    let stop = server.stop_handle();
    std::thread::spawn(move || server.serve());

    let (events, _) = broadcast::channel::<String>(4096);
    let tx = events.clone();
    let sink: hq_desktop::terminals::session::Sink = Arc::new(move |pane, event| {
        let _ = tx.send(serde_json::to_string(&wire(pane, &event)).unwrap());
    });
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    // Mods come from HQ_DESKTOP_DIR/mods when it is set, so a check can drop files in; otherwise
    // from the throwaway folder.
    let mods_home = std::env::var_os("HQ_DESKTOP_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| desktop_dir.clone());
    let mods = Arc::new(Mods::new(&mods_home));
    eprintln!("mods folder: {}", mods.dir().display());
    let app = Arc::new(App::new(desktop_dir, home, sink));
    let shared = Arc::new(Shared {
        app,
        mods,
        dist,
        events,
    });
    let router = Router::new()
        .route(
            "/",
            get(|State(s): State<Arc<Shared>>| file(s, "terminals.html".into())),
        )
        .route("/api/{name}", post(api))
        .route("/events", get(stream))
        .route(
            "/{*file}",
            get(|State(s): State<Arc<Shared>>, UrlPath(f): UrlPath<String>| file(s, f)),
        )
        .with_state(shared);
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port))
        .await
        .unwrap();
    println!(
        "terminals bridge on http://{}",
        listener.local_addr().unwrap()
    );
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .unwrap();
    stop.stop();
}

async fn file(shared: Arc<Shared>, name: String) -> Response {
    let safe = !name.contains("..") && !name.starts_with('/');
    let path = shared.dist.join(&name);
    match (safe, tokio::fs::read(&path).await) {
        (true, Ok(bytes)) => {
            let kind = match path.extension().and_then(|e| e.to_str()) {
                Some("html") => "text/html",
                Some("js") => "text/javascript",
                Some("css") => "text/css",
                _ => "application/octet-stream",
            };
            (
                [
                    (header::CONTENT_TYPE, kind),
                    (header::CONTENT_SECURITY_POLICY, CSP),
                ],
                bytes,
            )
                .into_response()
        }
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn num(v: &Value, key: &str) -> u16 {
    v.get(key).and_then(Value::as_u64).unwrap_or(0) as u16
}

async fn api(
    State(shared): State<Arc<Shared>>,
    UrlPath(name): UrlPath<String>,
    Json(args): Json<Value>,
) -> Response {
    let app = shared.app.clone();
    let mods = shared.mods.clone();
    let done = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let err = |e: hq_desktop::terminals::app::AppError| e.to_string();
        Ok(match name.as_str() {
            "terminals_start" => Value::Null,
            "terminals_view" => json!(app.view()),
            "terminals_act" => {
                let action: Action =
                    serde_json::from_value(args["action"].clone()).map_err(|e| e.to_string())?;
                json!(app.act(action).map_err(err)?)
            }
            "terminal_open" => {
                app.open(&text(&args, "pane"), num(&args, "rows"), num(&args, "cols"))
                    .map_err(err)?;
                Value::Null
            }
            "terminal_input" => {
                app.input(&text(&args, "pane"), text(&args, "data").as_bytes())
                    .map_err(err)?;
                Value::Null
            }
            "terminal_resize" => {
                app.resize(&text(&args, "pane"), num(&args, "rows"), num(&args, "cols"))
                    .map_err(err)?;
                Value::Null
            }
            "terminal_detach" => {
                app.detach(&text(&args, "pane"));
                Value::Null
            }
            "terminals_complete" => json!(app.complete(&text(&args, "typed"))),
            "mods_view" => json!(mods.view()),
            "mods_set" => {
                let on = args.get("on").and_then(Value::as_bool).unwrap_or(false);
                json!(mods.set(&text(&args, "id"), on, 1)?)
            }
            other => return Err(format!("no command {other}")),
        })
    })
    .await
    .unwrap();
    match done {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!(e))).into_response(),
    }
}

async fn stream(
    State(shared): State<Arc<Shared>>,
) -> Sse<impl futures::Stream<Item = Result<Event, std::convert::Infallible>>> {
    let rx = shared.events.subscribe();
    let events = futures::stream::unfold(rx, |mut rx| async move {
        loop {
            match rx.recv().await {
                Ok(line) => return Some((Ok(Event::default().data(line)), rx)),
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return None,
            }
        }
    });
    Sse::new(events).keep_alive(KeepAlive::default())
}
