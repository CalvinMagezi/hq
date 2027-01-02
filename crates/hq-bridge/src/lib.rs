//! Native Bridge pairing: a one-time ticket shown as a QR code, six digits typed on the machine
//! that shows it, then reconnecting by key alone over iroh. The protocol and its attack notes are
//! in `docs/security/PAIRING.md`; how to use it is in `docs/PAIRING.md`.
//!
//! Nothing here starts on its own. A caller builds a `Bridge`, and a listener exists only between
//! `Bridge::start` with a handler (the long-term service) and `Bridge::open_ticket` (one
//! throwaway endpoint per ticket, closed when the ticket is spent, expired or burned).

pub mod apps;
pub mod beat;
pub mod bridge;
pub mod claude;
pub mod code;
pub mod dns;
pub mod door;
pub mod facts;
pub mod follow;
pub mod from_config;
pub mod handover;
pub mod holder;
mod home;
pub mod host;
pub mod hotspot;
pub mod join;
pub mod key;
pub mod lease;
pub mod limits;
pub mod provision;
pub mod qr;
pub mod quantum;
pub mod replica;
mod seen;
pub mod services;
pub mod setup;
pub mod share;
pub mod state;
pub mod ticket;
pub mod wire;
mod word;

pub use bridge::{
    Bridge, BridgeConfig, Dialer, ForgotEdge, PeerStream, RevokeCallback, SERVICE_ALPN,
    StreamHandler, device_label, echo, echo_handler, error_close_reason, path_kind,
    peer_revoked_us,
};
pub use door::{
    DEFAULT_MAX_STREAMS, DoorTarget, EDGE_ALPN, EdgeDoor, InProcessDoor, InProcessListener,
    LABEL_BYTES, in_process,
};
pub use from_config::{
    ForwardStatus, Forwards, offer_talk_model, services_from_config, start_forwards,
};
pub use host::{Joiner, OpenTicket, PairRequest, PairingSpec, Registrar, Tuning};
pub use iroh::{EndpointId, RelayMode, endpoint::Connection};
pub use join::{JoinOptions, JoinResult, Joined};
pub use services::{
    ForwardListener, ForwardOptions, LinkNow, LinkProbe, SVC_ALPN, ServiceSwitch, Services,
    open_service, run_forward, run_forward_probed,
};
pub use setup::{Role, SETUP_ALPN, SetupConfig, SetupOutcome};
pub use ticket::{LINK_SCHEME, Purpose, Ticket};
