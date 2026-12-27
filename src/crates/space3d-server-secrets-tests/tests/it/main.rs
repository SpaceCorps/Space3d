//! What a server signs with and accepts. `/v1` and `/internal/v1` are on the player service's
//! public port, so a server that other machines can reach must not use a value from the source.

use space3d_server_security::config::{ConfigError, Env, Role, ServerConfig};
use space3d_server_security::security::{DEV_FLEET_TOKEN, Secrets};

const KEYS: &str = "k1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
const TOKEN: &str = "0123456789abcdef0123456789abcdef";
/// The engine's public dev key, as a `SPACE3D_KEYS` value.
const DEV_KEY_SPEC: &str = "k1:c3BhY2UzZC1kZXYta2V5LU5PVC1GT1ItUFJPRCEhISE=";

/// A server only this machine can reach.
fn local(env: Env, role: Role) -> ServerConfig {
    let mut config = open(env, role);
    config.game.bind = "127.0.0.1:7777".parse().unwrap();
    config.player_service.bind = config.game.bind;
    config
}

/// A server with the default binds (all interfaces).
fn open(env: Env, role: Role) -> ServerConfig {
    ServerConfig {
        env,
        role,
        ..ServerConfig::default()
    }
}

fn load(config: &ServerConfig, keys: Option<&str>, fleet: Option<&str>) -> Result<Secrets, ConfigError> {
    Secrets::load(config, &|name| match name {
        "SPACE3D_KEYS" => keys.map(str::to_owned),
        "SPACE3D_FLEET_TOKEN" => fleet.map(str::to_owned),
        "SPACE3D_ADMIN_TOKENS" => Some(TOKEN.to_owned()),
        _ => None,
    })
}

const ROLES: [Role; 3] = [Role::AllInOne, Role::PlayerService, Role::GameServer];
const SPLIT: [Role; 2] = [Role::PlayerService, Role::GameServer];

#[test]
fn all_in_one_without_a_token_makes_one_nobody_knows() {
    for env in [Env::Dev, Env::Production] {
        let config = open(env, Role::AllInOne);
        let first = load(&config, Some(KEYS), None).expect("starts").fleet_token;
        let second = load(&config, Some(KEYS), None).expect("starts").fleet_token;
        assert_ne!(first, DEV_FLEET_TOKEN, "{env:?}");
        assert_ne!(first, second, "{env:?}");
        assert!(first.len() >= 32, "{env:?}");
    }
}

#[test]
fn production_checks_a_set_token_in_every_role() {
    for role in ROLES {
        let config = open(Env::Production, role);
        for weak in [DEV_FLEET_TOKEN, "short", "REPLACE-WITH-24-RANDOM-BYTES-AS-HEX"] {
            assert!(
                load(&config, Some(KEYS), Some(weak)).is_err(),
                "{role:?} accepts {weak}"
            );
        }
        let secrets = load(&config, Some(KEYS), Some(TOKEN)).expect("a strong token");
        assert_eq!(secrets.fleet_token, TOKEN, "{role:?}");
    }
}

#[test]
fn split_roles_need_a_token_in_production_even_on_loopback() {
    for role in SPLIT {
        assert!(
            matches!(
                load(&local(Env::Production, role), Some(KEYS), None),
                Err(ConfigError::MissingSecret(_))
            ),
            "{role:?}"
        );
    }
}

#[test]
fn a_dev_server_only_this_machine_reaches_uses_the_public_dev_values() {
    for role in ROLES {
        let secrets = load(&local(Env::Dev, role), None, None).expect("starts with nothing set");
        assert!(secrets.keys.uses_dev_key(), "{role:?}");
        if role != Role::AllInOne {
            assert_eq!(secrets.fleet_token, DEV_FLEET_TOKEN, "{role:?}");
        }
    }
}

#[test]
fn a_reachable_all_in_one_makes_its_own_keys() {
    let secrets = load(&open(Env::Dev, Role::AllInOne), None, None).expect("starts with nothing set");
    assert!(!secrets.keys.uses_dev_key());
}

#[test]
fn a_reachable_server_that_others_must_agree_with_needs_secrets() {
    let missing = |result: Result<Secrets, ConfigError>| matches!(result, Err(ConfigError::MissingSecret(_)));
    for role in SPLIT {
        let config = open(Env::Dev, role);
        assert!(missing(load(&config, None, None)), "{role:?}: nothing set");
        assert!(missing(load(&config, None, Some(TOKEN))), "{role:?}: no keys");
        assert!(missing(load(&config, Some(KEYS), None)), "{role:?}: no token");
        load(&config, Some(KEYS), Some(TOKEN)).expect("both set");
    }
    // A fleet token means game servers elsewhere join, and they have to know the keys.
    let config = open(Env::Dev, Role::AllInOne);
    assert!(missing(load(&config, None, Some(TOKEN))));
    load(&config, Some(KEYS), Some(TOKEN)).expect("both set");
}

#[test]
fn the_public_dev_values_are_refused_when_set_on_a_reachable_server() {
    for role in ROLES {
        let config = open(Env::Dev, role);
        assert!(
            load(&config, Some(DEV_KEY_SPEC), Some(TOKEN)).is_err(),
            "{role:?}: dev key"
        );
        assert!(
            load(&config, Some(KEYS), Some(DEV_FLEET_TOKEN)).is_err(),
            "{role:?}: dev token"
        );
        load(&local(Env::Dev, role), Some(DEV_KEY_SPEC), Some(DEV_FLEET_TOKEN)).expect("loopback");
    }
}

#[test]
fn a_public_url_elsewhere_counts_as_reachable() {
    // A proxy on this machine forwards to the loopback listeners.
    let with_url = |url: &str| {
        let mut config = local(Env::Dev, Role::AllInOne);
        config.game.public_url = url.to_owned();
        load(&config, None, None)
            .expect("all-in-one starts")
            .keys
            .uses_dev_key()
    };
    for url in [
        "ws://127.0.0.1:7777/play",
        "ws://localhost:7777/play",
        "ws://[::1]:7777/play",
    ] {
        assert!(with_url(url), "{url} is this machine");
    }
    for url in [
        "wss://game.example.com/play",
        "ws://192.168.1.5:7777/play",
        "wss://localhost.example.com/play",
        "wss://127.0.0.1@game.example.com/play",
    ] {
        assert!(!with_url(url), "{url} is not this machine");
    }
}
