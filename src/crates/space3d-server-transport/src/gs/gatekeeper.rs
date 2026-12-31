//! Sans-IO admission and routing of links (driven by the ingress task or `TestCluster`;
//! unit-testable with a manual clock and a fake `LinkTx`).
//!
//! Per link: `Opened` → IP bans, `Origin` allowlist, per-IP concurrency + handshake rate
//! (`ConnectionLimiter`), IP strike lockout → pending (handshake deadline). The first packet
//! must be a `Hello` (≤ 4 KiB): structure (`parse_hello`), game id, draining, then by
//! `HelloAuth`:
//! * `Ticket` → `verify::<JoinClaims>` (kind, kid, MAC, exp/iat ± leeway), `server_id == self`,
//!   `room == spec.room_id`, player not deleted or banned, `GameDefinition::validate_spec`, `jti` unused
//!   (`NonceCache`) → [`GateOutcome::Admit`] (the room is created lazily from the spec; while
//!   draining only rooms that already run here are joined, creating one is refused).
//! * `Resume` → route by the token's room (the room verifies the secret and the ban list) →
//!   `Admit` with `identity: None` (resumes are accepted while draining).
//! * `Dev` → only if `allow_dev_auth` (loopback-bound, enforced by config validation); joins
//!   `GameDefinition::dev_room_spec()`.
//!
//! Anything but a Hello first, or no Hello within the deadline → close + IP strike; five
//! strikes within a minute lock the IP out for the rest of that minute. After admission every
//! packet/close of the link is forwarded to its room, within a per-link packet budget (excess
//! dropped here; sustained flooding closes the link) so no client can fill the room's shared
//! inbox. IP/CIDR bans also close links already open from the banned range.

use crate::game::{GameDefinition, RoomSpec};
use crate::security::bans::BanList;
use crate::security::deleted::DeletedList;
use crate::security::netaddr::{Cidr, rate_key};
use crate::security::ratelimit::{ConnRefusal, ConnectionLimiter, TokenBucket};
use crate::security::token::{JoinClaims, KeyRing, NonceCache, NonceCheck, TokenError, verify};
use space3d_replication::protocol::handshake::{Disconnect, DisconnectCode, HelloAuth, RejectCode};
use space3d_replication::protocol::{PacketKind, encode_handshake, peek};
use space3d_replication::server::handshake::{parse_hello, resume_route};
use space3d_replication::server::receive::OverflowWindows;
use space3d_replication::server::{JoinRequest, PlayerIdentity, RoomInbound};
use space3d_replication::transport::{CloseCode, LinkEvent, LinkTx, PeerInfo};
use space3d_replication::{FastMap, LinkId, RoomId};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::Duration;

/// Gatekeeper settings.
#[derive(Clone)]
pub struct GatekeeperConfig {
    /// This server's id (tickets must name it).
    pub server_id: String,
    /// Accepted `Hello::game_id`.
    pub game_id: String,
    /// Hello deadline.
    pub handshake_timeout: Duration,
    /// Accept `HelloAuth::Dev`.
    pub allow_dev_auth: bool,
    /// Per-IP concurrent connections.
    pub max_connections_per_ip: u32,
    /// Handshakes per IP per minute.
    pub handshakes_per_ip_per_min: u32,
    /// Trusted proxies for `X-Forwarded-For` (already applied by the transport; kept for
    /// transports that report raw peers).
    pub trusted_proxies: Vec<Cidr>,
    /// Browser origins (empty = any).
    pub allowed_origins: Vec<String>,
    /// Token clock leeway.
    pub leeway: Duration,
    /// The game (spec validation, dev room). `None`: every spec is accepted and dev joins go
    /// to room 1.
    pub game: Option<Arc<dyn GameDefinition>>,
    /// Strikes per IP within a minute before its new connections are refused.
    pub max_ip_strikes: u32,
    /// Packets per second one admitted link may push into its room's shared inbox (4× the
    /// room's own per-link allowance). Excess is dropped here; sustained or extreme excess
    /// closes the link (`Disconnect(RateLimited)` + IP strike), so one client can never fill
    /// the inbox that every player of the room shares.
    pub link_packets_per_sec: u32,
}

impl std::fmt::Debug for GatekeeperConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GatekeeperConfig")
            .field("server_id", &self.server_id)
            .field("game_id", &self.game_id)
            .field("handshake_timeout", &self.handshake_timeout)
            .field("allow_dev_auth", &self.allow_dev_auth)
            .field("max_connections_per_ip", &self.max_connections_per_ip)
            .field("handshakes_per_ip_per_min", &self.handshakes_per_ip_per_min)
            .field("link_packets_per_sec", &self.link_packets_per_sec)
            .field("allowed_origins", &self.allowed_origins)
            .finish_non_exhaustive()
    }
}

impl Default for GatekeeperConfig {
    fn default() -> Self {
        Self {
            server_id: "local-1".into(),
            game_id: String::new(),
            handshake_timeout: Duration::from_secs(5),
            allow_dev_auth: false,
            max_connections_per_ip: 8,
            handshakes_per_ip_per_min: 20,
            trusted_proxies: Vec::new(),
            allowed_origins: Vec::new(),
            leeway: Duration::from_secs(5),
            game: None,
            max_ip_strikes: 5,
            link_packets_per_sec: 360,
        }
    }
}

impl GatekeeperConfig {
    /// Settings from the server config.
    pub fn from_config(config: &crate::ServerConfig, game: Arc<dyn GameDefinition>) -> Self {
        Self {
            server_id: config.server_id.clone(),
            game_id: game.game_id().to_owned(),
            handshake_timeout: config.limits.handshake_timeout,
            allow_dev_auth: config.game.allow_dev_auth,
            max_connections_per_ip: config.limits.max_connections_per_ip,
            handshakes_per_ip_per_min: config.limits.handshakes_per_ip_per_min,
            trusted_proxies: config
                .security
                .trusted_proxies
                .iter()
                .filter_map(|c| Cidr::parse(c).ok())
                .collect(),
            allowed_origins: config.allowed_origins(),
            leeway: Duration::from_secs(5),
            game: Some(game),
            max_ip_strikes: 5,
            link_packets_per_sec: config.limits.input_packets_per_sec.saturating_mul(4).max(240),
        }
    }
}

/// What the ingress task must do with an event.
pub enum GateOutcome {
    /// Nothing (buffered, or dropped).
    None,
    /// Route a join to `room`, creating it from `spec` if it does not exist.
    Admit {
        /// Target room.
        room: RoomId,
        /// Spec from the ticket / dev room (`None` for resumes: the room must exist).
        spec: Option<RoomSpec>,
        /// The `RoomInbound::Join`.
        inbound: RoomInbound,
    },
    /// Forward a packet/close of an admitted link.
    Forward {
        /// Room.
        room: RoomId,
        /// Message.
        inbound: RoomInbound,
    },
    /// Send `Reject` and close.
    Refuse {
        /// Link sender.
        tx: Arc<dyn LinkTx>,
        /// Code.
        code: RejectCode,
        /// Detail.
        message: String,
    },
}

impl std::fmt::Debug for GateOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GateOutcome::None => f.write_str("None"),
            GateOutcome::Admit { room, spec, inbound } => f
                .debug_struct("Admit")
                .field("room", room)
                .field("spec", spec)
                .field("inbound", inbound)
                .finish(),
            GateOutcome::Forward { room, inbound } => f
                .debug_struct("Forward")
                .field("room", room)
                .field("inbound", inbound)
                .finish(),
            GateOutcome::Refuse { code, message, .. } => f
                .debug_struct("Refuse")
                .field("code", code)
                .field("message", message)
                .finish_non_exhaustive(),
        }
    }
}

/// Stable metric label of a reject code.
pub fn reject_label(code: RejectCode) -> &'static str {
    match code {
        RejectCode::VersionMismatch => "version_mismatch",
        RejectCode::SchemaMismatch => "schema_mismatch",
        RejectCode::WrongGame => "wrong_game",
        RejectCode::BadTicket => "bad_ticket",
        RejectCode::TicketExpired => "ticket_expired",
        RejectCode::TicketReused => "ticket_reused",
        RejectCode::WrongServer => "wrong_server",
        RejectCode::Banned => "banned",
        RejectCode::RoomFull => "room_full",
        RejectCode::RoomNotFound => "room_not_found",
        RejectCode::RoomClosed => "room_closed",
        RejectCode::ResumeExpired => "resume_expired",
        RejectCode::ServerDraining => "server_draining",
        RejectCode::RateLimited => "rate_limited",
        RejectCode::DevAuthDisabled => "dev_auth_disabled",
        RejectCode::Malformed => "malformed",
        RejectCode::Internal => "internal",
    }
}

/// The gatekeeper state machine.
pub struct Gatekeeper {
    config: GatekeeperConfig,
    keys: Arc<KeyRing>,
    nonces: NonceCache,
    bans: BanList,
    /// Accounts deleted a short while ago: their tickets are refused.
    deleted: DeletedList,
    limiter: ConnectionLimiter,
    draining: bool,
    pending: FastMap<LinkId, Pending>,
    routed: FastMap<LinkId, Routed>,
    /// Links counted by the limiter → their IP (released on `Closed`).
    counted: FastMap<LinkId, IpAddr>,
    strikes: FastMap<IpAddr, (u32, Duration)>,
    /// `BanList::generation` last enforced on connected links.
    bans_seen: u64,
    /// Packets dropped by the per-link budget (metric source).
    dropped_packets: u64,
}

struct Pending {
    tx: Arc<dyn LinkTx>,
    peer: PeerInfo,
    opened_at: Duration,
}

struct Routed {
    room: RoomId,
    tx: Arc<dyn LinkTx>,
    ip: IpAddr,
    /// Per-link packet budget into the room inbox.
    budget: TokenBucket,
    overflow: OverflowWindows,
    /// Closed for flooding; later packets are ignored until `Closed` arrives.
    cut: bool,
}

const STRIKE_WINDOW: Duration = Duration::from_secs(60);

fn peer_ip(peer: &PeerInfo) -> IpAddr {
    peer.client_ip
        .or_else(|| peer.addr.map(|a| a.ip()))
        .unwrap_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED))
}

impl Gatekeeper {
    /// New gatekeeper.
    pub fn new(config: GatekeeperConfig, keys: Arc<KeyRing>, bans: BanList) -> Self {
        let limiter = ConnectionLimiter::new(config.max_connections_per_ip, config.handshakes_per_ip_per_min);
        Self {
            config,
            keys,
            nonces: NonceCache::new(1 << 20),
            bans,
            deleted: DeletedList::default(),
            limiter,
            draining: false,
            pending: Default::default(),
            routed: Default::default(),
            counted: Default::default(),
            strikes: Default::default(),
            bans_seen: 0,
            dropped_packets: 0,
        }
    }

    /// Refuse the join tickets of the accounts in `deleted` (the player service adds them there).
    pub fn with_deleted(mut self, deleted: DeletedList) -> Self {
        self.deleted = deleted;
        self
    }

    /// Packets dropped so far by the per-link budget ([`GatekeeperConfig::link_packets_per_sec`]).
    pub fn dropped_packets(&self) -> u64 {
        self.dropped_packets
    }

    /// Settings.
    pub fn config(&self) -> &GatekeeperConfig {
        &self.config
    }

    /// Links waiting for their Hello.
    pub fn pending_len(&self) -> usize {
        self.pending.len()
    }

    /// Admitted links.
    pub fn routed_len(&self) -> usize {
        self.routed.len()
    }

    /// Room of an admitted link.
    pub fn room_of(&self, link: LinkId) -> Option<RoomId> {
        self.routed.get(&link).map(|r| r.room)
    }

    /// Sender of an admitted link.
    pub fn link_tx(&self, link: LinkId) -> Option<Arc<dyn LinkTx>> {
        self.routed.get(&link).map(|r| r.tx.clone())
    }

    fn strike(&mut self, ip: IpAddr, now: Duration) {
        let ip = rate_key(ip);
        if self.strikes.len() > 100_000 {
            self.strikes
                .retain(|_, (_, since)| now.saturating_sub(*since) < STRIKE_WINDOW);
        }
        let entry = self.strikes.entry(ip).or_insert((0, now));
        if now.saturating_sub(entry.1) >= STRIKE_WINDOW {
            *entry = (0, now);
        }
        entry.0 += 1;
        tracing::warn!(event = "strike", %ip, strikes = entry.0, "gateway protocol violation");
    }

    fn locked_out(&self, ip: IpAddr, now: Duration) -> bool {
        self.strikes
            .get(&rate_key(ip))
            .is_some_and(|(n, since)| *n >= self.config.max_ip_strikes && now.saturating_sub(*since) < STRIKE_WINDOW)
    }

    /// Handle one link event at monotonic `now` / wall `now_ms`.
    pub fn handle(&mut self, event: LinkEvent, now: Duration, now_ms: i64) -> GateOutcome {
        match event {
            LinkEvent::Opened { link, peer, tx } => self.on_open(link, peer, tx, now, now_ms),
            LinkEvent::Packet { link, data, .. } => {
                if let Some(r) = self.routed.get_mut(&link) {
                    if r.cut {
                        return GateOutcome::None;
                    }
                    if r.budget.take(now, 1.0) {
                        return GateOutcome::Forward {
                            room: r.room,
                            inbound: RoomInbound::Packet { link, bytes: data },
                        };
                    }
                    self.dropped_packets += 1;
                    if r.overflow.record_drop(now) {
                        r.cut = true;
                        let pkt = encode_handshake(
                            PacketKind::Disconnect,
                            &Disconnect::new(DisconnectCode::RateLimited, "rate limited", false),
                        );
                        let _ = r.tx.send(space3d_replication::transport::Lane::Reliable, pkt);
                        r.tx.close(CloseCode::POLICY, "rate limited");
                        let ip = r.ip;
                        tracing::warn!(event = "link_flood", %ip, ?link, "link closed for flooding its room");
                        self.strike(ip, now);
                    }
                    return GateOutcome::None;
                }
                match self.pending.remove(&link) {
                    Some(p) => self.on_hello(link, p, &data, now, now_ms),
                    // Refused / timed-out link still draining its socket.
                    None => GateOutcome::None,
                }
            }
            LinkEvent::Closed { link, reason } => {
                if let Some(ip) = self.counted.remove(&link) {
                    self.limiter.on_close(ip);
                }
                self.pending.remove(&link);
                match self.routed.remove(&link) {
                    Some(r) => GateOutcome::Forward {
                        room: r.room,
                        inbound: RoomInbound::Closed { link, reason },
                    },
                    None => GateOutcome::None,
                }
            }
        }
    }

    fn on_open(
        &mut self,
        link: LinkId,
        peer: PeerInfo,
        tx: Arc<dyn LinkTx>,
        now: Duration,
        now_ms: i64,
    ) -> GateOutcome {
        let ip = peer_ip(&peer);
        if let Some(ban) = self.bans.ip(ip, now_ms) {
            return GateOutcome::Refuse {
                tx,
                code: RejectCode::Banned,
                message: ban.reason,
            };
        }
        if !super::transport_ws::origin_allowed(&self.config.allowed_origins, peer.origin.as_deref()) {
            return GateOutcome::Refuse {
                tx,
                code: RejectCode::Malformed,
                message: "origin not allowed".into(),
            };
        }
        if self.locked_out(ip, now) {
            return GateOutcome::Refuse {
                tx,
                code: RejectCode::RateLimited,
                message: "too many protocol violations".into(),
            };
        }
        match self.limiter.try_open(ip, now) {
            Ok(()) => {
                self.counted.insert(link, ip);
                self.pending.insert(
                    link,
                    Pending {
                        tx,
                        peer,
                        opened_at: now,
                    },
                );
                GateOutcome::None
            }
            Err(why) => GateOutcome::Refuse {
                tx,
                code: RejectCode::RateLimited,
                message: match why {
                    ConnRefusal::TooManyConnections => "too many connections from this address".into(),
                    ConnRefusal::HandshakeRate => "too many connection attempts".into(),
                },
            },
        }
    }

    fn on_hello(&mut self, link: LinkId, p: Pending, data: &[u8], now: Duration, now_ms: i64) -> GateOutcome {
        let refuse = |tx: Arc<dyn LinkTx>, code: RejectCode, message: &str| GateOutcome::Refuse {
            tx,
            code,
            message: message.to_owned(),
        };
        let ip = peer_ip(&p.peer);
        if !matches!(peek(data), Some((PacketKind::Hello, _))) {
            self.strike(ip, now);
            return refuse(p.tx, RejectCode::Malformed, "expected hello");
        }
        let hello = match parse_hello(data) {
            Ok(h) => h,
            Err(code) => {
                if code == RejectCode::Malformed {
                    self.strike(ip, now);
                }
                return refuse(p.tx, code, "invalid hello");
            }
        };
        if !self.config.game_id.is_empty() && hello.game_id != self.config.game_id {
            return refuse(p.tx, RejectCode::WrongGame, "wrong game");
        }
        match hello.auth.clone() {
            HelloAuth::Ticket(ticket) => {
                // While draining, tickets are still verified and routed: a ticket into a room
                // this server still runs (a rejoin into a match that finishes here) is
                // admitted; one that would create a room is refused by the room directory
                // (`RoomError::Draining` → `Reject(ServerDraining)`).
                let leeway = self.config.leeway.as_millis() as i64;
                let claims = match verify::<JoinClaims>(&self.keys, &ticket, now_ms, leeway) {
                    Ok(c) => c,
                    Err(e) => {
                        let code = match e {
                            TokenError::Expired | TokenError::NotYetValid => RejectCode::TicketExpired,
                            _ => RejectCode::BadTicket,
                        };
                        if code == RejectCode::BadTicket {
                            tracing::warn!(event = "bad_ticket", %ip, error = %e, "join ticket rejected");
                        }
                        return refuse(p.tx, code, &e.to_string());
                    }
                };
                if claims.server_id != self.config.server_id {
                    return refuse(p.tx, RejectCode::WrongServer, "ticket is for another server");
                }
                if claims.room != claims.spec.room_id || claims.room == RoomId(0) {
                    return refuse(p.tx, RejectCode::BadTicket, "ticket room mismatch");
                }
                // Made before the account was deleted.
                if self.deleted.refuses(claims.player, now_ms) {
                    return refuse(p.tx, RejectCode::BadTicket, "account deleted");
                }
                if let Some(ban) = self.bans.player(claims.player, now_ms) {
                    return refuse(p.tx, RejectCode::Banned, &ban.reason);
                }
                if let Some(game) = &self.config.game
                    && let Err(why) = game.validate_spec(&claims.spec)
                {
                    return refuse(p.tx, RejectCode::RoomNotFound, &why);
                }
                match self
                    .nonces
                    .insert(claims.jti, claims.exp_ms.saturating_add(leeway), now_ms)
                {
                    NonceCheck::Fresh => {}
                    NonceCheck::Replayed => {
                        tracing::warn!(event = "ticket_reuse", %ip, player = %claims.player, "join ticket replayed");
                        return refuse(p.tx, RejectCode::TicketReused, "ticket already used");
                    }
                    NonceCheck::Full => {
                        tracing::warn!(event = "nonce_cache_full", %ip, "ticket nonce cache full; refusing");
                        return refuse(p.tx, RejectCode::RateLimited, "server busy, retry");
                    }
                }
                let identity = PlayerIdentity {
                    player: claims.player,
                    display_name: claims.display_name.clone(),
                    team: claims.team,
                    is_bot: false,
                    extra: claims.extra.clone(),
                };
                self.admit(link, p, hello, Some(identity), claims.room, Some(claims.spec), now)
            }
            HelloAuth::Resume(token) => match resume_route(&token) {
                Ok(t) => self.admit(link, p, hello, None, t.room, None, now),
                Err(_) => {
                    self.strike(ip, now);
                    refuse(p.tx, RejectCode::ResumeExpired, "invalid resume token")
                }
            },
            HelloAuth::Dev { name } => {
                if !self.config.allow_dev_auth {
                    return refuse(p.tx, RejectCode::DevAuthDisabled, "dev auth disabled");
                }
                if self.draining {
                    return refuse(p.tx, RejectCode::ServerDraining, "server draining");
                }
                let spec = match &self.config.game {
                    Some(g) => g.dev_room_spec(),
                    None => RoomSpec {
                        room_id: RoomId(1),
                        mode: "dev".into(),
                        max_players: 64,
                        ..Default::default()
                    },
                };
                let identity = PlayerIdentity::dev(&name);
                if let Some(ban) = self.bans.player(identity.player, now_ms) {
                    return refuse(p.tx, RejectCode::Banned, &ban.reason);
                }
                self.admit(link, p, hello, Some(identity), spec.room_id, Some(spec), now)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn admit(
        &mut self,
        link: LinkId,
        p: Pending,
        hello: space3d_replication::protocol::handshake::Hello,
        identity: Option<PlayerIdentity>,
        room: RoomId,
        spec: Option<RoomSpec>,
        now: Duration,
    ) -> GateOutcome {
        let rate = f64::from(self.config.link_packets_per_sec.max(1));
        self.routed.insert(
            link,
            Routed {
                room,
                tx: p.tx.clone(),
                ip: peer_ip(&p.peer),
                budget: TokenBucket::new(rate, (rate / 3.0).max(60.0)).starting_at(now),
                overflow: OverflowWindows::starting_at(now, rate),
                cut: false,
            },
        );
        GateOutcome::Admit {
            room,
            spec,
            inbound: RoomInbound::Join(Box::new(JoinRequest {
                link,
                tx: p.tx,
                peer: p.peer,
                hello,
                identity,
            })),
        }
    }

    /// The ingress could not deliver an admitted join (room gone / full): forget the route.
    pub fn unroute(&mut self, link: LinkId) {
        self.routed.remove(&link);
    }

    /// Close links whose Hello is overdue (IP strike each); returns how many were closed.
    pub fn sweep(&mut self, now: Duration) -> usize {
        let timeout = self.config.handshake_timeout;
        let overdue: Vec<LinkId> = self
            .pending
            .iter()
            .filter(|(_, p)| now.saturating_sub(p.opened_at) >= timeout)
            .map(|(l, _)| *l)
            .collect();
        for link in &overdue {
            if let Some(p) = self.pending.remove(link) {
                self.strike(peer_ip(&p.peer), now);
                p.tx.close(CloseCode::POLICY, "handshake timeout");
            }
        }
        overdue.len()
    }

    /// IP/CIDR bans added since the last call also end connections already open from the banned
    /// range: `Disconnect(Banned)` (no resume) and close. Cheap when nothing changed (a
    /// generation check); the ingress task calls it with every sweep. Returns links closed.
    pub fn enforce_ip_bans(&mut self, now_ms: i64) -> usize {
        let generation = self.bans.generation();
        if generation == self.bans_seen {
            return 0;
        }
        self.bans_seen = generation;
        if !self.bans.has_ip_bans() {
            return 0;
        }
        let mut closed = 0;
        for r in self.routed.values() {
            if let Some(ban) = self.bans.ip(r.ip, now_ms) {
                let pkt = encode_handshake(
                    PacketKind::Disconnect,
                    &Disconnect::new(DisconnectCode::Banned, &ban.reason, false),
                );
                let _ = r.tx.send(space3d_replication::transport::Lane::Reliable, pkt);
                r.tx.close(CloseCode::POLICY, "banned");
                closed += 1;
            }
        }
        let banned: Vec<LinkId> = self
            .pending
            .iter()
            .filter(|(_, p)| self.bans.ip(peer_ip(&p.peer), now_ms).is_some())
            .map(|(l, _)| *l)
            .collect();
        for link in banned {
            if let Some(p) = self.pending.remove(&link) {
                p.tx.close(CloseCode::POLICY, "banned");
                closed += 1;
            }
        }
        if closed > 0 {
            tracing::info!(
                event = "ban_enforced",
                links = closed,
                "closed links from banned addresses"
            );
        }
        closed
    }

    /// Reject new tickets and dev joins with `ServerDraining` (resumes still pass).
    pub fn set_draining(&mut self, draining: bool) {
        self.draining = draining;
    }

    /// Whether draining.
    pub fn is_draining(&self) -> bool {
        self.draining
    }

    /// Forget a room's links (room closed).
    pub fn forget_room(&mut self, room: RoomId) {
        self.routed.retain(|_, r| r.room != room);
    }
}

#[cfg(test)]
mod tests;
