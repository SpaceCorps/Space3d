//! Load-test library: N headless client `App`s (real `ClientReplicationPlugin`, no render)
//! over real WebSockets, stepped at the tick rate on `clients / bots_per_thread` threads (each
//! thread builds its own `!Send` apps). A game wraps it in a five-line binary:
//!
//! ```ignore
//! fn main() {
//!     let cfg = LoadTestConfig::from_args();            // --url/--ps, --clients 200, --ramp 20, ...
//!     let report = space3d_server::loadtest::run(cfg, arena::protocol, |i| arena::WanderBot::new(i as u64)).unwrap();
//!     println!("{}", serde_json::to_string_pretty(&report).unwrap());
//!     std::process::exit(if report.slo_passed { 0 } else { 1 });
//! }
//! ```
//!
//! Report: connect success + handshake p50/p99, RTT distribution, snapshot rate received,
//! down/up bytes/s per client, rollbacks/s, disconnect reasons, and the server tick p99 from
//! the `/metrics` `space3d_tick_seconds` histogram (scraped before/after, deltas only). SLO
//! gates → `slo_passed`. Nightly CI, not `cargo test` (the in-repo e2e test runs a tiny one).
//!
//! Real time drives everything here (it measures a real deployment); the run is bounded by
//! `ramp + duration + 10 s`.

use space3d_core::App;
use space3d_replication::{NetInput, bots::Bot};
pub use space3d_server_load::{
    LoadTarget, LoadTestConfig, LoadTestReport, ServerSample, Slo, histogram_quantile, metric_value, parse_histogram,
};

/// Run a load test (blocking; for binaries and tests only): ramps `config.clients` bots at
/// `ramp_per_sec`, keeps them playing for `duration`, then disconnects them and reports.
pub fn run<I, B>(
    config: LoadTestConfig,
    protocol: fn(&mut App),
    make_bot: impl Fn(usize) -> B + Send + Sync + 'static,
) -> Result<LoadTestReport, crate::ServerError>
where
    I: NetInput,
    B: Bot<I>,
{
    let rep = space3d_server_load::run(config, protocol, make_bot).map_err(crate::ServerError::Other)?;
    tracing::info!(
        connected = rep.connected,
        attempted = rep.attempted,
        slo_passed = rep.slo_passed,
        "load test finished"
    );
    Ok(rep)
}
