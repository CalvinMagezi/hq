//! The connector's own TLS door: the device ends TLS for its public name and gets the
//! certificate itself, so a forwarder in front (`hq edge`) only ever passes encrypted bytes.
//! Threat model, limits and operation: `docs/security/CONNECTOR_TLS.md`.
//!
//! Off by default (`mcp_connector.tls.enabled`), refused under profile `lite` like the connector
//! itself. This module takes streams and serves them; it opens no listener. Whoever owns the
//! stream source calls [`ConnectorTls::serve`] per connection and spawns [`ConnectorTls::run`]
//! once.

mod acceptor;
mod acme;
mod apps;
mod certs;
mod gate;
pub(crate) mod keeper;
mod listener;
mod renew;
mod store;
#[cfg(test)]
pub(crate) mod tests;

pub use acceptor::{ConnectorAcceptor, MAX_CONNECTIONS, Served, Timeouts};
pub use apps::{AppDoor, AppName, Routed};
pub use gate::{
    CONNECTOR_PATHS, is_connector_path, is_connector_territory, refuse_connector_paths,
};
pub(crate) use gate::{STRIPPED_HEADERS, not_found};
pub(crate) use listener::spawn_door;

use crate::WsState;
use acme::{AcmeHttp, AcmeSettings};
use axum::Router;
use gate::Gate;
use hq_core::config::{ConnectorTlsSettings, McpConnectorConfig};
use keeper::CertKeeper;
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use store::PrivateDir;
use tokio::io::{AsyncRead, AsyncWrite};

/// The ALPN protocol a CA validates TLS-ALPN-01 with (RFC 8737).
pub(crate) const ACME_TLS_ALPN: &[u8] = b"acme-tls/1";

/// Why something on this door failed. Nothing here carries a secret, so every variant may be
/// logged and shown to the owner.
#[derive(Debug, thiserror::Error)]
pub enum TlsError {
    #[error("TLS configuration: {0}")]
    Config(String),
    #[error("certificate: {0}")]
    Certificate(String),
    #[error("private store: {0}")]
    Store(String),
    #[error("too many connections")]
    Busy,
    #[error("timed out waiting for {0}")]
    Timeout(&'static str),
    #[error("TLS handshake: {0}")]
    Handshake(String),
    #[error("refused: {0}")]
    Refused(&'static str),
    #[error("HTTP: {0}")]
    Http(String),
    #[error("ACME: {0}")]
    Acme(String),
    /// The CA's rate limit; the certificate in use, if any, is kept.
    #[error("the CA's rate limit was reached: {detail}")]
    RateLimited {
        retry_after: Option<Duration>,
        detail: String,
    },
}

/// Where the certificate stands, for `hq connector status` and the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TlsState {
    /// No certificate yet; one is being asked for.
    NoCertificate,
    Valid,
    /// A renewal is under way; the current certificate keeps serving.
    Renewing,
    /// The CA's limit is holding the next order; the current certificate keeps serving.
    RateLimited,
    /// The last order failed; it is tried again after a wait.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TlsStatus {
    pub state: TlsState,
    pub host: String,
    /// Unix seconds.
    pub not_after: Option<i64>,
    /// Unix seconds: the earliest the next order may start.
    pub next_attempt_at: Option<i64>,
    pub last_error: Option<String>,
}

/// The connector's TLS door: the acceptor and the machinery that keeps its certificate fresh.
pub struct ConnectorTls {
    acceptor: ConnectorAcceptor,
    keeper: CertKeeper,
}

/// Everything `ConnectorTls` needs, spelled out so tests can point it at a test CA.
pub(crate) struct Parts {
    pub acme: AcmeSettings,
    pub http: AcmeHttp,
    pub store: PrivateDir,
    pub gate: Gate,
    pub router: Router,
}

impl ConnectorTls {
    /// The door for this server, or `None` when `mcp_connector.tls` is off. `router` is the
    /// one already built for the main listener; building a second would start the server's
    /// background watchers twice.
    pub fn for_state(
        state: &Arc<WsState>,
        router: Router,
        cfg: &McpConnectorConfig,
    ) -> Result<Option<Arc<Self>>, String> {
        let Some(tls) = cfg.tls_settings(state.web_auth_token.as_deref())? else {
            return Ok(None);
        };
        if state.profile().is_lite() {
            return Err("mcp_connector.tls is not available under profile: lite".into());
        }
        let connector = state
            .connector
            .as_ref()
            .ok_or("mcp_connector.tls needs the connector to be on and valid")?;
        if connector.public != format!("https://{}", tls.authority) {
            return Err("mcp_connector.tls is for a different origin than the connector".into());
        }
        if connector.consent == connector.public {
            return Err(
                "mcp_connector.tls needs authorize_url: the consent page is never served on the \
                 public name this door answers on"
                    .into(),
            );
        }
        let checking = state.clone();
        let live_grant = Arc::new(move |token: &str| {
            checking
                .db
                .with_conn(|c| {
                    hq_db::mcp_connector::grant_for_access_token(c, token, crate::oauth::now())
                })
                .ok()
                .flatten()
                .is_some()
        });
        let http = AcmeHttp::new(AcmeHttp::default_client().map_err(|e| e.to_string())?);
        let parts = Parts {
            acme: acme_settings(&tls),
            http,
            store: PrivateDir::under_vault(&state.vault_path),
            gate: Gate::new(&tls.authority, live_grant),
            router,
        };
        Self::from_parts(parts)
            .map(|t| Some(Arc::new(t)))
            .map_err(|e| e.to_string())
    }

    pub(crate) fn from_parts(parts: Parts) -> Result<Self, TlsError> {
        let host = parts.acme.host.to_ascii_lowercase();
        let keeper = CertKeeper::new(parts.acme, parts.http, parts.store);
        let acceptor = ConnectorAcceptor::new(
            &host,
            keeper.live().clone(),
            keeper.challenge().clone(),
            parts.gate,
            parts.router,
        )?;
        Ok(Self { acceptor, keeper })
    }

    /// Serves one connection from the forwarder to its end. The caller spawns it per stream.
    pub async fn serve<S>(&self, stream: S) -> Result<Served, TlsError>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        self.acceptor.serve(stream).await
    }

    #[cfg(test)]
    pub(crate) fn challenge_slot(&self) -> &certs::ChallengeSlot {
        self.keeper.challenge()
    }

    #[cfg(test)]
    pub(crate) fn acceptor(&self) -> &ConnectorAcceptor {
        &self.acceptor
    }

    #[cfg(test)]
    pub(crate) fn acceptor_mut(&mut self) -> &mut ConnectorAcceptor {
        &mut self.acceptor
    }

    /// Keeps the certificate fresh for as long as it runs: orders one when there is none, and
    /// again two thirds of the way through each. Needs the acceptor taking connections, since
    /// the CA's validation arrives on it. Never returns.
    pub async fn run(&self) {
        self.keeper.run().await;
    }

    /// Orders a certificate now and installs it. A failure leaves the certificate in use, if
    /// there is one, and sets the wait before the next try.
    pub async fn order_now(&self) {
        self.keeper.order_now().await;
    }

    pub fn status(&self) -> TlsStatus {
        self.keeper.status()
    }
}

fn acme_settings(tls: &ConnectorTlsSettings) -> AcmeSettings {
    AcmeSettings {
        host: tls.host.clone(),
        directory_url: tls.directory_url.clone(),
        contact_email: tls.contact_email.clone(),
        // `tls_settings` refuses a configuration that has not agreed.
        agreed_to_terms: true,
    }
}
