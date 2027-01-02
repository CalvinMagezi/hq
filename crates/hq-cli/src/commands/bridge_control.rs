//! The control channel of `hq bridge run`: one JSON object per line in, one per line out.
//!
//! The phone app starts `hq bridge run` as a child process and talks to it over its standard input
//! and output. There is no socket and no port, so nothing but the parent can reach it, and the
//! process ends when the parent goes away (end of input). The protocol is documented in
//! `docs/HQ_MOBILE.md`. The loop here takes any reader and writer, so a host that wants it
//! in-process later (the edge stream, workstream W1) can serve it over a channel instead.
//!
//! The six digits of a pairing never leave this process: the person types what the other device
//! shows, the app forwards the typed text, and the comparison happens here. A button that says
//! "yes" cannot be built on this protocol.

#[path = "bridge_copilot.rs"]
mod copilot;
pub use copilot::CopilotSetup;
#[path = "bridge_apps.rs"]
mod apps_pull;
#[path = "bridge_asks.rs"]
mod asks;
#[path = "bridge_connector.rs"]
mod connector;
#[path = "bridge_edge.rs"]
mod edge;
#[path = "bridge_facts.rs"]
mod facts_pull;
#[path = "bridge_follow.rs"]
mod follow;
#[path = "bridge_handover.rs"]
mod handover;
#[path = "bridge_hotspot.rs"]
mod hotspot_pull;
#[path = "bridge_watch.rs"]
mod hubwatch;
#[path = "bridge_moved.rs"]
mod moved;
#[path = "bridge_provision.rs"]
mod provision;
#[path = "bridge_site.rs"]
mod site;
#[path = "bridge_warm.rs"]
mod warm;
pub(crate) use handover::{Hook as HandoverHook, responder as handover_responder};
pub(crate) use moved::{OldHub, take_over};
pub use provision::ProvisionSetup;

use anyhow::{Result, anyhow};
use hq_bridge::{
    Bridge, Connection, EndpointId, JoinResult, Ticket, Tuning, code::printable, echo,
    host::PairRequest, path_kind,
};
use hq_db::bridge as peers;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    sync::{mpsc, watch},
    task::JoinHandle,
    time::{sleep, timeout},
};

/// Bumped when a command or an event changes meaning. The app refuses a newer one it does not know.
pub const PROTOCOL_VERSION: u32 = 1;
const EVENT_QUEUE: usize = 64;
const DIGITS_QUEUE: usize = 4;
const MAX_COMMAND_BYTES: u64 = 64 * 1024;
const SHOWN_CHARS: usize = 120;
const SHOWN_ERROR_CHARS: usize = 200;
const MAX_PINGS: usize = 20;
const DEFAULT_PINGS: usize = 3;
/// One attempt to reach a peer. The transport gives up on its own much later.
const DIAL_ATTEMPT: Duration = Duration::from_secs(5);
/// How long `ping` and `keep` keep trying to reach a peer before they say so.
const DIAL_WINDOW: Duration = Duration::from_secs(60);
/// Between two failed attempts, unless the network changes first.
const REDIAL_PAUSE: Duration = Duration::from_secs(1);
const KEEP_INTERVAL: Duration = Duration::from_secs(1);
/// Longer than any stall seen on a network switch (about 18 s), so a stall shows as one slow call
/// and not as a loss.
const KEEP_ECHO_LIMIT: Duration = Duration::from_secs(40);
const SLOW_ECHO: Duration = Duration::from_millis(1500);
/// How long shutdown waits for the last events to be written.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(3);
/// The most failures in a row that lengthen the pause between `keep` attempts.
const KEEP_MAX_BACKOFF: u32 = 30;
/// How long a fresh probe may take after a network change before the connection is given up.
const PROBE_LIMIT: Duration = Duration::from_millis(1500);

#[derive(Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
enum Command {
    Status,
    Open {
        ttl_secs: Option<u64>,
        /// Add a phone: the one who pairs also gets to show this HQ, on the same typed digits
        /// (`bridge_follow.rs`).
        show: Option<bool>,
    },
    Cancel,
    Digits {
        value: String,
    },
    Join {
        link: String,
    },
    Peers,
    Revoke {
        id: String,
    },
    NetworkChange,
    Ping {
        id: String,
        count: Option<usize>,
    },
    Keep {
        id: String,
    },
    KeepStop,
    /// Receive model access from someone the person trusts (`bridge_provision.rs`).
    ProvisionReceive {
        link: String,
    },
    /// The app sealed the key it was handed.
    ProvisionSaved,
    /// Sign in to a Copilot seat with a short code (`bridge_copilot.rs`). `host` is the
    /// `name.ghe.com` address of an organization on GitHub Enterprise Cloud, or absent.
    CopilotSignin {
        host: Option<String>,
    },
    /// The app sealed the token it was handed.
    CopilotSaved,
    CopilotCancel,
    /// Register this phone with an `hq edge` from the link its `hq edge invite` shows
    /// (`bridge_edge.rs`). The digits come back on the `digits` event.
    EdgeRegister {
        link: String,
        replace: Option<bool>,
        /// Register with a further edge and keep the ones this phone has; answered by
        /// `edge_added`, and takes effect for its relay when the bridge restarts.
        also: Option<bool>,
    },
    EdgeStatus,
    EdgeForget,
    /// Turn the Claude connector on at the registered edge's name (`bridge_edge.rs`). The config
    /// is written by `hq` and takes effect when HQ restarts, which the app does.
    ConnectorEnable {
        agree_to_ca_terms: bool,
    },
    ConnectorDisable,
    /// The connector's state: on or off, its address, the open window, the connected clients.
    ConnectorStatus,
    /// Open the window for one new connection (`bridge_connector.rs`); `minutes` defaults to 10.
    ConnectorArm {
        minutes: Option<i64>,
    },
    ConnectorDisarm,
    ConnectorRevoke {
        id: String,
    },
    /// Turn back on a connection held since HQ was moved or restored.
    ConnectorResume {
        id: String,
    },
    /// Disconnect every client and close the window.
    ConnectorOff,
    /// Serve a name of the owner's own from a port on this device, behind the registered edge
    /// (`bridge_site.rs`). Takes effect when the bridge restarts, which the app does.
    SiteServe {
        domain: String,
        port: u16,
        agree_to_ca_terms: bool,
    },
    SiteStop,
    SiteStatus,
    /// Let a paired phone show this HQ, or stop (`bridge_follow.rs`). Takes effect when HQ restarts.
    FollowAllow {
        id: String,
        allow: bool,
    },
    /// Let a paired device keep a live copy of this HQ, or stop (`bridge_follow.rs`, service
    /// `hub-replica`). Takes effect when the bridge restarts.
    StandbyAllow {
        id: String,
        allow: bool,
    },
    /// Let a paired device ask how this one is (battery, storage, memory, heat, network), or stop
    /// (`bridge_follow.rs`, service `device-facts`). Takes effect when the bridge restarts.
    FactsAllow {
        id: String,
        allow: bool,
    },
    /// Let a paired device ask which apps this phone has (recent or installed, by name), or stop
    /// (`bridge_follow.rs`, service `device-apps`). Its own switch, apart from `FactsAllow`. Takes
    /// effect when the bridge restarts.
    AppsAllow {
        id: String,
        allow: bool,
    },
    /// Let a paired device switch this phone's hotspot and ask how it stands, or stop
    /// (`bridge_follow.rs`, service `hotspot`). Takes effect when the bridge restarts.
    HotspotAllow {
        id: String,
        allow: bool,
    },
    /// Show a paired hub's HQ here: its sign-in and a loopback port to its web app.
    FollowRequest {
        id: String,
        /// Keep asking this many seconds while the hub has not listed this phone yet (it lists a
        /// phone it just paired when HQ restarts). Absent: ask once.
        wait_secs: Option<u64>,
    },
    FollowStop,
    /// Fetches the shown hub's newest backup (the warm copy); the event is `warm_copy`. With
    /// `fresh`, asks the hub to make a newer one first.
    WarmPull {
        #[serde(default)]
        fresh: bool,
    },
    /// Ask a paired phone to let go of HQ (`bridge_handover.rs`); the event is `handover_result`.
    HandoverRequest {
        id: String,
    },
    /// The app's answer to `handover_asked`: HQ is turned down and a last backup is taken, or why not.
    HandoverReady {
        ok: bool,
        #[serde(default)]
        reason: String,
    },
    /// The app turned this phone's HQ down because `peer` holds it now (`bridge_moved.rs`, after the
    /// event `hub_moved`).
    HubYield {
        peer: String,
        term: u64,
    },
    Quit,
}

/// The ticket this process is showing, so a second `open` repeats it and `digits` find their way.
struct TicketSlot {
    /// Tells the ticket's task and a waiting answer to stop; a plain permit would be used up by whichever of them looked first.
    id: u64,
    link: String,
    /// Whether the phone that pairs on this ticket is let show this HQ.
    show: bool,
    ends_at: Instant,
    stop: watch::Sender<bool>,
    digits: mpsc::Sender<String>,
}

#[derive(Default)]
struct Slots {
    ticket: Option<TicketSlot>,
    join: Option<JoinHandle<()>>,
    keep: Option<JoinHandle<()>>,
    provision: Option<JoinHandle<()>>,
    copilot: Option<JoinHandle<()>>,
    edge: Option<JoinHandle<()>>,
    /// The loopback port that reaches a hub's web app while this phone shows its HQ.
    follow: Option<JoinHandle<()>>,
    /// The ask for the hub's sign-in, while it is still being made.
    follow_ask: Option<JoinHandle<()>>,
    /// The port and web sign-in of the hub being shown, in memory only, for the warm copy.
    grant: Option<(u16, String)>,
    /// How that port reaches the hub, told to the app by the hub watch.
    link: Option<hq_bridge::LinkProbe>,
    /// The task that asks the shown hub how it is (`bridge_watch.rs`).
    watch: Option<JoinHandle<()>>,
    /// The pull of the warm copy, while one runs (`bridge_warm.rs`).
    warm: Option<JoinHandle<()>>,
    /// Keeps the live copy of the hub being shown current (`bridge_standby.rs`).
    standby: Option<JoinHandle<()>>,
    /// The answer a follower's ask is waiting for (`bridge_handover.rs`).
    handover: Option<tokio::sync::oneshot::Sender<hq_bridge::handover::Reply>>,
    /// Pings run on their own until they answer or give up; shutdown ends the ones still going.
    pings: tokio::task::JoinSet<()>,
}

pub struct Control {
    bridge: Bridge,
    events: mpsc::Sender<Value>,
    relay: String,
    name: String,
    slots: Mutex<Slots>,
    next_ticket: AtomicU64,
    /// Counts network changes. A dial that is waiting between attempts hears it and tries at once.
    network: watch::Sender<u64>,
    provision: ProvisionSetup,
    /// The giver's model, until the app says the key it was handed is sealed.
    pending: Mutex<Option<provision::Pending>>,
    /// The Copilot model and address, until the app says the token it was handed is sealed.
    copilot_pending: Mutex<Option<copilot::Pending>>,
}

/// Runs until `quit` or the end of `input`. Every event goes to `output`, one line each; nothing
/// else is ever written there.
pub async fn serve<R, W>(
    bridge: Bridge,
    relay: String,
    name: String,
    input: R,
    output: W,
) -> Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    serve_with(
        bridge,
        relay,
        name,
        ProvisionSetup::from_env(),
        input,
        output,
    )
    .await
}

/// [`serve`] with the setup for receiving model access spelled out (tests listen on loopback and
/// test keys without a network).
pub async fn serve_with<R, W>(
    bridge: Bridge,
    relay: String,
    name: String,
    provision: ProvisionSetup,
    mut input: R,
    output: W,
) -> Result<()>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let (events, queue) = mpsc::channel(EVENT_QUEUE);
    let writer = tokio::spawn(write_events(output, queue));
    let (network, _) = watch::channel(0);
    // A revoke the peer told us of refreshes the app's list as a local one does. The callback runs
    // before the bridge's own revoke, so it writes the revoke first: the list the app asks for next
    // must not still show the peer. The bridge's revoke after it closes connections and sweeps.
    let cleanup = bridge.on_revoked();
    // Weak: tasks that outlive the loop hold the callback, and must not keep the event queue open.
    let (learned, db) = (events.downgrade(), bridge.db().clone());
    bridge.set_on_revoked(Arc::new(move |peer: &str| {
        if let Some(cleanup) = &cleanup {
            cleanup(peer);
        }
        let changed = peers::revoke(&db, peer).unwrap_or(false);
        if let Some(events) = learned.upgrade() {
            let _ = events.try_send(json!({"event": "revoked", "id": peer, "changed": changed}));
        }
    }));
    let control = Arc::new(Control {
        bridge,
        events,
        relay,
        name,
        slots: Mutex::new(Slots::default()),
        next_ticket: AtomicU64::new(0),
        network,
        provision,
        pending: Mutex::new(None),
        copilot_pending: Mutex::new(None),
    });
    handover::register(&control);
    let facts_task = tokio::spawn(facts_pull::run(Arc::downgrade(&control)));
    let apps_task = tokio::spawn(apps_pull::run(Arc::downgrade(&control)));
    let hotspot_task = tokio::spawn(hotspot_pull::run(Arc::downgrade(&control)));
    let moved_task = tokio::spawn(moved::run(Arc::downgrade(&control)));
    control
        .emit(json!({
            "event": "ready", "version": PROTOCOL_VERSION, "id": control.bridge.id().to_string(),
            "name": control.name, "relay": control.relay,
        }))
        .await;
    let mut line = String::new();
    loop {
        line.clear();
        let read = (&mut input)
            .take(MAX_COMMAND_BYTES)
            .read_line(&mut line)
            .await;
        match read {
            Ok(0) => break,
            // Not text: the bytes are gone from the pipe, so say so and carry on.
            Err(e) if e.kind() == std::io::ErrorKind::InvalidData => {
                control.fail("", "that is not a command").await;
                continue;
            }
            Err(_) => break,
            Ok(n) if n as u64 >= MAX_COMMAND_BYTES && !line.ends_with('\n') => {
                control.fail("", "that line is too long").await;
                break;
            }
            Ok(_) => {}
        }
        if line.trim().is_empty() {
            continue;
        }
        if !control.handle(line.trim()).await {
            break;
        }
    }
    handover::unregister(&control);
    facts_task.abort();
    apps_task.abort();
    hotspot_task.abort();
    moved_task.abort();
    control.stop_all();
    control.bridge.endpoint().close().await;
    control.emit(json!({"event": "bye"})).await;
    drop(control);
    // Tasks that still hold the event queue (a ticket closing) get a moment, not forever.
    let _ = timeout(SHUTDOWN_GRACE, writer).await;
    Ok(())
}

async fn write_events<W: AsyncWrite + Unpin>(mut output: W, mut queue: mpsc::Receiver<Value>) {
    while let Some(event) = queue.recv().await {
        let mut line = event.to_string();
        line.push('\n');
        if output.write_all(line.as_bytes()).await.is_err() || output.flush().await.is_err() {
            return;
        }
    }
}

impl Control {
    async fn emit(&self, event: Value) {
        let _ = self.events.send(event).await;
    }

    fn emit_now(&self, event: Value) {
        let _ = self.events.try_send(event);
    }

    async fn fail(&self, cmd: &str, why: impl std::fmt::Display) {
        self.emit(json!({
            "event": "error", "cmd": cmd, "message": printable(&why.to_string(), SHOWN_ERROR_CHARS),
        }))
        .await;
    }

    /// Returns false when the loop should end.
    async fn handle(self: &Arc<Self>, line: &str) -> bool {
        // The text of a bad line is not echoed: it may be a link, and a link holds the code.
        let Ok(command) = serde_json::from_str::<Command>(line) else {
            self.fail("", "that is not a command").await;
            return true;
        };
        match command {
            Command::Status => self.status().await,
            Command::Open { ttl_secs, show } => self.open(ttl_secs, show.unwrap_or(false)).await,
            Command::Cancel => self.cancel(),
            Command::Digits { value } => self.digits(value).await,
            Command::Join { link } => self.join(link),
            Command::Peers => self.peers().await,
            Command::Revoke { id } => self.revoke(&id).await,
            Command::NetworkChange => self.network_change().await,
            Command::Ping { id, count } => self.ping(id, count),
            Command::Keep { id } => self.keep(id),
            Command::KeepStop => self.keep_stop(),
            Command::ProvisionReceive { link } => self.provision_receive(link),
            Command::ProvisionSaved => self.provision_saved().await,
            Command::CopilotSignin { host } => self.copilot_signin(host),
            Command::CopilotSaved => self.copilot_saved().await,
            Command::CopilotCancel => self.copilot_cancel(),
            Command::EdgeRegister {
                link,
                replace,
                also,
            } => self.edge_register(link, replace.unwrap_or(false), also.unwrap_or(false)),
            Command::EdgeStatus => self.edge_status().await,
            Command::EdgeForget => self.edge_forget().await,
            Command::ConnectorEnable { agree_to_ca_terms } => {
                self.connector_enable(agree_to_ca_terms).await
            }
            Command::ConnectorDisable => self.connector_disable().await,
            Command::ConnectorStatus => self.connector_status().await,
            Command::ConnectorArm { minutes } => self.connector_arm(minutes).await,
            Command::ConnectorDisarm => self.connector_disarm().await,
            Command::ConnectorRevoke { id } => self.connector_revoke(id).await,
            Command::ConnectorResume { id } => self.connector_resume(id).await,
            Command::ConnectorOff => self.connector_off().await,
            Command::SiteServe {
                domain,
                port,
                agree_to_ca_terms,
            } => self.site_serve(&domain, port, agree_to_ca_terms).await,
            Command::SiteStop => self.site_stop().await,
            Command::SiteStatus => self.site_event(false).await,
            Command::FollowAllow { id, allow } => self.follow_allow(id, allow).await,
            Command::StandbyAllow { id, allow } => self.standby_allow(id, allow).await,
            Command::FactsAllow { id, allow } => self.facts_allow(id, allow).await,
            Command::AppsAllow { id, allow } => self.apps_allow(id, allow).await,
            Command::HotspotAllow { id, allow } => self.hotspot_allow(id, allow).await,
            Command::FollowRequest { id, wait_secs } => self.follow_request(id, wait_secs),
            Command::FollowStop => self.follow_stop().await,
            Command::WarmPull { fresh } => self.warm_pull(fresh).await,
            Command::HandoverRequest { id } => self.handover_request(id).await,
            Command::HandoverReady { ok, reason } => self.handover_ready(ok, reason).await,
            Command::HubYield { peer, term } => self.hub_yield(peer, term).await,
            Command::Quit => return false,
        }
        true
    }

    fn stop_all(&self) {
        let mut slots = self.slots.lock().unwrap();
        if let Some(ticket) = slots.ticket.take() {
            let _ = ticket.stop.send(true);
        }
        let tasks = [
            slots.join.take(),
            slots.keep.take(),
            slots.provision.take(),
            slots.copilot.take(),
            slots.edge.take(),
            slots.follow.take(),
            slots.watch.take(),
            slots.follow_ask.take(),
            slots.warm.take(),
        ];
        slots.grant = None;
        slots.link = None;
        for task in tasks.into_iter().flatten() {
            task.abort();
        }
        slots.pings.abort_all();
    }

    async fn status(&self) {
        let ticket_open = self.slots.lock().unwrap().ticket.is_some();
        let db = self.bridge.db().clone();
        let count = tokio::task::spawn_blocking(move || peers::list(&db, false).map(|p| p.len()))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(0);
        self.emit(json!({
            "event": "status", "id": self.bridge.id().to_string(), "name": self.name,
            "relay": self.relay, "ticket_open": ticket_open, "peers": count,
        }))
        .await;
    }

    // ---- showing a ticket

    async fn open(self: &Arc<Self>, ttl_secs: Option<u64>, show: bool) {
        if let Some(repeat) = self.open_ticket_event() {
            self.emit(repeat).await;
            return;
        }
        let mut tuning = Tuning::default();
        if let Some(secs) = ttl_secs {
            tuning.ttl = Duration::from_secs(secs).clamp(MIN_TTL, MAX_TTL);
        }
        let ttl = tuning.ttl;
        let mut open = match self.bridge.open_ticket(tuning).await {
            Ok(open) => open,
            Err(e) => return self.fail("open", format!("{e:#}")).await,
        };
        open.ticket.show = show;
        let link = open.ticket.link();
        let (digits, digits_in) = mpsc::channel(DIGITS_QUEUE);
        let (stop, stop_in) = watch::channel(false);
        let id = self.next_ticket.fetch_add(1, Ordering::SeqCst);
        self.slots.lock().unwrap().ticket = Some(TicketSlot {
            id,
            link: link.clone(),
            show,
            ends_at: Instant::now() + ttl,
            stop,
            digits,
        });
        self.emit(json!({
            "event": "ticket", "link": link, "expires_in_secs": ttl.as_secs(), "show": show,
        }))
        .await;
        tokio::spawn(self.clone().run_ticket(id, open, digits_in, stop_in, show));
    }

    fn open_ticket_event(&self) -> Option<Value> {
        let slots = self.slots.lock().unwrap();
        let ticket = slots.ticket.as_ref()?;
        let left = ticket.ends_at.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        Some(json!({
            "event": "ticket", "link": ticket.link, "expires_in_secs": left.as_secs(),
            "show": ticket.show,
        }))
    }

    /// Ends the ticket and a pairing in progress. The ticket leaves the slot at once, so an `open` that
    /// follows makes a new one instead of being handed the dead link.
    fn cancel(&self) {
        let mut slots = self.slots.lock().unwrap();
        if let Some(ticket) = slots.ticket.take() {
            let _ = ticket.stop.send(true);
        }
        for task in [
            slots.join.take(),
            slots.provision.take(),
            slots.copilot.take(),
            slots.edge.take(),
        ]
        .into_iter()
        .flatten()
        {
            task.abort();
        }
        *self.pending.lock().unwrap() = None;
        *self.copilot_pending.lock().unwrap() = None;
    }

    /// Owns the ticket until it ends. A device that passed the code waits here for the digits.
    async fn run_ticket(
        self: Arc<Self>,
        id: u64,
        mut open: hq_bridge::OpenTicket,
        mut digits: mpsc::Receiver<String>,
        mut stop: watch::Receiver<bool>,
        show: bool,
    ) {
        // A device whose digits were accepted: whether it is on the list is looked at once the exchange
        // has ended (the host records it before it finishes), not by asking while it is being written.
        let mut accepted: Option<String> = None;
        loop {
            let request = tokio::select! {
                request = open.requests.recv() => request,
                _ = stop.wait_for(|stopped| *stopped) => None,
            };
            let Some(request) = request else { break };
            while digits.try_recv().is_ok() {}
            if let Some(joiner) = self.answer(request, &mut digits, &mut stop).await {
                accepted = Some(joiner);
            }
            if *stop.borrow() {
                break;
            }
        }
        // A request that arrived as the ticket stopped is dropped here, which declines it at once; left in
        // the queue it would hold the exchange (and this task) for the person's whole two minutes.
        open.requests.close();
        while open.requests.try_recv().is_ok() {}
        // Out of the slot before the slow close, so a new `open` is not given this ticket's dead link.
        {
            let mut slots = self.slots.lock().unwrap();
            if slots.ticket.as_ref().is_some_and(|t| t.id == id) {
                slots.ticket = None;
            }
        }
        // Closing waits for the exchange to end, so the device is on the list by now if it is going to be.
        open.cancel().await;
        let mut paired = false;
        // One confirm adds a phone: the digits that paired it also let it show this HQ. `None` when
        // the ticket did not ask for that, or nothing paired.
        let mut shown: Option<Result<bool>> = None;
        let mut joined_id = String::new();
        if let Some(joiner) = accepted {
            paired = self.on_list(&joiner).await;
            let result = if paired { "paired" } else { "too_late" };
            if paired && show {
                shown = Some(self.let_it_show(&joiner));
            }
            let mut decision = json!({"event": "decision", "joiner": joiner, "result": result});
            if let Some(done) = &shown {
                decision["show"] = json!(done.is_ok());
            }
            self.emit(decision).await;
            joined_id = joiner;
        }
        let mut closed = json!({"event": "ticket_closed", "paired": paired});
        match &shown {
            Some(Ok(_)) => closed["show"] = json!(true),
            Some(Err(e)) => {
                closed["show"] = json!(false);
                closed["show_why"] = json!(printable(&format!("{e:#}"), SHOWN_ERROR_CHARS));
            }
            None => {}
        }
        self.emit(closed).await;
        // HQ reads `bridge.followers` only when it starts, so the app starts it again, after the
        // pairing's own events. A phone that was already listed needs no restart.
        if let Some(Ok(true)) = shown {
            self.emit(json!({
                "event": "follow_allowed", "id": joined_id, "allow": true, "restart": true,
            }))
            .await;
        }
    }

    /// Waits for the person to type the digits, then pairs only if they match. Returns whether it paired.
    async fn answer(
        &self,
        request: PairRequest,
        digits: &mut mpsc::Receiver<String>,
        stop: &mut watch::Receiver<bool>,
    ) -> Option<String> {
        let joiner = request.joiner.to_string();
        self.emit(json!({
            "event": "request", "joiner": joiner, "name": printable(&request.name, SHOWN_CHARS),
            "window_secs": hq_bridge::host::DECISION_TIMEOUT.as_secs(),
        }))
        .await;
        let PairRequest {
            sas, mut decide, ..
        } = request;
        let typed = tokio::select! {
            typed = digits.recv() => typed,
            _ = decide.closed() => None,
            _ = stop.wait_for(|stopped| *stopped) => None,
        };
        let accept = typed.as_deref().map(str::trim) == Some(sas.as_str());
        let result = match typed {
            None => "too_late",
            Some(_) => match decide.send(accept) {
                // Delivered. Whether it was recorded is for the end of the ticket to say.
                Ok(()) if accept => return Some(joiner),
                Ok(()) => "declined",
                Err(_) => "too_late",
            },
        };
        self.emit(json!({"event": "decision", "joiner": joiner, "result": result}))
            .await;
        None
    }

    /// Whether the device is on the paired list: the answer reaching it is not the same thing, since it
    /// can leave in the instant the host records it.
    async fn on_list(&self, joiner: &str) -> bool {
        let db = self.bridge.db().clone();
        let key = joiner.to_string();
        tokio::task::spawn_blocking(move || peers::is_paired(&db, &key))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or(false)
    }

    async fn digits(&self, value: String) {
        let sender = self
            .slots
            .lock()
            .unwrap()
            .ticket
            .as_ref()
            .map(|t| t.digits.clone());
        match sender {
            Some(sender) if sender.try_send(value).is_ok() => {}
            _ => self.fail("digits", "no device is waiting for digits").await,
        }
    }

    // ---- scanning a ticket

    fn join(self: &Arc<Self>, link: String) {
        let mut slots = self.slots.lock().unwrap();
        if slots.join.as_ref().is_some_and(|t| !t.is_finished()) {
            drop(slots);
            return self.emit_now(json!({
                "event": "error", "cmd": "join", "message": "a pairing is already in progress",
            }));
        }
        slots.join = Some(tokio::spawn(self.clone().run_join(link)));
    }

    async fn run_join(self: Arc<Self>, link: String) {
        let ticket = match Ticket::parse(&link) {
            Ok(ticket) => ticket,
            Err(e) => return self.join_failed(format!("{e:#}")).await,
        };
        let result = self
            .bridge
            .join(&ticket, &Tuning::default(), |sas| {
                // Queued with a wait, not dropped when the queue is full: without them the person has
                // nothing to type and the pairing times out.
                let events = self.events.clone();
                let digits = json!({"event": "digits", "value": sas, "show": ticket.show});
                tokio::spawn(async move {
                    let _ = events.send(digits).await;
                });
            })
            .await;
        match result {
            Ok(JoinResult::Paired(joined)) => {
                self.emit(json!({
                    "event": "joined", "id": joined.card.id,
                    "name": printable(&joined.card.name, SHOWN_CHARS), "show": ticket.show,
                }))
                .await
            }
            Ok(JoinResult::Refused(why)) => self.join_failed(why).await,
            Ok(JoinResult::Declined { .. }) => {
                self.join_failed("the other device did not accept the digits".into())
                    .await
            }
            Err(e) => self.join_failed(format!("{e:#}")).await,
        }
    }

    async fn join_failed(&self, why: String) {
        self.emit(json!({
            "event": "join_failed", "why": printable(&why, SHOWN_ERROR_CHARS),
        }))
        .await;
    }

    // ---- the paired list

    async fn peers(&self) {
        let db = self.bridge.db().clone();
        let rows = tokio::task::spawn_blocking(move || peers::list(&db, false)).await;
        // Read each time: the app's switch for it must show what the file says.
        let standbys = hq_core::config::HqConfig::load_from_path(&self.provision.config)
            .unwrap_or_default()
            .bridge
            .standbys;
        let keeps_copy = |id: &str| standbys.iter().any(|s| s.trim().eq_ignore_ascii_case(id));
        match rows {
            Ok(Ok(rows)) => {
                let list: Vec<Value> = rows
                    .iter()
                    .map(|p| {
                        json!({
                            "id": p.id, "name": printable(&p.label, SHOWN_CHARS),
                            "paired_at": p.paired_at, "last_seen_at": p.last_seen_at,
                            "revoked_at": p.revoked_at, "quantum_safe": p.quantum_safe,
                            "keeps_copy": keeps_copy(&p.id),
                        })
                    })
                    .collect();
                self.emit(json!({"event": "peers", "peers": list})).await;
            }
            Ok(Err(e)) => self.fail("peers", format!("{e:#}")).await,
            Err(e) => self.fail("peers", e).await,
        }
    }

    async fn revoke(&self, id: &str) {
        let Ok(peer) = id.parse::<EndpointId>() else {
            return self.fail("revoke", "that is not a device id").await;
        };
        // The bridge closes the peer's open connections as well as writing the revoke.
        match self.bridge.revoke(&peer).await {
            Ok(changed) => {
                self.emit(json!({"event": "revoked", "id": peer.to_string(), "changed": changed}))
                    .await
            }
            Err(e) => self.fail("revoke", format!("{e:#}")).await,
        }
    }

    // ---- the network

    /// Android does not tell native code when the network changes, so the app does. iroh re-probes
    /// its paths and its relay, and a dial that is waiting between attempts tries again at once.
    async fn network_change(&self) {
        self.bridge.endpoint().network_change().await;
        self.network.send_modify(|count| *count += 1);
    }

    /// Connects to a paired peer, trying again until `window` ends. A peer that is not paired is
    /// refused at once: retrying cannot change that.
    async fn dial(&self, peer: &str, window: Duration) -> Result<Connection> {
        let _: EndpointId = peer
            .parse()
            .map_err(|_| anyhow!("that is not a device id"))?;
        if !self.on_list(peer).await {
            return Err(anyhow!("that device is not paired"));
        }
        let end = Instant::now() + window;
        let mut changes = self.network.subscribe();
        loop {
            let attempt = DIAL_ATTEMPT.min(end.saturating_duration_since(Instant::now()));
            let res = timeout(attempt, self.bridge.connect(peer)).await;
            if let Ok(Ok(conn)) = res {
                return Ok(conn);
            }
            if let Ok(Err(e)) = res {
                let revoked = hq_bridge::peer_revoked_us(hq_bridge::error_close_reason(&e));
                if revoked || !self.on_list(peer).await {
                    return Err(e);
                }
            }
            if Instant::now() >= end {
                return Err(anyhow!("could not reach that device"));
            }
            tokio::select! {
                _ = sleep(REDIAL_PAUSE) => {}
                _ = changes.changed() => {}
            }
        }
    }

    fn ping(self: &Arc<Self>, id: String, count: Option<usize>) {
        let count = count.unwrap_or(DEFAULT_PINGS).clamp(1, MAX_PINGS);
        let this = self.clone();
        let mut slots = self.slots.lock().unwrap();
        while slots.pings.try_join_next().is_some() {}
        slots.pings.spawn(async move {
            let started = Instant::now();
            let conn = match this.dial(&id, DIAL_WINDOW).await {
                Ok(conn) => conn,
                Err(e) => {
                    return this
                        .emit(json!({"event": "ping", "id": id, "error": format!("{e:#}")}))
                        .await;
                }
            };
            let connect_ms = started.elapsed().as_millis() as u64;
            let mut times = Vec::new();
            for _ in 0..count {
                let t = Instant::now();
                match timeout(KEEP_ECHO_LIMIT, echo(&conn, b"ping")).await {
                    Ok(Ok(())) => times.push(t.elapsed()),
                    // A peer that revoked us is heard by the bridge, which says `revoked`.
                    _ => break,
                }
            }
            times.sort();
            let median = times.get(times.len() / 2).map(|d| d.as_millis() as u64);
            this.emit(json!({
                "event": "ping", "id": id, "connect_ms": connect_ms, "median_ms": median,
                "path": path_kind(&conn), "error": median.is_none().then_some("no reply"),
            }))
            .await;
        });
    }

    /// Holds one connection to a peer and echoes on it once a second. For diagnosis: it prints a
    /// line per echo to standard error and reports a slow one or a loss as an event.
    fn keep(self: &Arc<Self>, id: String) {
        let mut slots = self.slots.lock().unwrap();
        if let Some(task) = slots.keep.take() {
            task.abort();
        }
        slots.keep = Some(tokio::spawn(self.clone().run_keep(id)));
    }

    fn keep_stop(&self) {
        if let Some(task) = self.slots.lock().unwrap().keep.take() {
            task.abort();
        }
    }

    async fn run_keep(self: Arc<Self>, id: String) {
        let begun = Instant::now();
        let mut changes = self.network.subscribe();
        let mut conn: Option<Connection> = None;
        let mut last_ok = Instant::now();
        let mut failures: u32 = 0;
        loop {
            let c = match conn.take() {
                Some(c) => c,
                None => match self.dial(&id, DIAL_WINDOW).await {
                    Ok(c) => {
                        keep_trace(begun, &format!("connected path={}", path_kind(&c)));
                        c
                    }
                    Err(e) => {
                        return self
                            .emit(json!({"event": "keep", "id": id, "state": "down", "error": format!("{e:#}")}))
                            .await;
                    }
                },
            };
            let t = Instant::now();
            match echo_unless_stale(&c, &mut changes).await {
                Some(rtt) => {
                    keep_trace(
                        begun,
                        &format!("rtt={}ms path={}", rtt.as_millis(), path_kind(&c)),
                    );
                    // Back up means an echo came back, not just a handshake (a device that revoked us completes one).
                    if rtt >= SLOW_ECHO || failures > 0 {
                        self.emit(json!({
                            "event": "keep", "id": id, "state": "up", "rtt_ms": rtt.as_millis() as u64,
                            "down_ms": t.duration_since(last_ok).as_millis() as u64, "path": path_kind(&c),
                        }))
                        .await;
                    }
                    last_ok = Instant::now();
                    failures = 0;
                    conn = Some(c);
                }
                None => {
                    failures = failures.saturating_add(1);
                    keep_trace(begun, "lost");
                    self.emit(json!({
                        "event": "keep", "id": id, "state": "down",
                        "down_ms": last_ok.elapsed().as_millis() as u64,
                    }))
                    .await;
                }
            }
            // A device that revoked us still lets the handshake through and then closes the stream:
            // each failure in a row waits a little longer, so that does not become a loop.
            tokio::select! {
                _ = sleep(KEEP_INTERVAL.saturating_mul(failures.clamp(1, KEEP_MAX_BACKOFF))) => {}
                _ = changes.changed() => {}
            }
        }
    }
}

/// One echo on `conn`. When the network changes while it waits, a fresh probe says whether the
/// connection is still good: the old path of a connection may be dead for many seconds before
/// the transport gives up on it, but a new connection is made in about a second. A probe that
/// is not answered closes the connection and returns `None`, so the caller dials again.
async fn echo_unless_stale(
    conn: &Connection,
    changes: &mut watch::Receiver<u64>,
) -> Option<Duration> {
    let began = Instant::now();
    let call = timeout(KEEP_ECHO_LIMIT, echo(conn, b"keep"));
    tokio::pin!(call);
    loop {
        tokio::select! {
            done = &mut call => return matches!(done, Ok(Ok(()))).then(|| began.elapsed()),
            Ok(()) = changes.changed() => {
                let probe = timeout(PROBE_LIMIT, echo(conn, b"probe")).await;
                if !matches!(probe, Ok(Ok(()))) {
                    conn.close(0u32.into(), b"network changed");
                    return None;
                }
            }
        }
    }
}

/// One line of the `keep` trace on standard error: the wall clock in milliseconds (so it lines up
/// with a network switch made from outside), then the time since `keep` began.
fn keep_trace(begun: Instant, what: &str) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis());
    // `eprintln!` panics when the write fails (a full disk), and a panic aborts the process.
    use std::io::Write;
    let _ = writeln!(
        std::io::stderr(),
        "keep ts={now} t={:.1}s {what}",
        begun.elapsed().as_secs_f32()
    );
}

const MIN_TTL: Duration = Duration::from_secs(10);
const MAX_TTL: Duration = Duration::from_secs(3_600);

#[cfg(test)]
mod tests {
    use super::*;
    use hq_bridge::{RelayMode, echo_handler};
    use hq_db::Database;
    use tokio::io::{BufReader, DuplexStream, Lines};

    const LOOPBACK: &str = "127.0.0.1:0";
    const GIVE_UP: Duration = Duration::from_secs(20);

    /// One machine running the control loop, driven through in-memory pipes.
    struct Side {
        commands: DuplexStream,
        events: Lines<BufReader<DuplexStream>>,
        task: JoinHandle<Result<()>>,
        db: Database,
        /// What the hub's listener would answer through, as `hq bridge run` makes it.
        hook: Arc<HandoverHook>,
        _dir: tempfile::TempDir,
    }

    impl Side {
        async fn new(name: &str) -> Self {
            Self::with_handler(name, echo_handler()).await
        }

        async fn with_handler(name: &str, handler: hq_bridge::StreamHandler) -> Self {
            Self::build(name, handler, CopilotSetup::default()).await
        }

        async fn build(
            name: &str,
            handler: hq_bridge::StreamHandler,
            copilot: CopilotSetup,
        ) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let db = Database::open_memory().unwrap();
            let bridge = Bridge::start(
                hq_bridge::BridgeConfig {
                    key: dir.path().join("bridge.key"),
                    bind: vec![LOOPBACK.parse().unwrap()],
                    relay: RelayMode::Disabled,
                    name: name.into(),
                    with_addrs: true,
                    advertise: vec![],
                },
                db.clone(),
                Some(handler),
            )
            .await
            .unwrap();
            let hook = Arc::new(HandoverHook::default());
            bridge.share(hook.clone());
            let (commands, command_in) = tokio::io::duplex(64 * 1024);
            let (event_out, events) = tokio::io::duplex(64 * 1024);
            // Keys are "tested" without a network: one with "refused" in it fails.
            let setup = ProvisionSetup {
                bind: vec![LOOPBACK.parse().unwrap()],
                config: dir.path().join("config.yaml"),
                copilot,
                key_test: Arc::new(|_, key: String| {
                    Box::pin(async move {
                        if key.contains("refused") {
                            Err(format!("401 for {key}"))
                        } else {
                            Ok(())
                        }
                    })
                }),
            };
            let task = tokio::spawn(serve_with(
                bridge,
                "none".into(),
                name.into(),
                setup,
                BufReader::new(command_in),
                event_out,
            ));
            let mut side = Self {
                commands,
                events: BufReader::new(events).lines(),
                task,
                db,
                hook,
                _dir: dir,
            };
            assert_eq!(side.next().await["event"], "ready");
            side
        }

        async fn send(&mut self, command: Value) {
            let mut line = command.to_string();
            line.push('\n');
            self.commands.write_all(line.as_bytes()).await.unwrap();
        }

        async fn next(&mut self) -> Value {
            let line = timeout(GIVE_UP, self.events.next_line())
                .await
                .expect("no event in time")
                .unwrap()
                .expect("the output ended");
            serde_json::from_str(&line).unwrap()
        }

        /// Skips events until one with this name arrives.
        async fn until(&mut self, event: &str) -> Value {
            loop {
                let value = self.next().await;
                if value["event"] == event {
                    return value;
                }
            }
        }

        async fn id(&mut self) -> String {
            self.send(json!({"cmd": "status"})).await;
            self.until("status").await["id"]
                .as_str()
                .unwrap()
                .to_string()
        }
    }

    /// `host` shows a ticket, `phone` joins it. Returns the digits the phone showed.
    async fn start_pairing(host: &mut Side, phone: &mut Side) -> String {
        host.send(json!({"cmd": "open"})).await;
        let link = host.until("ticket").await["link"]
            .as_str()
            .unwrap()
            .to_string();
        phone.send(json!({"cmd": "join", "link": link})).await;
        phone.until("digits").await["value"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// A paired pair of machines: returns the host's id and the phone's.
    async fn pair_up(host: &mut Side, phone: &mut Side) -> (String, String) {
        let digits = start_pairing(host, phone).await;
        host.until("request").await;
        host.send(json!({"cmd": "digits", "value": digits})).await;
        phone.until("joined").await;
        (host.id().await, phone.id().await)
    }

    /// A service that takes a stream and never answers it: a connection whose path has gone quiet.
    fn silent_handler() -> hq_bridge::StreamHandler {
        Arc::new(|stream: hq_bridge::PeerStream| {
            Box::pin(async move {
                let _held = stream;
                sleep(Duration::from_secs(120)).await;
            })
        })
    }

    // ---- receiving model access

    const GIFT_KEY: &str = "sk-or-v1-gift";

    /// A giver's open code, as `hq provision give` shows it, on loopback with no relay.
    async fn gift(
        key: &str,
        model: Option<&str>,
    ) -> (
        hq_bridge::OpenTicket,
        Arc<hq_bridge::provision::ProvisionRegistrar>,
    ) {
        let payload = hq_bridge::provision::ProvisionPayload::new(
            hq_core::setup_provider::SetupProvider::OpenRouter,
            key,
            model.map(Into::into),
        )
        .unwrap();
        let net = hq_bridge::provision::Net {
            bind: vec![LOOPBACK.parse().unwrap()],
            relay: RelayMode::Disabled,
            with_addrs: true,
            tuning: Tuning::default(),
        };
        hq_bridge::provision::open_gift(payload, "Aunt's laptop", net)
            .await
            .unwrap()
    }

    /// The phone scans the giver's code; the giver types `typed`, or the digits the phone showed.
    async fn hand_over(phone: &mut Side, open: &mut hq_bridge::OpenTicket, typed: Option<&str>) {
        let link = open.ticket.link();
        phone
            .send(json!({"cmd": "provision_receive", "link": link}))
            .await;
        let shown = phone.until("provision_digits").await["value"]
            .as_str()
            .unwrap()
            .to_string();
        let request = timeout(GIVE_UP, open.requests.recv())
            .await
            .unwrap()
            .unwrap();
        let typed = typed.unwrap_or(&shown);
        let _ = request.decide.send(typed == request.sas);
    }

    #[tokio::test]
    async fn a_gift_is_tested_handed_to_the_app_and_its_model_kept_once_sealed() {
        let mut phone = Side::new("phone").await;
        let (mut open, registrar) = gift(GIFT_KEY, Some("x/given-model")).await;
        hand_over(&mut phone, &mut open, None).await;
        let checking = phone.until("provision_checking").await;
        assert_eq!(checking["from"], "Aunt's laptop");
        let given = phone.next().await;
        assert_eq!(given["event"], "provision_given");
        assert_eq!(given["key"], GIFT_KEY);
        assert_eq!(given["credential"], "OPENROUTER_API_KEY");
        assert_eq!(given["provider"], "openrouter");
        assert!(registrar.handed_over());
        let config = phone._dir.path().join("config.yaml");
        // Nothing is written until the app says the key is sealed.
        assert!(!config.exists());

        phone.send(json!({"cmd": "provision_saved"})).await;
        let done = phone.until("provision_done").await;
        assert_eq!(done["model"], "x/given-model");
        let text = std::fs::read_to_string(&config).unwrap();
        assert!(text.contains("x/given-model"), "{text}");
        assert!(!text.contains(GIFT_KEY), "the key never goes in the file");

        // A second "saved" has nothing to save.
        phone.send(json!({"cmd": "provision_saved"})).await;
        assert_eq!(phone.until("error").await["cmd"], "provision_saved");
    }

    #[tokio::test]
    async fn a_key_the_provider_refuses_never_reaches_the_app() {
        let mut phone = Side::new("phone").await;
        let key = "sk-or-v1-refused";
        let (mut open, _) = gift(key, None).await;
        hand_over(&mut phone, &mut open, None).await;
        let failed = phone.until("provision_failed").await;
        assert_eq!(failed["reason"], "bad_key");
        assert!(!failed.to_string().contains(key), "{failed}");
        phone.send(json!({"cmd": "provision_saved"})).await;
        assert_eq!(phone.until("error").await["cmd"], "provision_saved");
    }

    #[tokio::test]
    async fn wrong_digits_hand_nothing_over() {
        let mut phone = Side::new("phone").await;
        let (mut open, registrar) = gift(GIFT_KEY, None).await;
        hand_over(&mut phone, &mut open, Some("000000")).await;
        let failed = phone.until("provision_failed").await;
        assert_eq!(failed["reason"], "declined");
        assert!(!registrar.handed_over());
    }

    #[tokio::test]
    async fn a_pairing_code_or_a_keyed_config_is_refused_before_dialing() {
        let mut host = Side::new("host").await;
        let mut phone = Side::new("phone").await;
        host.send(json!({"cmd": "open"})).await;
        let link = host.until("ticket").await["link"].clone();
        phone
            .send(json!({"cmd": "provision_receive", "link": link}))
            .await;
        assert_eq!(phone.until("provision_failed").await["reason"], "bad_link");

        let config = phone._dir.path().join("config.yaml");
        std::fs::write(&config, "anthropic_api_key: sk-ant-mine\n").unwrap();
        let (open, _) = gift(GIFT_KEY, None).await;
        phone
            .send(json!({"cmd": "provision_receive", "link": open.ticket.link()}))
            .await;
        assert_eq!(phone.until("provision_failed").await["reason"], "keyed");
    }

    #[tokio::test]
    async fn an_empty_bridge_reports_no_peers() {
        let mut side = Side::new("desk").await;
        side.send(json!({"cmd": "peers"})).await;
        assert_eq!(side.until("peers").await["peers"], json!([]));
        side.send(json!({"cmd": "status"})).await;
        let status = side.until("status").await;
        assert_eq!(status["peers"], 0);
        assert_eq!(status["ticket_open"], false);
    }

    #[tokio::test]
    async fn a_bad_line_is_an_error_that_does_not_repeat_it() {
        let mut side = Side::new("desk").await;
        let secret = "hqpair://ticket/SECRETCODE";
        side.commands
            .write_all(format!("join {secret}\n").as_bytes())
            .await
            .unwrap();
        let error = side.until("error").await;
        assert!(!error.to_string().contains("SECRETCODE"), "{error}");
        side.send(json!({"cmd": "digits", "value": "123456"})).await;
        assert_eq!(side.until("error").await["cmd"], "digits");
    }

    #[tokio::test]
    async fn opening_twice_shows_the_same_ticket_once() {
        let mut side = Side::new("desk").await;
        side.send(json!({"cmd": "open", "ttl_secs": 60})).await;
        let first = side.until("ticket").await;
        side.send(json!({"cmd": "open"})).await;
        let second = side.until("ticket").await;
        assert_eq!(first["link"], second["link"]);
        side.send(json!({"cmd": "cancel"})).await;
        assert_eq!(side.until("ticket_closed").await["paired"], false);
    }

    #[tokio::test]
    async fn typed_digits_pair_two_machines_through_the_control_channel() {
        let mut host = Side::new("desk").await;
        let mut phone = Side::new("phone").await;
        let digits = start_pairing(&mut host, &mut phone).await;
        assert_eq!(digits.len(), 6);

        let request = host.until("request").await;
        assert_eq!(request["name"], "phone");
        // Nothing the host says holds the digits: the person has to read them off the phone.
        assert!(!request.to_string().contains(&digits));
        host.send(json!({"cmd": "digits", "value": digits})).await;
        assert_eq!(host.until("decision").await["result"], "paired");
        assert_eq!(host.until("ticket_closed").await["paired"], true);

        let joined = phone.until("joined").await;
        assert_eq!(joined["id"], host.id().await);
        host.send(json!({"cmd": "peers"})).await;
        let listed = host.until("peers").await;
        assert_eq!(listed["peers"][0]["name"], "phone");
        assert_eq!(listed["peers"][0]["id"], phone.id().await);
    }

    #[tokio::test]
    async fn wrong_digits_decline_and_pair_nothing() {
        let mut host = Side::new("desk").await;
        let mut phone = Side::new("phone").await;
        let digits = start_pairing(&mut host, &mut phone).await;
        host.until("request").await;
        let wrong = if digits == "000000" {
            "111111"
        } else {
            "000000"
        };
        host.send(json!({"cmd": "digits", "value": wrong})).await;
        assert_eq!(host.until("decision").await["result"], "declined");
        assert_eq!(phone.until("join_failed").await["event"], "join_failed");
        host.send(json!({"cmd": "peers"})).await;
        assert_eq!(host.until("peers").await["peers"], json!([]));
    }

    #[tokio::test]
    async fn a_paired_peer_answers_a_ping_and_loses_access_when_revoked() {
        let mut host = Side::new("desk").await;
        let mut phone = Side::new("phone").await;
        let digits = start_pairing(&mut host, &mut phone).await;
        host.until("request").await;
        host.send(json!({"cmd": "digits", "value": digits})).await;
        phone.until("joined").await;
        let host_id = host.id().await;
        let phone_id = phone.id().await;

        phone
            .send(json!({"cmd": "ping", "id": host_id, "count": 2}))
            .await;
        let ping = phone.until("ping").await;
        assert!(ping["error"].is_null(), "{ping}");
        assert_eq!(ping["path"], "direct");

        host.send(json!({"cmd": "revoke", "id": phone_id})).await;
        assert_eq!(host.until("revoked").await["changed"], true);
        phone.send(json!({"cmd": "ping", "id": host_id})).await;
        // The host's refusal says "revoked": the phone revokes too and tells the app, in either
        // order with the failed ping.
        let (mut learned, mut ping) = (None, None);
        while learned.is_none() || ping.is_none() {
            let event = phone.next().await;
            match event["event"].as_str() {
                Some("revoked") => learned = Some(event),
                Some("ping") => ping = Some(event),
                _ => {}
            }
        }
        let learned = learned.unwrap();
        assert_eq!(
            (&learned["id"], &learned["changed"]),
            (&json!(host_id), &json!(true))
        );
        assert!(ping.unwrap()["error"].is_string());
        assert_eq!(peers::list(&host.db, false).unwrap().len(), 0);
        phone.send(json!({"cmd": "peers"})).await;
        assert_eq!(phone.until("peers").await["peers"], json!([]));
    }

    #[tokio::test]
    async fn a_ping_to_an_unpaired_id_fails_at_once_without_retrying() {
        let mut host = Side::new("desk").await;
        let stranger = host.id().await;
        let started = Instant::now();
        host.send(json!({"cmd": "ping", "id": stranger})).await;
        assert!(host.until("ping").await["error"].is_string());
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[tokio::test]
    async fn a_network_change_is_accepted_and_quit_ends_the_loop() {
        let mut side = Side::new("desk").await;
        side.send(json!({"cmd": "network_change"})).await;
        side.send(json!({"cmd": "status"})).await;
        assert_eq!(side.next().await["event"], "status");
        side.send(json!({"cmd": "quit"})).await;
        assert_eq!(side.until("bye").await["event"], "bye");
        timeout(GIVE_UP, side.task).await.unwrap().unwrap().unwrap();
    }

    #[tokio::test]
    async fn the_end_of_input_ends_the_loop() {
        let side = Side::new("desk").await;
        let Side { commands, task, .. } = side;
        drop(commands);
        timeout(GIVE_UP, task).await.unwrap().unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_network_change_ends_a_stalled_connection_without_waiting_for_the_echo_limit() {
        let mut host = Side::with_handler("desk", silent_handler()).await;
        let mut phone = Side::new("phone").await;
        let (host_id, _) = pair_up(&mut host, &mut phone).await;

        phone.send(json!({"cmd": "keep", "id": host_id})).await;
        sleep(Duration::from_secs(2)).await;
        let changed = Instant::now();
        phone.send(json!({"cmd": "network_change"})).await;
        let down = phone.until("keep").await;
        assert_eq!(down["state"], "down", "{down}");
        // A loss on a connection that was up, not a failure to dial in the first place.
        assert!(down["error"].is_null(), "{down}");
        assert!(down["down_ms"].is_u64(), "{down}");
        // The echo limit is 40 s; a network change cuts a stalled call down to the probe's limit.
        assert!(
            changed.elapsed() < Duration::from_secs(10),
            "{:?}",
            changed.elapsed()
        );
    }

    #[tokio::test]
    async fn a_network_change_leaves_a_healthy_connection_alone() {
        let mut host = Side::new("desk").await;
        let mut phone = Side::new("phone").await;
        let (host_id, _) = pair_up(&mut host, &mut phone).await;

        phone.send(json!({"cmd": "keep", "id": host_id})).await;
        sleep(Duration::from_secs(2)).await;
        phone.send(json!({"cmd": "network_change"})).await;
        sleep(Duration::from_secs(4)).await;
        phone.send(json!({"cmd": "keep_stop"})).await;
        phone.send(json!({"cmd": "status"})).await;
        // A healthy connection answers the probe: no loss is reported between the change and now.
        loop {
            let event = phone.next().await;
            assert_ne!(event["event"], "keep", "{event}");
            if event["event"] == "status" {
                break;
            }
        }
    }

    #[tokio::test]
    async fn a_new_ticket_after_a_cancel_is_a_new_ticket() {
        let mut side = Side::new("desk").await;
        side.send(json!({"cmd": "open"})).await;
        let first = side.until("ticket").await["link"].clone();
        side.send(json!({"cmd": "cancel"})).await;
        side.send(json!({"cmd": "open"})).await;
        let second = side.until("ticket").await["link"].clone();
        assert_ne!(first, second, "the dead ticket's link was handed out again");
    }

    #[tokio::test]
    async fn cancelling_while_a_device_waits_for_its_digits_ends_the_ticket() {
        let mut host = Side::new("desk").await;
        let mut phone = Side::new("phone").await;
        start_pairing(&mut host, &mut phone).await;
        host.until("request").await;
        host.send(json!({"cmd": "cancel"})).await;
        assert_eq!(host.until("decision").await["result"], "too_late");
        assert_eq!(host.until("ticket_closed").await["paired"], false);
        host.send(json!({"cmd": "peers"})).await;
        assert_eq!(host.until("peers").await["peers"], json!([]));
    }

    #[tokio::test]
    async fn cancelling_ends_a_join_in_progress_and_allows_the_next() {
        let mut host = Side::new("desk").await;
        let mut phone = Side::new("phone").await;
        start_pairing(&mut host, &mut phone).await;
        host.until("request").await;
        // The host never types the digits; the phone gives up.
        phone.send(json!({"cmd": "cancel"})).await;
        host.send(json!({"cmd": "open"})).await;
        let link = host.until("ticket").await["link"]
            .as_str()
            .unwrap()
            .to_string();
        phone.send(json!({"cmd": "join", "link": link})).await;
        let next = phone.next().await;
        assert_ne!(next["event"], "error", "a second join was refused: {next}");
    }

    #[tokio::test]
    async fn a_join_with_a_link_that_is_not_a_ticket_fails_with_a_message() {
        let mut phone = Side::new("phone").await;
        phone
            .send(json!({"cmd": "join", "link": "hqpair://ticket/not-a-real-ticket-body"}))
            .await;
        let failed = phone.until("join_failed").await;
        assert!(
            failed["why"].as_str().is_some_and(|why| !why.is_empty()),
            "{failed}"
        );
    }

    // ---- connecting a Copilot seat

    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    /// A stand-in for GitHub where the code is entered at once. `seat` is the answer to the token
    /// exchange; `None` is a working seat whose own API address is this same server.
    async fn github(seat: Option<ResponseTemplate>) -> (MockServer, CopilotSetup) {
        let server = MockServer::start().await;
        let uri = server.uri();
        let json_200 = |v: Value| ResponseTemplate::new(200).set_body_json(v);
        Mock::given(method("POST"))
            .and(path("/login/device/code"))
            .respond_with(json_200(json!({
                "device_code": "dc", "user_code": "ABCD-1234",
                "verification_uri": format!("{uri}/login/device"), "expires_in": 900, "interval": 0
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/login/oauth/access_token"))
            .respond_with(json_200(json!({"access_token": "gho_secret"})))
            .mount(&server)
            .await;
        let seat = seat.unwrap_or_else(|| {
            json_200(json!({"token": "tid=x;exp=1", "refresh_in": 1500, "endpoints": {"api": uri}}))
        });
        Mock::given(method("GET"))
            .and(path("/copilot_internal/v2/token"))
            .respond_with(seat)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/copilot_internal/user"))
            .respond_with(json_200(json!({
                "login": "octo", "copilot_plan": "business", "organization_login_list": ["acme"]
            })))
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/models"))
            .respond_with(json_200(json!({"data": [{
                "id": "claude-haiku-5.5", "model_picker_enabled": true,
                "policy": {"state": "enabled"},
                "capabilities": {"type": "chat", "supports": {"tool_calls": true}},
                "supported_endpoints": ["/v1/messages"]
            }]})))
            .mount(&server)
            .await;
        let setup = CopilotSetup {
            endpoints: Some(hq_llm::copilot_signin::Endpoints::custom(&uri, &uri)),
            poll_floor: Duration::ZERO,
        };
        (server, setup)
    }

    #[tokio::test]
    async fn an_organization_seat_reaches_the_app_and_is_written_only_after_it_is_sealed() {
        let (_github, setup) = github(None).await;
        let mut phone = Side::build("phone", echo_handler(), setup).await;
        let config = phone._dir.path().join("config.yaml");
        phone.send(json!({"cmd": "copilot_signin"})).await;
        let code = phone.until("copilot_code").await;
        assert_eq!(code["user_code"], "ABCD-1234");
        phone.until("copilot_checking").await;
        let given = phone.until("copilot_given").await;
        assert_eq!(given["credential"], "COPILOT_GITHUB_TOKEN");
        assert_eq!(given["token"], "gho_secret");
        assert_eq!(given["model"], "claude-haiku-5.5");
        assert_eq!(given["plan"], "business");
        assert!(given["line"].as_str().unwrap().contains("acme"));
        assert!(
            !config.exists(),
            "nothing is written before the app seals the token"
        );

        phone.send(json!({"cmd": "copilot_saved"})).await;
        let done = phone.until("copilot_done").await;
        assert_eq!(done["model"], "claude-haiku-5.5");
        let saved = hq_core::config::HqConfig::load_from_path(&config).unwrap();
        assert_eq!(saved.backends.primary, "copilot");
        assert!(
            !std::fs::read_to_string(&config)
                .unwrap()
                .contains("gho_secret")
        );

        phone.send(json!({"cmd": "copilot_saved"})).await;
        assert_eq!(phone.until("error").await["cmd"], "copilot_saved");
    }

    #[tokio::test]
    async fn an_organization_that_blocks_copilot_ends_with_words_and_leaves_no_config() {
        let blocked = ResponseTemplate::new(403).set_body_json(json!({"message": "forbidden"}));
        let (_github, setup) = github(Some(blocked)).await;
        let mut phone = Side::build("phone", echo_handler(), setup).await;
        phone.send(json!({"cmd": "copilot_signin"})).await;
        let failed = phone.until("copilot_failed").await;
        assert_eq!(failed["reason"], "org_blocked");
        assert!(failed["message"].as_str().unwrap().starts_with("acme "));
        assert!(failed["next"].as_str().unwrap().contains("admin"));
        assert!(!phone._dir.path().join("config.yaml").exists());
    }

    #[tokio::test]
    async fn a_bad_enterprise_address_is_refused_before_anything_is_asked() {
        let mut phone = Side::new("phone").await;
        phone
            .send(json!({"cmd": "copilot_signin", "host": "evil.example.com"}))
            .await;
        assert_eq!(phone.until("copilot_failed").await["reason"], "bad_host");
    }

    #[tokio::test]
    async fn cancel_ends_a_sign_in_that_is_waiting() {
        let server = MockServer::start().await;
        let uri = server.uri();
        Mock::given(method("POST"))
            .and(path("/login/device/code"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "device_code": "dc", "user_code": "ABCD-1234", "expires_in": 900, "interval": 1
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/login/oauth/access_token"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({"error": "authorization_pending"})),
            )
            .mount(&server)
            .await;
        let setup = CopilotSetup {
            endpoints: Some(hq_llm::copilot_signin::Endpoints::custom(&uri, &uri)),
            poll_floor: Duration::from_millis(50),
        };
        let mut phone = Side::build("phone", echo_handler(), setup).await;
        phone.send(json!({"cmd": "copilot_signin"})).await;
        phone.until("copilot_code").await;
        phone.send(json!({"cmd": "copilot_cancel"})).await;
        // A new sign-in can start at once: the cancelled one no longer holds the slot.
        phone.send(json!({"cmd": "copilot_signin"})).await;
        phone.until("copilot_code").await;
    }

    // ---- registering with an edge

    #[tokio::test]
    async fn a_phone_with_no_edge_says_so_and_forgets_nothing() {
        let mut phone = Side::new("phone").await;
        phone.send(json!({"cmd": "edge_status"})).await;
        assert_eq!(phone.until("edge_status").await["registered"], false);
        phone.send(json!({"cmd": "edge_forget"})).await;
        assert_eq!(phone.until("edge_forgotten").await["changed"], false);
    }

    #[tokio::test]
    async fn a_link_that_is_not_a_registration_link_fails_without_recording_anything() {
        let mut phone = Side::new("phone").await;
        phone
            .send(json!({"cmd": "edge_register", "link": "not a link"}))
            .await;
        phone.until("edge_failed").await;
        phone.send(json!({"cmd": "edge_status"})).await;
        assert_eq!(phone.until("edge_status").await["registered"], false);
    }

    /// Hands out nothing: a registration link is enough to reach the guard under test.
    struct Refusing;

    impl hq_bridge::Registrar for Refusing {
        fn accept(&self, _: &hq_bridge::Joiner) -> Result<Option<Value>> {
            Err(anyhow!("not under test"))
        }
    }

    #[tokio::test]
    async fn the_status_names_every_edge() {
        let mut phone = Side::new("phone").await;
        peers::edge_set(&phone.db, "ed01", "example.com", "aa.example.com", None).unwrap();
        peers::edge_add(&phone.db, "ed02", "example.net", "aa.example.net", None).unwrap();
        phone.send(json!({"cmd": "edge_status"})).await;
        let status = phone.until("edge_status").await;
        assert_eq!(status["hostname"], "aa.example.com");
        assert_eq!(status["also"], json!(["aa.example.net"]));
    }

    #[tokio::test]
    async fn a_site_needs_the_terms_accepted_and_an_edge() {
        let mut phone = Side::new("phone").await;
        let serve = |agree: bool| {
            json!({
                "cmd": "site_serve", "domain": "example.org", "port": 8080,
                "agree_to_ca_terms": agree,
            })
        };
        phone.send(serve(false)).await;
        let refused = phone.until("error").await;
        assert_eq!(refused["cmd"], "site_serve");
        assert!(refused["message"].as_str().unwrap().contains("terms"));
        phone.send(serve(true)).await;
        let refused = phone.until("error").await;
        assert!(refused["message"].as_str().unwrap().contains("edge"));
    }

    /// A registration link as `hq edge invite` shows it, from a machine that is not the phone.
    async fn invitation() -> (hq_bridge::OpenTicket, Bridge, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let bridge = Bridge::start(
            hq_bridge::BridgeConfig {
                key: dir.path().join("bridge.key"),
                bind: vec![LOOPBACK.parse().unwrap()],
                relay: RelayMode::Disabled,
                name: "edge".into(),
                with_addrs: true,
                advertise: vec![],
            },
            Database::open_memory().unwrap(),
            None,
        )
        .await
        .unwrap();
        let open = hq_bridge::OpenTicket::open(hq_bridge::PairingSpec {
            purpose: hq_bridge::Purpose::Register,
            card: bridge.card(),
            registrar: Arc::new(Refusing),
            bind: vec![LOOPBACK.parse().unwrap()],
            relay: RelayMode::Disabled,
            with_addrs: true,
            advertise: vec![],
            tuning: Tuning::default(),
        })
        .await
        .unwrap();
        (open, bridge, dir)
    }

    #[tokio::test]
    async fn a_registered_phone_keeps_its_edge_unless_told_to_replace_it() {
        let mut phone = Side::new("phone").await;
        peers::edge_set(
            &phone.db,
            "aa",
            "edge.example.com",
            "bb.edge.example.com",
            None,
        )
        .unwrap();
        phone.send(json!({"cmd": "edge_status"})).await;
        let status = phone.until("edge_status").await;
        assert_eq!(status["hostname"], "bb.edge.example.com");

        let (open, _edge, _dir) = invitation().await;
        phone
            .send(json!({"cmd": "edge_register", "link": open.ticket.link()}))
            .await;
        let failed = phone.until("edge_failed").await;
        assert!(
            failed["why"].as_str().unwrap().contains("already"),
            "{failed}"
        );
        phone.send(json!({"cmd": "edge_status"})).await;
        assert_eq!(
            phone.until("edge_status").await["hostname"],
            "bb.edge.example.com",
            "the old edge is still recorded"
        );

        phone.send(json!({"cmd": "edge_forget"})).await;
        assert_eq!(phone.until("edge_forgotten").await["changed"], true);
    }
    // ---- showing another phone's HQ

    #[tokio::test]
    async fn following_refuses_what_is_not_a_paired_device_and_stop_is_harmless() {
        let mut phone = Side::new("phone").await;
        let stranger = iroh::SecretKey::generate().public().to_string();
        for cmd in [
            json!({"cmd": "follow_request", "id": "nope"}),
            json!({"cmd": "follow_request", "id": stranger}),
            json!({"cmd": "follow_allow", "id": "nope", "allow": true}),
            json!({"cmd": "follow_allow", "id": stranger, "allow": true}),
        ] {
            phone.send(cmd).await;
            let event = phone.until("error").await;
            assert!(
                event["cmd"].as_str().unwrap().starts_with("follow_"),
                "{event}"
            );
            assert!(event["message"].as_str().unwrap().contains("device"));
        }
        phone.send(json!({"cmd": "follow_stop"})).await;
        assert_eq!(phone.until("follow_stopped").await["was_open"], false);
    }

    #[tokio::test]
    async fn the_owner_lets_a_paired_device_keep_a_copy_and_stops_it() {
        let mut host = Side::new("desk").await;
        let mut phone = Side::new("phone").await;
        let stranger = iroh::SecretKey::generate().public().to_string();
        host.send(json!({"cmd": "standby_allow", "id": stranger, "allow": true}))
            .await;
        assert_eq!(host.until("error").await["cmd"], "standby_allow");

        host.send(json!({"cmd": "open"})).await;
        let link = host.until("ticket").await["link"]
            .as_str()
            .unwrap()
            .to_string();
        phone.send(json!({"cmd": "join", "link": link})).await;
        let digits = phone.until("digits").await;
        let id = host.until("request").await["joiner"]
            .as_str()
            .unwrap()
            .to_string();
        host.send(json!({"cmd": "digits", "value": digits["value"]}))
            .await;
        host.until("ticket_closed").await;

        for allow in [true, false] {
            host.send(json!({"cmd": "standby_allow", "id": id, "allow": allow}))
                .await;
            let done = host.until("standby_allowed").await;
            assert_eq!(
                (done["allow"].clone(), done["restart"].clone()),
                (json!(allow), json!(true))
            );
            host.send(json!({"cmd": "peers"})).await;
            assert_eq!(host.until("peers").await["peers"][0]["keeps_copy"], allow);
        }
    }

    // ---- the planned move of HQ

    #[tokio::test]
    async fn a_move_is_asked_only_of_a_paired_phone_and_nothing_waits_without_an_ask() {
        let mut phone = Side::new("phone").await;
        let stranger = iroh::SecretKey::generate().public().to_string();
        for id in ["nope".to_string(), stranger] {
            phone
                .send(json!({"cmd": "handover_request", "id": id}))
                .await;
            let event = phone.until("error").await;
            assert_eq!(event["cmd"], "handover_request", "{event}");
            assert!(event["message"].as_str().unwrap().contains("device"));
        }
        phone
            .send(json!({"cmd": "handover_ready", "ok": true}))
            .await;
        let event = phone.until("error").await;
        assert_eq!(event["cmd"], "handover_ready", "{event}");
    }

    #[tokio::test]
    async fn an_ask_reaches_the_app_and_its_answer_goes_back() {
        let mut phone = Side::new("phone").await;
        let responder = handover_responder(phone.hook.clone());
        let asked = tokio::spawn(responder());
        phone.until("handover_asked").await;
        phone
            .send(json!({"cmd": "handover_ready", "ok": false, "reason": "no backup key"}))
            .await;
        let reply = asked.await.unwrap();
        assert!(!reply.ok);
        assert_eq!(reply.reason, "no backup key");
        let again = tokio::spawn(responder());
        phone.until("handover_asked").await;
        phone
            .send(json!({"cmd": "handover_ready", "ok": true}))
            .await;
        assert!(again.await.unwrap().ok);
    }

    // ---- one confirm adds a phone

    /// The followers the host's config lists, read from the file its control loop writes.
    fn listed(side: &Side) -> Vec<String> {
        let path = side._dir.path().join("config.yaml");
        let Ok(text) = std::fs::read_to_string(path) else {
            return vec![];
        };
        let v: serde_yaml::Value = serde_yaml::from_str(&text).unwrap();
        v["bridge"]["followers"]
            .as_sequence()
            .map(|s| {
                s.iter()
                    .filter_map(|i| i.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn the_one_confirm_on_an_add_a_phone_code_also_lets_that_phone_show_this_hq() {
        let mut host = Side::new("desk").await;
        let mut phone = Side::new("phone").await;
        host.send(json!({"cmd": "open", "show": true})).await;
        let ticket = host.until("ticket").await;
        assert_eq!(ticket["show"], true);
        let link = ticket["link"].as_str().unwrap().to_string();
        phone.send(json!({"cmd": "join", "link": link})).await;
        let digits = phone.until("digits").await;
        assert_eq!(
            digits["show"], true,
            "the joiner is told what it is joining"
        );
        let phone_id = host.until("request").await["joiner"]
            .as_str()
            .unwrap()
            .to_string();
        host.send(json!({"cmd": "digits", "value": digits["value"]}))
            .await;
        let decision = host.until("decision").await;
        assert_eq!(decision["result"], "paired");
        assert_eq!(decision["show"], true);
        let closed = host.until("ticket_closed").await;
        assert_eq!(
            (closed["paired"].clone(), closed["show"].clone()),
            (json!(true), json!(true))
        );
        // HQ reads the list when it starts: the app is asked to start it again, after the pairing.
        let allowed = host.until("follow_allowed").await;
        assert_eq!(allowed["id"], phone_id);
        assert_eq!(
            (allowed["allow"].clone(), allowed["restart"].clone()),
            (json!(true), json!(true))
        );
        assert_eq!(listed(&host), vec![phone_id]);
        let joined = phone.until("joined").await;
        assert_eq!(joined["show"], true);
    }

    #[tokio::test]
    async fn an_ordinary_code_pairs_without_listing_or_restarting() {
        let mut host = Side::new("desk").await;
        let mut phone = Side::new("phone").await;
        host.send(json!({"cmd": "open"})).await;
        let ticket = host.until("ticket").await;
        assert_eq!(ticket["show"], false);
        let link = ticket["link"].as_str().unwrap().to_string();
        phone.send(json!({"cmd": "join", "link": link})).await;
        let digits = phone.until("digits").await;
        assert_eq!(digits["show"], false);
        host.until("request").await;
        host.send(json!({"cmd": "digits", "value": digits["value"]}))
            .await;
        let decision = host.until("decision").await;
        assert!(decision.get("show").is_none(), "{decision}");
        let closed = host.until("ticket_closed").await;
        assert!(closed.get("show").is_none(), "{closed}");
        // Nothing else follows the end of the ticket: the next event is the answer to this ask.
        host.send(json!({"cmd": "status"})).await;
        assert_eq!(host.next().await["event"], "status");
        assert!(listed(&host).is_empty());
        assert_eq!(phone.until("joined").await["show"], false);
    }

    #[tokio::test]
    async fn a_waiting_ask_for_the_hub_stays_quiet_until_stopped_and_one_ask_fails_at_once() {
        let mut host = Side::new("desk").await;
        let mut phone = Side::new("phone").await;
        let (host_id, _) = pair_up(&mut host, &mut phone).await;
        // This host offers no sign-in, so one ask is answered with why.
        phone
            .send(json!({"cmd": "follow_request", "id": host_id}))
            .await;
        let refused = phone.until("error").await;
        assert_eq!(refused["cmd"], "follow_request");
        // With a wait it keeps asking and says nothing, until the person stops it.
        phone
            .send(json!({"cmd": "follow_request", "id": host_id, "wait_secs": 60}))
            .await;
        phone.send(json!({"cmd": "follow_stop"})).await;
        assert_eq!(phone.until("follow_stopped").await["was_open"], false);
        phone.send(json!({"cmd": "status"})).await;
        assert_eq!(phone.next().await["event"], "status");
    }
}
