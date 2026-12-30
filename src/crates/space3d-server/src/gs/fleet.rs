//! Fleet link: game server ↔ player service. JSON messages (low volume, debuggable) over a
//! WebSocket the game server opens to `fleet.player_service_url` (so game servers need no
//! inbound internal port), or an in-process channel pair in `all-in-one` mode.
//!
//! * First message: `FleetUp::Register` (carries the fleet token; the player service closes the
//!   link on a bad token). Reply: `FleetDown::Registered { lease_ttl_ms, bans, deleted }`
//!   (`deleted`: the accounts deleted a short while ago, which the game server keeps out).
//! * Heartbeat every `fleet.heartbeat` (load, per-room status, draining). A server whose lease
//!   (`fleet.lease_ttl`) lapses is Dead; its rooms become Orphaned (rejoin → restore elsewhere).
//! * Results / player data / scores travel as outbox entries with an `op_id` and are removed
//!   locally only on `FleetDown::Ack { op_id }` (at-least-once; the player service applies each
//!   op id once).
//! * Reconnect: own loop with `space3d_net::Backoff` (never `WsConfig::reconnect`); on reconnect
//!   Register again and replay the whole outbox.

pub use space3d_server_fleet::messages::{
    Capacity, DataWrite, FleetDown, FleetUp, Heartbeat, OpOrigin, ServerRegistration,
};
use std::sync::Arc;

/// Fleet link failure.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FleetError {
    /// Not connected (the message is kept by the caller / outbox).
    #[error("fleet link down")]
    Down,
    /// Registration refused.
    #[error("registration refused: {0}")]
    Refused(String),
}

/// Game-server side of the fleet link. Non-blocking.
pub trait FleetLink: Send + Sync + 'static {
    /// Queue a message (`Err(Down)` while not registered; the outbox keeps its ops).
    fn send(&self, msg: FleetUp) -> Result<(), FleetError>;
    /// Next message from the player service.
    fn try_recv(&self) -> Option<FleetDown>;
    /// Whether registered and connected.
    fn is_connected(&self) -> bool;
    /// Registration counter: changes every time the link (re)registers, so the outbox knows
    /// to replay everything unacked.
    fn session(&self) -> u64 {
        u64::from(self.is_connected())
    }
    /// Process exit: deliver what is still queued (a drained server's `Deregister`) and close
    /// the link with a closing handshake, waiting at most `timeout`. Blocks the calling thread
    /// (called once, after the supervisor loop ended — never from a system).
    fn shutdown(&self, timeout: std::time::Duration) {
        let _ = timeout;
    }
}

/// Largest fleet message (JSON).
pub const MAX_FLEET_MESSAGE: usize = 16 << 20;

/// Concurrent fleet WebSocket connections the player service accepts (game servers).
pub const MAX_FLEET_CONNECTIONS: usize = 1024;

/// A fleet connection that has not sent a valid `Register` within this is closed.
pub const FLEET_REGISTER_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);

/// Accept hook of the fleet WebSocket: the upgrade must carry `Authorization: Bearer
/// <fleet token>` (checked in constant time), so unauthenticated peers never get a socket.
pub fn fleet_upgrade_authorized(token: &str, meta: &space3d_net::ConnectMeta) -> Result<(), u16> {
    let presented = meta
        .authorization
        .as_deref()
        .and_then(|h| h.strip_prefix("Bearer "))
        .unwrap_or_default();
    if !token.is_empty() && crate::security::ct_eq(presented.as_bytes(), token.as_bytes()) {
        Ok(())
    } else {
        Err(401)
    }
}

#[derive(Default)]
struct WsLinkState {
    connected: std::sync::atomic::AtomicBool,
    session: std::sync::atomic::AtomicU64,
    stop: std::sync::atomic::AtomicBool,
    /// The link task ended (after its closing handshake on a stop).
    done: std::sync::atomic::AtomicBool,
    last_error: parking_lot::Mutex<String>,
}

/// Longest a stopping fleet link waits for its closing handshake.
const FLEET_CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(1);

/// WebSocket fleet link (split mode): a background loop on the I/O runtime connects to the
/// player service with its own backoff (never `WsConfig::reconnect`), registers, forwards
/// queued `FleetUp`s and collects `FleetDown`s. JSON text frames.
pub struct WsFleetLink {
    up: async_channel::Sender<FleetUp>,
    down: async_channel::Receiver<FleetDown>,
    state: std::sync::Arc<WsLinkState>,
    _task: space3d_tasks::Task<()>,
}

impl WsFleetLink {
    /// Start connecting (background reconnect loop on the I/O runtime).
    pub fn connect(url: &str, registration: ServerRegistration) -> Self {
        let (up_tx, up_rx) = async_channel::bounded::<FleetUp>(16_384);
        let (down_tx, down_rx) = async_channel::bounded::<FleetDown>(16_384);
        let state = std::sync::Arc::new(WsLinkState::default());
        let link = run_ws_link(url.to_owned(), registration, up_rx, down_tx, state.clone());
        let ended = state.clone();
        let task = space3d_tasks::spawn(tracing::Instrument::instrument(
            async move {
                link.await;
                ended.done.store(true, std::sync::atomic::Ordering::Release);
            },
            tracing::Span::current(),
        ));
        Self {
            up: up_tx,
            down: down_rx,
            state,
            _task: task,
        }
    }

    /// Last connection error (diagnostics).
    pub fn last_error(&self) -> String {
        self.state.last_error.lock().clone()
    }
}

impl Drop for WsFleetLink {
    fn drop(&mut self) {
        self.state.stop.store(true, std::sync::atomic::Ordering::Release);
    }
}

async fn run_ws_link(
    url: String,
    registration: ServerRegistration,
    up: async_channel::Receiver<FleetUp>,
    down: async_channel::Sender<FleetDown>,
    state: std::sync::Arc<WsLinkState>,
) {
    use space3d_net::{Backoff, WsClient, WsConfig, WsEventKind};
    use std::sync::atomic::Ordering;
    let backoff = Backoff::new(
        std::time::Duration::from_millis(200),
        std::time::Duration::from_secs(10),
    );
    let mut attempt = 0u32;
    // The player service authenticates the upgrade itself (no socket without the token).
    let bearer = format!("Bearer {}", registration.token);
    let register = match serde_json::to_string(&FleetUp::Register(registration)) {
        Ok(s) => s,
        Err(e) => {
            *state.last_error.lock() = e.to_string();
            return;
        }
    };
    while !state.stop.load(Ordering::Acquire) {
        let conn = WsClient::connect_with(
            url.clone(),
            WsConfig::default()
                .max_message_size(MAX_FLEET_MESSAGE)
                .header("authorization", bearer.clone()),
        );
        let _ = conn.send(register.clone());
        let reason: String;
        'link: loop {
            if state.stop.load(Ordering::Acquire) {
                if state.connected.load(Ordering::Acquire) {
                    // Deliver what is queued (a drained server's `Deregister`) before closing.
                    while let Ok(msg) = up.try_recv() {
                        if let Ok(text) = serde_json::to_string(&msg) {
                            let _ = conn.send(text);
                        }
                    }
                }
                // Close with a handshake (the player service then sees a clean close, not a
                // reset), bounded.
                conn.close();
                let deadline = tokio::time::Instant::now() + FLEET_CLOSE_WAIT;
                while tokio::time::Instant::now() < deadline {
                    if std::iter::from_fn(|| conn.poll_event()).any(|ev| matches!(ev, WsEventKind::Closed { .. })) {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
                state.connected.store(false, Ordering::Release);
                return;
            }
            while let Some(ev) = conn.poll_event() {
                match ev {
                    WsEventKind::Opened => {}
                    WsEventKind::Message(m) => {
                        let Some(text) = m.as_text() else { continue };
                        match serde_json::from_str::<FleetDown>(text) {
                            Ok(msg) => {
                                if matches!(msg, FleetDown::Registered { .. }) {
                                    attempt = 0;
                                    state.session.fetch_add(1, Ordering::AcqRel);
                                    state.connected.store(true, Ordering::Release);
                                    tracing::info!(%url, "registered with the player service");
                                }
                                if down.try_send(msg).is_err() {
                                    tracing::warn!("fleet inbox full; dropping a player-service message");
                                }
                            }
                            Err(e) => tracing::warn!(error = %e, "bad fleet message"),
                        }
                    }
                    WsEventKind::Closed { reason: r, .. } => {
                        reason = r;
                        break 'link;
                    }
                }
            }
            if state.connected.load(Ordering::Acquire) {
                while let Ok(msg) = up.try_recv() {
                    match serde_json::to_string(&msg) {
                        Ok(text) => {
                            if conn.send(text).is_err() {
                                break;
                            }
                        }
                        Err(e) => tracing::warn!(error = %e, "unserializable fleet message"),
                    }
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        state.connected.store(false, Ordering::Release);
        // Anything queued for the dead link is stale (heartbeats) or kept by the outbox.
        while up.try_recv().is_ok() {}
        *state.last_error.lock() = reason.clone();
        tracing::warn!(%url, %reason, attempt, "fleet link down; reconnecting");
        tokio::time::sleep(backoff.delay(attempt)).await;
        attempt = attempt.saturating_add(1);
    }
}

impl FleetLink for WsFleetLink {
    fn send(&self, msg: FleetUp) -> Result<(), FleetError> {
        if !self.is_connected() {
            return Err(FleetError::Down);
        }
        self.up.try_send(msg).map_err(|_| FleetError::Down)
    }
    fn try_recv(&self) -> Option<FleetDown> {
        self.down.try_recv().ok()
    }
    fn is_connected(&self) -> bool {
        self.state.connected.load(std::sync::atomic::Ordering::Acquire)
    }
    fn session(&self) -> u64 {
        self.state.session.load(std::sync::atomic::Ordering::Acquire)
    }
    fn shutdown(&self, timeout: std::time::Duration) {
        use std::sync::atomic::Ordering;
        let connected = self.is_connected();
        self.state.stop.store(true, Ordering::Release);
        if !connected {
            // Nothing to deliver; the reconnect loop ends on its own.
            return;
        }
        let deadline = std::time::Instant::now() + timeout;
        while !self.state.done.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
}

/// In-process fleet link (all-in-one mode and tests).
pub struct InProcessFleetLink {
    up: async_channel::Sender<FleetUp>,
    down: async_channel::Receiver<FleetDown>,
    outage: FleetOutage,
}

/// Test switch that takes an in-process fleet link down (player service unreachable) and back
/// up (clone = shared). While down, sends fail with `FleetError::Down`, nothing is received
/// and `is_connected` is false; coming back bumps the session so the outbox replays.
#[derive(Clone, Debug, Default)]
pub struct FleetOutage {
    down: Arc<std::sync::atomic::AtomicBool>,
    session: Arc<std::sync::atomic::AtomicU64>,
    swallow: Arc<std::sync::atomic::AtomicBool>,
}

impl FleetOutage {
    /// Lose every message from the player service while set (sends still succeed): a link that
    /// drops right after a request went out, so its answer never arrives.
    pub fn swallow_downlink(&self, yes: bool) {
        self.swallow.store(yes, std::sync::atomic::Ordering::Release);
    }

    /// Take the link down (`true`) or bring it back (`false`).
    pub fn set(&self, down: bool) {
        let was = self.down.swap(down, std::sync::atomic::Ordering::AcqRel);
        if was && !down {
            self.session.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        }
    }

    /// Whether the link is down.
    pub fn is_down(&self) -> bool {
        self.down.load(std::sync::atomic::Ordering::Acquire)
    }
}

impl InProcessFleetLink {
    /// The outage switch of this link.
    pub fn outage(&self) -> FleetOutage {
        self.outage.clone()
    }
}

/// Player-service end of an in-process link.
#[derive(Clone)]
pub struct InProcessFleetPeer {
    /// Messages from the game server.
    pub up: async_channel::Receiver<FleetUp>,
    /// Messages to the game server.
    pub down: async_channel::Sender<FleetDown>,
}

/// A connected in-process pair.
pub fn in_process_pair() -> (InProcessFleetLink, InProcessFleetPeer) {
    let (up_tx, up_rx) = async_channel::unbounded();
    let (down_tx, down_rx) = async_channel::unbounded();
    (
        InProcessFleetLink {
            up: up_tx,
            down: down_rx,
            outage: FleetOutage::default(),
        },
        InProcessFleetPeer {
            up: up_rx,
            down: down_tx,
        },
    )
}

impl FleetLink for InProcessFleetLink {
    fn send(&self, msg: FleetUp) -> Result<(), FleetError> {
        if self.outage.is_down() {
            return Err(FleetError::Down);
        }
        self.up.try_send(msg).map_err(|_| FleetError::Down)
    }
    fn try_recv(&self) -> Option<FleetDown> {
        if self.outage.is_down() {
            return None;
        }
        if self.outage.swallow.load(std::sync::atomic::Ordering::Acquire) {
            while self.down.try_recv().is_ok() {}
            return None;
        }
        self.down.try_recv().ok()
    }
    fn is_connected(&self) -> bool {
        !self.outage.is_down() && !self.up.is_closed()
    }
    fn session(&self) -> u64 {
        u64::from(self.is_connected()) + 2 * self.outage.session.load(std::sync::atomic::Ordering::Acquire)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use space3d_replication::RoomId;

    #[test]
    fn in_process_pair_delivers_both_ways() {
        let (link, peer) = in_process_pair();
        link.send(FleetUp::RoomClosed {
            restorable: false,
            room_id: RoomId(1),
            reason: "done".into(),
        })
        .unwrap();
        assert!(matches!(peer.up.try_recv(), Ok(FleetUp::RoomClosed { .. })));
        peer.down.try_send(FleetDown::Drain).unwrap();
        assert_eq!(link.try_recv(), Some(FleetDown::Drain));
        assert!(link.is_connected());
        drop(peer);
        assert!(!link.is_connected());
    }
}
