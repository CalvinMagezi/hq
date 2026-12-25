//! Serves the web app on a local port, with the two limits `axum::serve` leaves out: how many
//! connections are held at once, and how long one may sit without sending a request. Without them a
//! program that opens connections and says nothing uses up the process's file descriptors, and then
//! the database, the relays and the daemon in the same process stop too.

use axum::Router;
use hyper::server::conn::http1;
use hyper_util::rt::{TokioIo, TokioTimer};
use hyper_util::service::TowerToHyperService;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;

/// Connections held at once: many tabs, live views and helpers, far from what a crowd can open.
const MAX_CONNECTIONS: u64 = 1024;
/// How long a connection may go without a whole request head, a kept-alive one between requests
/// included. Longer than the two minutes a proxy in front keeps an idle connection, so the proxy
/// lets go first and never sends a request into a closing one.
const IDLE: Duration = Duration::from_secs(150);
/// Pause after a failed accept (out of descriptors, for one), so the loop does not spin.
const ACCEPT_BACKOFF: Duration = Duration::from_millis(200);

/// Serves `app` on `listener` until the process ends.
pub async fn serve(listener: TcpListener, app: Router) {
    // At most half of what the process may open, so the rest of HQ always has room.
    let room = hq_core::open_files::raise().map_or(MAX_CONNECTIONS, |files| files / 2);
    let most = MAX_CONNECTIONS.min(room).max(1) as usize;
    serve_limited(listener, app, most, IDLE).await;
}

async fn serve_limited(listener: TcpListener, app: Router, most: usize, idle: Duration) {
    let slots = Arc::new(Semaphore::new(most));
    loop {
        // Taken before the accept: past the cap a caller waits in the listen queue for a slot.
        let Ok(slot) = slots.clone().acquire_owned().await else {
            return;
        };
        let tcp = match listener.accept().await {
            Ok((tcp, _)) => tcp,
            Err(e) => {
                tracing::warn!("web: a connection could not be accepted: {e}");
                tokio::time::sleep(ACCEPT_BACKOFF).await;
                continue;
            }
        };
        let service = TowerToHyperService::new(app.clone());
        tokio::spawn(async move {
            let served = http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(idle)
                .serve_connection(TokioIo::new(tcp), service)
                .with_upgrades()
                .await;
            if let Err(e) = served {
                tracing::debug!("web: a connection ended early: {e}");
            }
            drop(slot);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpStream;

    async fn serving(most: usize, idle: Duration) -> std::net::SocketAddr {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new().route("/", get(|| async { "up" }));
        tokio::spawn(serve_limited(listener, app, most, idle));
        addr
    }

    async fn ask(addr: std::net::SocketAddr) -> String {
        let mut tcp = TcpStream::connect(addr).await.unwrap();
        tcp.write_all(b"GET / HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n")
            .await
            .unwrap();
        let mut answer = String::new();
        tcp.read_to_string(&mut answer).await.unwrap();
        answer
    }

    #[tokio::test]
    async fn a_crowd_that_says_nothing_is_let_go_and_the_next_caller_is_answered() {
        let addr = serving(3, Duration::from_millis(300)).await;
        let mut crowd = Vec::new();
        for i in 0..6 {
            let mut tcp = TcpStream::connect(addr).await.unwrap();
            if i % 2 == 0 {
                tcp.write_all(b"GET / HTTP/1.1\r\nHost:").await.unwrap();
            }
            crowd.push(tcp);
        }
        let answer = tokio::time::timeout(Duration::from_secs(10), ask(addr))
            .await
            .expect("the crowd held every slot");
        assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    }

    #[tokio::test]
    async fn a_slow_answer_and_a_second_request_on_one_connection_are_not_cut() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let slow = get(|| async {
            tokio::time::sleep(Duration::from_millis(600)).await;
            "done"
        });
        let app = Router::new().route("/", slow);
        tokio::spawn(serve_limited(listener, app, 1, Duration::from_millis(200)));
        let mut tcp = TcpStream::connect(addr).await.unwrap();
        for _ in 0..2 {
            tcp.write_all(b"GET / HTTP/1.1\r\nHost: x\r\n\r\n")
                .await
                .unwrap();
            let mut buf = vec![0u8; 1024];
            let n = tcp.read(&mut buf).await.unwrap();
            let answer = String::from_utf8_lossy(&buf[..n]).into_owned();
            assert!(answer.contains("done"), "{answer}");
        }
    }
}
