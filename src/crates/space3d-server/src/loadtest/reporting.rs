//! Metrics scraping and service-level objective calculations.

use super::{BotResult, LoadTestConfig, LoadTestReport, ServerSample};
use space3d_net::Http;
use std::collections::BTreeMap;
use std::time::Instant;

// ---- metrics scraping ----------------------------------------------------------------------

/// Parse the cumulative buckets `(le, count)` of histogram `name` from Prometheus text (label
/// sets are summed per `le`).
pub fn parse_histogram(text: &str, name: &str) -> Vec<(f64, u64)> {
    let prefix = format!("{name}_bucket");
    let mut buckets: BTreeMap<u64, (f64, u64)> = BTreeMap::new();
    for line in text.lines() {
        let Some(rest) = line.strip_prefix(&prefix) else {
            continue;
        };
        let Some(le_at) = rest.find("le=\"") else { continue };
        let le_str = &rest[le_at + 4..];
        let Some(end) = le_str.find('"') else { continue };
        let le = match &le_str[..end] {
            "+Inf" => f64::INFINITY,
            v => match v.parse::<f64>() {
                Ok(v) => v,
                Err(_) => continue,
            },
        };
        let Some(count) = rest.rsplit(' ').next().and_then(|v| v.trim().parse::<f64>().ok()) else {
            continue;
        };
        let e = buckets.entry(le.to_bits()).or_insert((le, 0));
        e.1 += count as u64;
    }
    let mut v: Vec<(f64, u64)> = buckets.into_values().collect();
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    v
}

/// Upper bound of the `q` quantile of the observations made between two scrapes of the same
/// histogram (`None` without observations; `+Inf` if it falls in the overflow bucket).
pub fn histogram_quantile(before: &[(f64, u64)], after: &[(f64, u64)], q: f64) -> Option<f64> {
    let delta: Vec<(f64, u64)> = after
        .iter()
        .map(|(le, n)| {
            let prev = before.iter().find(|(l, _)| l == le).map_or(0, |(_, p)| *p);
            (*le, n.saturating_sub(prev))
        })
        .collect();
    let total = delta.last()?.1;
    if total == 0 {
        return None;
    }
    let rank = (q.clamp(0.0, 1.0) * total as f64).ceil() as u64;
    delta.iter().find(|(_, n)| *n >= rank.max(1)).map(|(le, _)| *le)
}

pub(super) fn scrape(http: &Http, url: &str) -> Option<(String, Instant)> {
    let res = http.get(url).block()?.ok()?;
    res.is_success().then(|| (res.text(), Instant::now()))
}

fn percentiles(mut v: Vec<f64>) -> (f64, f64) {
    if v.is_empty() {
        return (0.0, 0.0);
    }
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((q * v.len() as f64).ceil() as usize).clamp(1, v.len()) - 1];
    (at(0.5), at(0.99))
}

/// Aggregate per-bot results and evaluate the SLOs.
pub(super) fn report(config: &LoadTestConfig, results: &[BotResult], server: Option<ServerSample>) -> LoadTestReport {
    let tick_p99_ms = server.as_ref().and_then(|s| s.tick_p99_ms);
    let attempted = results.iter().filter(|r| r.attempted).count();
    let connected: Vec<&BotResult> = results.iter().filter(|r| r.connected).collect();
    let per_sec = |bytes: u64, secs: f64| if secs > 0.0 { bytes as f64 / secs } else { 0.0 };
    let live: Vec<&&BotResult> = connected.iter().filter(|r| r.connected_secs >= 1.0).collect();
    let nominal_snapshot_hz = config.tick_hz / 2.0;
    let snapshot_rate = if live.is_empty() {
        0.0
    } else {
        live.iter()
            .map(|r| r.snapshots as f64 / r.connected_secs / nominal_snapshot_hz)
            .sum::<f64>()
            / live.len() as f64
    };
    let total_secs: f64 = live.iter().map(|r| r.connected_secs).sum();
    let mut disconnects: BTreeMap<String, u32> = BTreeMap::new();
    for r in results {
        for d in &r.disconnects {
            *disconnects.entry(d.clone()).or_insert(0) += 1;
        }
    }
    let unexpected: u32 = disconnects
        .iter()
        .filter(|(k, _)| !k.contains("Leave"))
        .map(|(_, n)| *n)
        .sum();
    let mut rep = LoadTestReport {
        connected: connected.len(),
        attempted,
        handshake_ms: percentiles(connected.iter().filter_map(|r| r.handshake_ms).collect()),
        rtt_ms: percentiles(connected.iter().flat_map(|r| r.rtt_ms.iter().copied()).collect()),
        down_bytes_per_sec: percentiles(live.iter().map(|r| per_sec(r.down_bytes, r.connected_secs)).collect()),
        up_bytes_per_sec: percentiles(live.iter().map(|r| per_sec(r.up_bytes, r.connected_secs)).collect()),
        snapshot_rate,
        rollbacks_per_sec: if total_secs > 0.0 {
            live.iter().map(|r| r.rollbacks as f64).sum::<f64>() / total_secs
        } else {
            0.0
        },
        disconnects,
        server_tick_p99_ms: tick_p99_ms,
        server,
        slo_passed: false,
    };
    let slo = &config.slo;
    let connect_ok = attempted > 0 && rep.connected as f64 >= slo.connect_success * config.clients as f64 - 1e-9;
    let tick_ok = match (slo.tick_p99_ms, rep.server_tick_p99_ms) {
        (Some(limit), Some(p99)) => p99 <= limit,
        (Some(_), None) => config.metrics_url.is_none(),
        (None, _) => true,
    };
    rep.slo_passed =
        connect_ok && tick_ok && rep.snapshot_rate >= slo.snapshot_rate && unexpected <= slo.max_unexpected_disconnects;
    rep
}
