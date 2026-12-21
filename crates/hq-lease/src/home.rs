//! The home-relay note: how a paired device tells its edge which relay it is reachable through.
//!
//! It lives here because both ends need it and this crate is the one small dependency they share
//! (the phone build links the device side but never `hq-edge`). The device opens one stream on
//! [`HOME_ALPN`] to the edge it registered with, writes the relay URL as plain UTF-8, finishes the
//! stream and reads one reply byte. The edge learns who is asking from the iroh handshake, never
//! from these bytes, and decides for itself which URLs it will record.

/// The protocol name. An edge that does not know it fails the handshake, which a device treats
/// as "try again later"; a device that never sends it changes nothing for the edge.
pub const HOME_ALPN: &[u8] = b"hq/edge-home/1";

/// The longest relay URL the edge reads. Anything longer is refused without reading the rest.
pub const MAX_RELAY_URL: usize = 256;

/// The reply byte when the edge recorded the relay, or already had it.
pub const REPLY_RECORDED: u8 = 1;
/// The reply byte when the edge did not record it (not allowed, too soon, unreadable, unknown).
pub const REPLY_REFUSED: u8 = 0;

/// The request body for `relay`, or `None` when it is empty or too long to be sent.
pub fn encode(relay: &str) -> Option<&[u8]> {
    (!relay.is_empty() && relay.len() <= MAX_RELAY_URL).then_some(relay.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relay_url_is_sent_only_when_it_fits() {
        assert!(encode("https://relay.example.com/").is_some());
        assert!(encode("").is_none());
        assert!(encode(&"a".repeat(MAX_RELAY_URL + 1)).is_none());
        assert!(encode(&"a".repeat(MAX_RELAY_URL)).is_some());
    }
}
