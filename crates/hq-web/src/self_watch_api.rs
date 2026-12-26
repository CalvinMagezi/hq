//! What HQ's own apps tell HQ went wrong (`POST /api/faults`: a page error, a phone app crash),
//! and how long HQ's own pages took. Both feed `hq_tools::kept::release` and stay on this HQ's
//! device. Times are kept by route template (`/api/task/{id}`), never by address, and nothing of a
//! request or an answer is kept.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{DefaultBodyLimit, MatchedPath, Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use hq_db::Database;
use hq_db::self_watch::{self, RouteTotals};
use hq_tools::kept::release;
use serde::Deserialize;
use serde_json::json;

use crate::WsState;

pub(crate) const FAULTS_PATH: &str = "/api/faults";
const MAX_BODY: usize = 16 * 1024;
const MAX_REPORTS: usize = 20;
/// Kept in memory this long, so a busy screen is one write and not one per request.
const FLUSH_EVERY: Duration = Duration::from_secs(5 * 60);
/// A route holding one of these waits on something outside HQ, or moves a file, so its time says
/// nothing about HQ.
const NOT_TIMED: &[&str] = &[
    "screen",
    "export",
    "backup",
    "download",
    "github",
    "google",
    "connector",
    "copilot",
    "openrouter",
    "usage",
    "push",
    "status/ai",
    "faults",
];

pub(crate) fn routes(router: axum::Router<Arc<WsState>>) -> axum::Router<Arc<WsState>> {
    router.route(
        FAULTS_PATH,
        post(report).layer(DefaultBodyLimit::max(MAX_BODY)),
    )
}

#[derive(Debug, Deserialize)]
struct Body {
    faults: Vec<One>,
}

#[derive(Debug, Deserialize)]
struct One {
    kind: String,
    #[serde(default)]
    what: String,
    #[serde(default)]
    place: String,
    #[serde(default)]
    screen: String,
    /// The reporting app's own build, when it is not HQ's.
    #[serde(default)]
    build: Option<String>,
}

fn keep(db: &Database, faults: Vec<One>, now: i64) -> anyhow::Result<usize> {
    let own = release::own_build();
    // A phone app reports under its own version; HQ's build was running too.
    self_watch::note_build(db, &own, now)?;
    let mut kept = 0;
    for one in faults.into_iter().take(MAX_REPORTS) {
        let build = one
            .build
            .filter(|b| !b.is_empty())
            .unwrap_or_else(|| own.clone());
        let report = release::Report {
            kind: one.kind,
            what: one.what,
            place: one.place,
            screen: one.screen,
        };
        if release::record(db, &report, &build, now)? {
            kept += 1;
        }
    }
    Ok(kept)
}

async fn report(State(state): State<Arc<WsState>>, Json(body): Json<Body>) -> Response {
    match keep(&state.db, body.faults, chrono::Utc::now().timestamp()) {
        Ok(kept) => Json(json!({ "kept": kept })).into_response(),
        Err(e) => {
            tracing::warn!(error = %e, "faults: not kept");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Route times waiting to be written.
#[derive(Default)]
pub(crate) struct RouteTimes(Mutex<HashMap<String, RouteTotals>>);

impl RouteTimes {
    fn add(&self, route: &str, timed: Option<Duration>, failed: bool) {
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let t = all.entry(route.to_string()).or_default();
        t.requests += 1;
        t.failed += i64::from(failed);
        if let Some(took) = timed {
            t.calls += 1;
            t.total_ms += i64::try_from(took.as_millis()).unwrap_or(i64::MAX);
        }
    }

    pub(crate) fn flush(&self, db: &Database, now: i64) {
        let waiting = std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner));
        for (route, totals) in waiting {
            if let Err(e) = self_watch::add_route_times(db, now, &route, &totals) {
                tracing::debug!(error = %e, "route times not kept");
                return;
            }
        }
    }
}

/// Writes what the middleware counted, every few minutes while there is something to write.
pub(crate) fn spawn_flush(times: Arc<RouteTimes>, db: Database) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(FLUSH_EVERY).await;
            let (times, db) = (times.clone(), db.clone());
            let done = tokio::task::spawn_blocking(move || {
                times.flush(&db, chrono::Utc::now().timestamp());
            });
            if done.await.is_err() {
                return;
            }
        }
    });
}

/// Times reads of HQ's own API and counts the calls HQ itself failed.
pub(crate) async fn time(
    State(times): State<Arc<RouteTimes>>,
    req: Request,
    next: Next,
) -> Response {
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(MatchedPath::as_str)
        .filter(|p| p.starts_with("/api/") && !NOT_TIMED.iter().any(|skip| p.contains(skip)))
        .map(str::to_string);
    let Some(route) = route else {
        return next.run(req).await;
    };
    let read = req.method() == Method::GET;
    let started = Instant::now();
    let res = next.run(req).await;
    let timed = (read && res.status().is_success()).then(|| started.elapsed());
    times.add(
        &route,
        timed,
        res.status() == StatusCode::INTERNAL_SERVER_ERROR,
    );
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body as HttpBody;
    use axum::routing::get;
    use tower::ServiceExt;

    #[tokio::test]
    async fn reads_are_timed_by_route_template_and_failures_counted() {
        let times = Arc::new(RouteTimes::default());
        let app: axum::Router = axum::Router::new()
            .route(
                "/api/task/{id}",
                get(|| async { "ok" }).post(|| async { "ok" }),
            )
            .route(
                "/api/broken",
                get(|| async { StatusCode::INTERNAL_SERVER_ERROR }),
            )
            .route("/api/screen", get(|| async { "slow by nature" }))
            .layer(axum::middleware::from_fn_with_state(times.clone(), time));
        for (method, path) in [
            ("GET", "/api/task/one"),
            ("GET", "/api/task/two"),
            ("POST", "/api/task/one"),
            ("GET", "/api/broken"),
            ("GET", "/api/screen"),
            ("GET", "/nowhere"),
        ] {
            let req = Request::builder()
                .method(method)
                .uri(path)
                .body(HttpBody::empty())
                .unwrap();
            app.clone().oneshot(req).await.unwrap();
        }
        let db = Database::open_memory().unwrap();
        times.flush(&db, 3600);
        let kept = self_watch::route_times(&db, 3600, 7200).unwrap();
        let routes: Vec<&str> = kept.iter().map(|(r, _)| r.as_str()).collect();
        assert_eq!(routes, ["/api/broken", "/api/task/{id}"]);
        let task = &kept[1].1;
        assert_eq!((task.calls, task.requests, task.failed), (2, 3, 0));
        assert_eq!((kept[0].1.calls, kept[0].1.failed), (0, 1));
        assert!(times.0.lock().unwrap().is_empty());
    }

    #[test]
    fn reports_are_capped_and_unknown_kinds_dropped() {
        let db = Database::open_memory().unwrap();
        let one = |kind: &str, what: &str| One {
            kind: kind.into(),
            what: what.into(),
            place: "a.js:1".into(),
            screen: String::new(),
            build: None,
        };
        let mut many: Vec<One> = (0..30).map(|_| one("web_error", "Error: x")).collect();
        assert_eq!(keep(&db, many.split_off(0), 10).unwrap(), MAX_REPORTS);
        assert_eq!(keep(&db, vec![one("crash", "made up")], 10).unwrap(), 0);
        assert_eq!(
            self_watch::faults(&db, 0).unwrap()[0].count,
            MAX_REPORTS as i64
        );
    }
}
