//! What `Space3d.Server` refuses, and warns about, before it starts.
#![cfg(not(target_arch = "wasm32"))]

use space3d_dotnet_server::{DEFAULTS, check_deployment};
use space3d_server::ServerConfig;

/// The built-in settings of `Space3d.Server` under these `SPACE3D__...` variables.
fn check(vars: &[(&str, &str)]) -> Result<Vec<String>, String> {
    let vars = vars.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned()));
    let config = ServerConfig::load_layered(Some(DEFAULTS), None, vars).expect("a config the engine takes");
    check_deployment(&config)
}

const PRODUCTION: (&str, &str) = ("SPACE3D__ENV", "production");
const NO_DEV_AUTH: (&str, &str) = ("SPACE3D__GAME__ALLOW_DEV_AUTH", "false");

#[test]
fn a_listener_that_others_reach_needs_production() {
    assert_eq!(check(&[]), Ok(Vec::new()), "as shipped");
    for (key, name) in [
        ("SPACE3D__GAME__BIND", "game.bind"),
        ("SPACE3D__PLAYER_SERVICE__BIND", "player_service.bind"),
    ] {
        let why = check(&[NO_DEV_AUTH, (key, "0.0.0.0:7777")]).expect_err(name);
        assert!(
            why.starts_with(name) && why.contains("SPACE3D__ENV=production"),
            "{why}"
        );
    }
    // Only what the role runs is looked at.
    let service = [
        NO_DEV_AUTH,
        ("SPACE3D__ROLE", "player-service"),
        ("SPACE3D__GAME__BIND", "0.0.0.0:7777"),
    ];
    assert_eq!(check(&service), Ok(Vec::new()));
}

#[test]
fn production_says_what_players_elsewhere_would_miss() {
    let open = [PRODUCTION, NO_DEV_AUTH, ("SPACE3D__GAME__BIND", "0.0.0.0:7777")];
    let warnings = check(&open).expect("production listens anywhere");
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(warnings[0].contains("SPACE3D__GAME__PUBLIC_URL"), "{warnings:?}");
    assert!(warnings[1].contains("TRUSTED_PROXIES"), "{warnings:?}");
    let proxied = [
        PRODUCTION,
        NO_DEV_AUTH,
        ("SPACE3D__GAME__PUBLIC_URL", "wss://game.example.com/play"),
        ("SPACE3D__SECURITY__TRUSTED_PROXIES", r#"["172.16.0.0/12"]"#),
    ];
    assert_eq!(check(&proxied), Ok(Vec::new()));
    let mut plain = proxied;
    plain[2].1 = "ws://game.example.com/play";
    let warnings = check(&plain).expect("a warning, not a refusal");
    assert!(
        warnings.len() == 1 && warnings[0].contains("not encrypted"),
        "{warnings:?}"
    );
}

#[test]
fn a_developing_server_behind_a_proxy_does_not_take_names_alone() {
    let proxied = ("SPACE3D__GAME__PUBLIC_URL", "wss://game.example.com/play");
    let why = check(&[proxied]).expect_err("dev auth behind a proxy");
    assert!(
        why.contains("any name") && why.contains("SPACE3D__ENV=production") && why.contains("ALLOW_DEV_AUTH=false"),
        "{why}"
    );
    assert_eq!(check(&[proxied, NO_DEV_AUTH]), Ok(Vec::new()), "accounts only");
    // A named proxy is one too: without SPACE3D__GAME__PUBLIC_URL the public dev key would sign for anyone.
    let why = check(&[("SPACE3D__SECURITY__TRUSTED_PROXIES", r#"["127.0.0.1/32"]"#)]).expect_err("a proxy");
    assert!(
        why.contains("trusted_proxies") && why.contains("SPACE3D__ENV=production"),
        "{why}"
    );
    // The engine refuses dev auth in production, so the way there has both.
    assert!(why.contains("SPACE3D__GAME__ALLOW_DEV_AUTH=false"), "{why}");
}

#[test]
fn a_public_address_is_one_that_players_can_join() {
    for url in ["https://game.example.com/play", "game.example.com/play", ""] {
        let why = check(&[PRODUCTION, NO_DEV_AUTH, ("SPACE3D__GAME__PUBLIC_URL", url)]).expect_err(url);
        assert!(why.contains("wss://HOST/play"), "{why}");
    }
    let proxy = ("SPACE3D__SECURITY__TRUSTED_PROXIES", r#"["172.16.0.0/12"]"#);
    let pathless = ("SPACE3D__GAME__PUBLIC_URL", "wss://game.example.com");
    let warnings = check(&[PRODUCTION, NO_DEV_AUTH, proxy, pathless]).expect("a proxy may rewrite paths");
    assert!(
        warnings.len() == 1 && warnings[0].contains("game.path = /play"),
        "{warnings:?}"
    );
}
