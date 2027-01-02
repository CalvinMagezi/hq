//! How the model came to each tool it calls, written beside the call's outcome
//! (`hq_db::tool_routing::Route` and `Outcome`). Measurement only: nothing here changes what the
//! model is sent or what a call may do.

use std::collections::HashSet;
use std::sync::Arc;

use hq_db::tool_routing::{Outcome, Route, record_call_route};

/// What this session knows about how its tools reached the model.
#[derive(Default)]
pub(super) struct Routes {
    /// Found by `tool_search` at some point in this session.
    searched: HashSet<String>,
    /// Handed over by a plan or picture note.
    handed: HashSet<String>,
    /// The tool whose schema went with this message's hint.
    ready: Option<String>,
}

impl Routes {
    /// A new message: `ready` is the tool whose schema its hint carries, if any.
    pub(super) fn new_message(&mut self, ready: Option<String>) {
        self.ready = ready;
    }

    pub(super) fn found(&mut self, name: &str) {
        self.searched.insert(name.to_string());
    }

    pub(super) fn handed(&mut self, name: &str) {
        self.handed.insert(name.to_string());
    }

    /// The route to `name`; `deferred` says its schema is not in the model's tool list.
    pub(super) fn of(&self, name: &str, deferred: bool) -> Route {
        if self.searched.contains(name) {
            Route::Searched
        } else if self.ready.as_deref() == Some(name) {
            Route::Ready
        } else if self.handed.contains(name) || !deferred {
            Route::Loaded
        } else {
            Route::Unknown
        }
    }
}

/// A call under way. Its route is written once: by whoever [`settle`](Self::settle)s it with how it
/// ended, or as cancelled when the call is dropped first, as Stop does.
pub(super) struct PendingRoute {
    open: Option<(Arc<hq_db::Database>, String, String, Route)>,
}

impl PendingRoute {
    pub(super) fn new(
        db: Arc<hq_db::Database>,
        session_id: &str,
        tool: &str,
        route: Route,
    ) -> Self {
        Self {
            open: Some((db, session_id.to_string(), tool.to_string(), route)),
        }
    }

    /// The write for a call that ended in `outcome`, to run off the turn's path.
    pub(super) fn settle(mut self, outcome: Outcome) -> impl FnOnce() + Send + 'static {
        let open = self.open.take();
        move || {
            if let Some((db, session_id, tool, route)) = open {
                // Best effort, like the other counters: a measurement never fails a call.
                let _ = db
                    .with_conn(|conn| record_call_route(conn, &session_id, &tool, route, outcome));
            }
        }
    }
}

impl Drop for PendingRoute {
    fn drop(&mut self) {
        if self.open.is_none() {
            return;
        }
        let write = Self {
            open: self.open.take(),
        }
        .settle(Outcome::Cancelled);
        match tokio::runtime::Handle::try_current() {
            Ok(runtime) => {
                runtime.spawn_blocking(write);
            }
            Err(_) => write(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_outranks_the_schema_sent_ahead_and_a_note_counts_as_loaded() {
        let mut routes = Routes::default();
        routes.new_message(Some("a".into()));
        assert_eq!(routes.of("a", true), Route::Ready);
        assert_eq!(routes.of("b", true), Route::Unknown);
        assert_eq!(routes.of("b", false), Route::Loaded);
        routes.handed("b");
        assert_eq!(routes.of("b", true), Route::Loaded);
        routes.found("a");
        assert_eq!(routes.of("a", false), Route::Searched);
        // The next message sends no schema; what a search found stays found.
        routes.new_message(None);
        assert_eq!(routes.of("a", false), Route::Searched);
        assert_eq!(routes.of("c", true), Route::Unknown);
    }
}
