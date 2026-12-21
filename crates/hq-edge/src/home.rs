//! A device telling the edge which relay it is reachable through (`hq/edge-home/1`, the wire is
//! in `hq_lease::home`). The edge dials a device through the relay on its list line, so a device
//! whose home relay moved (or never was the edge's own) is unreachable until that line is right.
//!
//! The device is whoever the iroh handshake says it is, and only a registered one is served; the
//! bytes it sends name no one. The URL is recorded only when it is one the operator vouches for:
//! the edge's own relay, a relay in `edge.device_relays`, or one of n0's default relays. The edge
//! connects to whatever is recorded, and a name cannot be vetted from the outside, so anything
//! else is refused. A device may ask once per [`GAP`], and the edge reads at most
//! [`MAX_RELAY_URL`] bytes of it.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use anyhow::Result;
use hq_lease::home::{MAX_RELAY_URL, REPLY_RECORDED, REPLY_REFUSED};
use iroh::{EndpointId, RelayUrl, endpoint::Connection};

use crate::registry::{Registry, device_label};

/// The shortest time between two requests from one device, answered or not.
const GAP: Duration = Duration::from_secs(10);
/// How long the whole exchange may take (open, read, record, reply). Under [`GAP`], so one device
/// never has two exchanges at once.
const DEADLINE: Duration = Duration::from_secs(8);

pub(crate) struct Home {
    own: Option<RelayUrl>,
    allowed: Vec<RelayUrl>,
    last: Mutex<HashMap<EndpointId, Instant>>,
}

impl Home {
    /// `own` is the relay the edge dials through itself; `device_relays` is `edge.device_relays`.
    pub(crate) fn new(own: Option<RelayUrl>, device_relays: &[String]) -> Result<Self> {
        let mut allowed: Vec<RelayUrl> = iroh::defaults::prod::default_relay_map().urls();
        for url in device_relays {
            allowed.push(url.parse()?);
        }
        allowed.extend(own.clone());
        Ok(Self {
            own,
            allowed,
            last: Mutex::new(HashMap::new()),
        })
    }

    /// Whether `id` may ask now, and notes that it did. Only registered devices get a slot, so the
    /// table is as large as the list.
    /// Admits `id` to ask: registered, and not inside its gap. Taken before anything is read, so
    /// a device cannot hold more than one exchange: the whole of one ends inside [`GAP`].
    pub(crate) fn admit(&self, registry: &dyn Registry, id: &EndpointId) -> bool {
        registry.is_registered(id) && self.may_ask(id)
    }

    fn may_ask(&self, id: &EndpointId) -> bool {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        match last.get(id) {
            Some(at) if now.duration_since(*at) < GAP => false,
            _ => {
                last.insert(*id, now);
                true
            }
        }
    }

    /// Records the relay `body` names for `id`, if all of it is allowed. True when the device's
    /// line now holds that relay (it may already have). The caller has admitted `id`. Blocking
    /// (it takes the list's lock and writes it): call it from `spawn_blocking`.
    pub(crate) fn record(&self, registry: &dyn Registry, id: &EndpointId, body: &[u8]) -> bool {
        if !registry.is_registered(id) {
            return false;
        }
        let Some(url) = std::str::from_utf8(body)
            .ok()
            .and_then(|s| s.parse::<RelayUrl>().ok())
            .filter(|u| self.allowed.contains(u))
        else {
            return false;
        };
        // The edge's own relay is what a line with no relay means.
        let line = (self.own.as_ref() != Some(&url)).then_some(url);
        let current = registry
            .lookup(&device_label(id))
            .filter(|d| d.id == *id)
            .map(|d| d.relay);
        if current.as_ref() == Some(&line) {
            return true;
        }
        registry.set_relay(id, line.as_ref())
    }
}

/// Serves one connection that arrived on the home ALPN. The caller has checked the ALPN and that
/// the device is registered.
pub(crate) async fn serve_connection(
    conn: Connection,
    home: Arc<Home>,
    registry: Arc<dyn Registry>,
) {
    let id = conn.remote_id();
    // Rate and one-in-flight come before a byte is read.
    if !home.admit(&*registry, &id) {
        conn.close(429u32.into(), b"too soon");
        return;
    }
    let exchange = async {
        let (mut send, mut recv) = conn.accept_bi().await.ok()?;
        // One byte over the cap tells "too long" from "exactly the cap" without reading more.
        let body = recv.read_to_end(MAX_RELAY_URL + 1).await.ok()?;
        let ok = body.len() <= MAX_RELAY_URL && {
            let (home, registry) = (home.clone(), registry.clone());
            tokio::task::spawn_blocking(move || home.record(&*registry, &id, &body))
                .await
                .unwrap_or(false)
        };
        let reply = if ok { REPLY_RECORDED } else { REPLY_REFUSED };
        send.write_all(&[reply]).await.ok()?;
        send.finish().ok()?;
        let _ = send.stopped().await;
        Some(())
    };
    match tokio::time::timeout(DEADLINE, exchange).await {
        Ok(Some(())) => conn.close(0u32.into(), b"done"),
        _ => conn.close(400u32.into(), b"bad request"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{Registered, allow_device};
    use iroh::SecretKey;

    const OWN: &str = "https://relay.edge.example.com";
    const LISTED: &str = "https://relay.home.example.net";

    struct Fixture {
        _dir: tempfile::TempDir,
        path: std::path::PathBuf,
        home: Home,
        id: EndpointId,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(
            dir.path(),
            std::os::unix::fs::PermissionsExt::from_mode(0o700),
        )
        .unwrap();
        let path = dir.path().join("devices");
        let id = SecretKey::generate().public();
        allow_device(&path, Registered { id, relay: None }).unwrap();
        let home = Home::new(Some(OWN.parse().unwrap()), &[LISTED.to_owned()]).unwrap();
        Fixture {
            _dir: dir,
            path,
            home,
            id,
        }
    }

    /// The list as the edge reads it now: a long-running one rereads at most once a second.
    fn list(f: &Fixture) -> crate::AllowlistFile {
        crate::AllowlistFile::open(&f.path).unwrap()
    }

    fn line(f: &Fixture) -> String {
        std::fs::read_to_string(&f.path).unwrap()
    }

    #[test]
    fn a_listed_or_default_relay_is_recorded_and_the_edges_own_clears_the_line() {
        let f = fixture();
        assert!(f.home.admit(&list(&f), &f.id));
        assert!(f.home.record(&list(&f), &f.id, LISTED.as_bytes()));
        assert!(line(&f).contains("relay.home.example.net"));
        // A second ask inside the gap is not admitted.
        assert!(!f.home.admit(&list(&f), &f.id));
        assert!(f.home.record(&list(&f), &f.id, OWN.as_bytes()));
        assert!(!line(&f).contains("relay."));
        f.home.last.lock().unwrap().clear();
        assert!(
            f.home
                .record(&list(&f), &f.id, b"https://use1-1.relay.n0.iroh.link.")
        );
        assert!(line(&f).contains("use1-1.relay.n0.iroh.link"));
    }

    #[test]
    fn anything_else_is_refused_and_the_line_stays() {
        let f = fixture();
        let before = line(&f);
        let long = format!("https://{}.example.com", "a".repeat(300));
        for body in [
            &b"https://elsewhere.example.org"[..],
            b"not a url",
            b"",
            b"\xff\xfe",
            long.as_bytes(),
        ] {
            f.home.last.lock().unwrap().clear();
            assert!(!f.home.record(&list(&f), &f.id, body));
        }
        assert_eq!(line(&f), before);
    }

    #[test]
    fn a_device_that_is_not_on_the_list_is_refused() {
        let f = fixture();
        let stranger = SecretKey::generate().public();
        assert!(!f.home.admit(&list(&f), &stranger));
        assert!(!f.home.record(&list(&f), &stranger, LISTED.as_bytes()));
        assert!(!line(&f).contains(&stranger.to_string()));
        assert!(f.home.last.lock().unwrap().is_empty());
    }
}
