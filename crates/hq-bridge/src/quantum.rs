//! Keys agreed with a paired machine that a quantum computer cannot work out later from a recording.
//! A connection agrees X25519 and ML-KEM together (`X25519MLKEM768`) when both ends know
//! how, and X25519 alone with a machine whose HQ is older. Every endpoint here starts from
//! [`builder`]: iroh's own preset picks a library that has no ML-KEM.

use iroh::endpoint::{Builder, Connection, Endpoint, presets};
use noq::crypto::rustls::HandshakeData;
use rustls::{NamedGroup, crypto::aws_lc_rs};
use std::sync::Arc;

/// An endpoint builder that offers ML-KEM first. rustls' `prefer-post-quantum` feature sets the order.
pub fn builder() -> Builder {
    Endpoint::builder(presets::Minimal).crypto_provider(Arc::new(aws_lc_rs::default_provider()))
}

/// Whether the keys of `conn` were agreed with ML-KEM. A connection that does not say is not.
pub fn is_safe(conn: &Connection) -> bool {
    conn.handshake_data()
        .and_then(|data| data.downcast::<HandshakeData>().ok())
        .and_then(|data| data.negotiated_key_exchange_group)
        == Some(NamedGroup::X25519MLKEM768)
}
