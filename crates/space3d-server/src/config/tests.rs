use super::*;

fn env(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
}

#[test]
fn durations_and_bytes() {
    assert_eq!(parse_duration("250ms").unwrap(), Duration::from_millis(250));
    assert_eq!(parse_duration("30s").unwrap(), Duration::from_secs(30));
    assert_eq!(parse_duration("15m").unwrap(), Duration::from_secs(900));
    assert_eq!(parse_duration("24h").unwrap(), Duration::from_secs(86_400));
    assert_eq!(parse_duration("30d").unwrap(), Duration::from_secs(30 * 86_400));
    assert_eq!(parse_duration("1.5s").unwrap(), Duration::from_millis(1500));
    assert_eq!(parse_duration("0").unwrap(), Duration::ZERO);
    assert!(parse_duration("5").is_err());
    assert!(parse_duration("5 parsecs").is_err());
    assert!(parse_duration("-1s").is_err());
    for d in [
        Duration::from_millis(250),
        Duration::from_secs(90),
        Duration::from_secs(3600),
        Duration::from_secs(30 * 86_400),
        Duration::from_micros(5),
    ] {
        assert_eq!(parse_duration(&format_duration(d)).unwrap(), d);
    }
    assert_eq!(format_duration(Duration::from_secs(900)), "15m");
    assert_eq!(parse_bytes("16KiB").unwrap(), 16 * 1024);
    assert_eq!(parse_bytes("1MiB").unwrap(), 1 << 20);
    assert_eq!(parse_bytes("64KB").unwrap(), 64_000);
    assert_eq!(parse_bytes("1024").unwrap(), 1024);
    assert!(parse_bytes("lots").is_err());
    assert!(parse_bytes("99999999999999999999GiB").is_err());
}

#[test]
fn layered_defaults_merge_under_file_and_env() {
    let defaults = "role = \"all-in-one\"\n[game]\nbind = \"127.0.0.1:7000\"\nallow_dev_auth = true\n\
                    [limits]\nmax_connections_per_ip = 64\n";
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("server.toml");
    std::fs::write(&file, "[game]\ntick_hz = 30.0\n").unwrap();
    let cfg = ServerConfig::load_layered(
        Some(defaults),
        Some(&file),
        env(&[("SPACE3D__LIMITS__MAX_CONNECTIONS_PER_IP", "128")]),
    )
    .unwrap();
    // Defaults survive where the file is silent (tables merge key by key).
    assert_eq!(cfg.game.bind, "127.0.0.1:7000".parse().unwrap());
    assert!(cfg.game.allow_dev_auth);
    assert_eq!(cfg.game.tick_hz, 30.0, "file over defaults");
    assert_eq!(cfg.limits.max_connections_per_ip, 128, "env over defaults");
    let plain = ServerConfig::load_layered(Some(defaults), None, Vec::new()).unwrap();
    assert_eq!(plain.game.tick_hz, 60.0);
    assert!(ServerConfig::load_layered(Some("[game"), None, Vec::new()).is_err());
}

#[test]
fn example_config_parses_and_validates() {
    let cfg = ServerConfig::load(None, Vec::new()).unwrap();
    assert_eq!(cfg, {
        let mut d = ServerConfig::default();
        d.finish_expansion();
        d
    });
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.toml");
    std::fs::write(&path, ServerConfig::example_toml()).unwrap();
    let cfg = ServerConfig::load(Some(&path), env(&[("HOSTNAME", "gs-7")])).unwrap();
    assert_eq!(cfg.server_id, "gs-7");
    assert_eq!(cfg.matchmaking.queues.len(), 1);
    assert_eq!(cfg.matchmaking.queues[0].max_wait, Duration::from_secs(90));
    assert_eq!(cfg.limits.max_message_bytes, 16 * 1024);
    // Round trip through the redacted rendering.
    let again = ServerConfig::from_toml_str(&cfg.redacted_toml()).unwrap();
    assert_eq!(again, cfg);
}

#[test]
fn overlay_precedence_file_then_env() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("server.toml");
    std::fs::write(
        &path,
        "role = \"game-server\"\nserver_id = \"from-file\"\n[game]\ntick_hz = 30.0\nbind = \"127.0.0.1:7000\"\n\
         public_url = \"wss://{server_id}.play.example.com/play\"\n",
    )
    .unwrap();
    let cfg = ServerConfig::load(
        Some(&path),
        env(&[
            ("SPACE3D__SERVER_ID", "gs-${POD_INDEX}"),
            ("POD_INDEX", "3"),
            ("SPACE3D__GAME__TICK_HZ", "128"),
            (
                "SPACE3D__GAME__ALLOWED_ORIGINS",
                "[\"https://a.example\", \"https://b.example\"]",
            ),
            ("SPACE3D__GAME__ALLOW_DEV_AUTH", "true"),
            ("SPACE3D__PERSISTENCE__CHECKPOINT_INTERVAL", "5s"),
            ("SPACE3D__LIMITS__MAX_MESSAGE_BYTES", "32KiB"),
            ("SPACE3D_KEYS", "not-an-overlay"),
            ("OTHER__X", "1"),
        ]),
    )
    .unwrap();
    assert_eq!(cfg.role, Role::GameServer);
    assert_eq!(cfg.server_id, "gs-3");
    assert_eq!(cfg.game.tick_hz, 128.0);
    assert_eq!(cfg.game.bind, "127.0.0.1:7000".parse().unwrap());
    assert_eq!(cfg.game.allowed_origins.len(), 2);
    assert!(cfg.game.allow_dev_auth);
    assert_eq!(cfg.game.public_url, "wss://gs-3.play.example.com/play");
    assert_eq!(cfg.persistence.checkpoint_interval, Duration::from_secs(5));
    assert_eq!(cfg.limits.max_message_bytes, 32 * 1024);
}

#[test]
fn env_expansion_defaults() {
    let lookup = |n: &str| (n == "A").then(|| "x".to_owned());
    assert_eq!(expand_env("${A}-${B:-dflt}-${C}", &lookup), "x-dflt-");
    assert_eq!(expand_env("no vars", &lookup), "no vars");
    assert_eq!(expand_env("broken ${A", &lookup), "broken ${A");
}

#[test]
fn validation_rejects_bad_values() {
    let ok = ServerConfig::default();
    ok.validate().unwrap();
    let mut c = ok.clone();
    c.game.allow_dev_auth = true; // default bind is 0.0.0.0
    assert!(matches!(c.validate(), Err(ConfigError::Invalid { key, .. }) if key == "game.allow_dev_auth"));
    c.game.bind = "127.0.0.1:7777".parse().unwrap();
    c.validate().unwrap();
    c.env = Env::Production;
    assert!(c.validate().is_err());
    let mut c = ok.clone();
    c.game.tick_hz = 0.0;
    assert!(c.validate().is_err());
    // Clients get the rate as an integer: fractional rates would mispredict.
    for hz in [20.4, 29.6, 62.5] {
        c.game.tick_hz = hz;
        assert!(
            matches!(c.validate(), Err(ConfigError::Invalid { key, .. }) if key == "game.tick_hz"),
            "{hz} Hz accepted"
        );
    }
    c.game.tick_hz = 30.0;
    c.validate().unwrap();
    let mut c = ok.clone();
    c.fleet.heartbeat = Duration::from_secs(20);
    assert!(c.validate().is_err());
    let mut c = ok.clone();
    c.security.trusted_proxies = vec!["10.0.0.0/33".into()];
    assert!(c.validate().is_err());
    let mut c = ok.clone();
    c.matchmaking.queues = vec![QueueConfig::default(), QueueConfig::default()];
    assert!(c.validate().is_err());
    let mut c = ok.clone();
    c.server_id = "bad id".into();
    assert!(c.validate().is_err());
}

#[test]
fn bad_file_errors() {
    let err = ServerConfig::load(Some(Path::new("/definitely/not/here.toml")), Vec::new()).unwrap_err();
    assert!(matches!(err, ConfigError::Io { .. }));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("bad.toml");
    std::fs::write(&path, "[game\n").unwrap();
    assert!(matches!(
        ServerConfig::load(Some(&path), Vec::new()),
        Err(ConfigError::Parse(_))
    ));
    std::fs::write(&path, "[game]\ntick_hz = \"fast\"\n").unwrap();
    assert!(matches!(
        ServerConfig::load(Some(&path), Vec::new()),
        Err(ConfigError::Parse(_))
    ));
}
