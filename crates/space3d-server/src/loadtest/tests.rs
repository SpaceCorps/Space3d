use super::*;

#[test]
fn histogram_scrapes_and_quantiles() {
    let before = "# HELP space3d_tick_seconds Room tick duration.\n\
        space3d_tick_seconds_bucket{le=\"0.001\"} 10\n\
        space3d_tick_seconds_bucket{le=\"0.004\"} 10\n\
        space3d_tick_seconds_bucket{le=\"+Inf\"} 10\n\
        space3d_tick_seconds_sum 0.005\n";
    let after = "space3d_tick_seconds_bucket{le=\"0.001\"} 108\n\
        space3d_tick_seconds_bucket{le=\"0.004\"} 110\n\
        space3d_tick_seconds_bucket{le=\"+Inf\"} 110\n\
        other_bucket{le=\"0.001\"} 99\n";
    let b = parse_histogram(before, "space3d_tick_seconds");
    let a = parse_histogram(after, "space3d_tick_seconds");
    assert_eq!(b.len(), 3);
    assert_eq!(a[0], (0.001, 108));
    assert_eq!(histogram_quantile(&b, &a, 0.5), Some(0.001));
    assert_eq!(histogram_quantile(&b, &a, 0.99), Some(0.004));
    assert_eq!(histogram_quantile(&b, &b, 0.99), None);
}

#[test]
fn server_sample_from_two_scrapes() {
    let before = "space3d_tick_seconds_bucket{le=\"0.001\"} 10\n\
        space3d_tick_seconds_bucket{le=\"+Inf\"} 10\n\
        space3d_tick_seconds_sum 0.005\n\
        space3d_tick_seconds_count 10\n\
        space3d_bytes_total{dir=\"out\",channel=\"all\"} 1000\n\
        space3d_bytes_total{dir=\"in\",channel=\"all\"} 50\n\
        space3d_ticks_skipped_total 1\n";
    let after = "space3d_tick_seconds_bucket{le=\"0.001\"} 110\n\
        space3d_tick_seconds_bucket{le=\"+Inf\"} 110\n\
        space3d_tick_seconds_sum 0.055\n\
        space3d_tick_seconds_count 110\n\
        space3d_bytes_total{dir=\"out\",channel=\"all\"} 21000\n\
        space3d_bytes_total{dir=\"in\",channel=\"all\"} 2050\n\
        space3d_ticks_skipped_total 1\n\
        space3d_rooms{phase=\"running\"} 3\n\
        space3d_rooms{phase=\"closed\"} 1\n";
    assert_eq!(metric_value(after, "space3d_rooms", &[]), Some(4.0));
    assert_eq!(metric_value(after, "space3d_rooms", &[("phase", "running")]), Some(3.0));
    assert_eq!(metric_value(after, "space3d_nope", &[]), None);
    let s = server_sample(before, after, 2.0);
    assert_eq!(s.ticks, 100);
    assert!((s.tick_mean_ms.unwrap() - 0.5).abs() < 1e-9);
    assert_eq!(s.tick_p99_ms, Some(1.0));
    assert_eq!((s.ticks_skipped, s.rooms_running), (0, 3));
    assert_eq!((s.bytes_out_per_sec, s.bytes_in_per_sec), (10_000.0, 1_000.0));
}

#[test]
fn args_parse_into_targets_and_slos() {
    let c = LoadTestConfig::try_from_args([
        "lt",
        "--ps",
        "http://ps:8080",
        "--queue",
        "ffa",
        "--quick-play",
        "--clients",
        "50",
        "--metrics",
        "http://gs:9090/metrics",
    ])
    .unwrap();
    assert_eq!(
        c.target,
        LoadTarget::PlayerService {
            url: "http://ps:8080".into(),
            queue: "ffa".into(),
            quick_play: true
        }
    );
    assert_eq!(c.clients, 50);
    assert_eq!(c.slo.tick_p99_ms, Some(4.0));
    let d = LoadTestConfig::try_from_args(["lt", "--url", "ws://x/play"]).unwrap();
    assert_eq!(
        d.target,
        LoadTarget::DirectDev {
            url: "ws://x/play".into()
        }
    );
    assert!(LoadTestConfig::try_from_args(["lt", "--clients", "many"]).is_err());
}

#[test]
fn report_applies_the_slos() {
    let config = LoadTestConfig {
        clients: 2,
        tick_hz: 60.0,
        ..Default::default()
    };
    let good = BotResult {
        attempted: true,
        connected: true,
        handshake_ms: Some(20.0),
        rtt_ms: vec![10.0, 12.0],
        connected_secs: 10.0,
        down_bytes: 100_000,
        up_bytes: 50_000,
        snapshots: 300,
        rollbacks: 0,
        disconnects: vec![],
    };
    let rep = report(&config, &[good.clone(), good.clone()], None);
    assert!(rep.slo_passed, "{rep:?}");
    assert_eq!(rep.connected, 2);
    assert!((rep.snapshot_rate - 1.0).abs() < 1e-9);
    assert_eq!(rep.down_bytes_per_sec, (10_000.0, 10_000.0));
    let dropped = BotResult {
        disconnects: vec!["SlowConsumer".into()],
        ..good.clone()
    };
    assert!(!report(&config, &[good.clone(), dropped], None).slo_passed);
    let never = BotResult {
        attempted: true,
        ..Default::default()
    };
    assert!(!report(&config, &[good.clone(), never], None).slo_passed);
    let slow = LoadTestConfig {
        metrics_url: Some("http://x/metrics".into()),
        ..config.clone()
    };
    let tick = |ms: f64| {
        Some(ServerSample {
            tick_p99_ms: Some(ms),
            ..Default::default()
        })
    };
    assert!(!report(&slow, &[good.clone(), good.clone()], tick(9.0)).slo_passed);
    assert!(report(&slow, &[good.clone(), good], tick(2.0)).slo_passed);
}
