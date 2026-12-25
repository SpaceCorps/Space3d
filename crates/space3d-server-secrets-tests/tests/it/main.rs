//! The fleet token guards `/internal/v1/*`, and those routes are on the player service's public port.

use space3d_server::config::{ConfigError, Env, Role, ServerConfig};
use space3d_server::security::{DEV_FLEET_TOKEN, Secrets};

const KEYS: &str = "k1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
const TOKEN: &str = "0123456789abcdef0123456789abcdef";

fn load(env: Env, role: Role, fleet: Option<&str>) -> Result<Secrets, ConfigError> {
    let config = ServerConfig {
        env,
        role,
        ..ServerConfig::default()
    };
    Secrets::load(&config, &|name| match name {
        "SPACE3D_KEYS" => Some(KEYS.to_owned()),
        "SPACE3D_ADMIN_TOKENS" => Some(TOKEN.to_owned()),
        "SPACE3D_FLEET_TOKEN" => fleet.map(str::to_owned),
        _ => None,
    })
}

#[test]
fn all_in_one_without_a_token_makes_one_nobody_knows() {
    for env in [Env::Dev, Env::Production] {
        let first = load(env, Role::AllInOne, None)
            .expect("starts without a token")
            .fleet_token;
        let second = load(env, Role::AllInOne, None)
            .expect("starts without a token")
            .fleet_token;
        assert_ne!(first, DEV_FLEET_TOKEN, "{env:?}");
        assert_ne!(first, second, "{env:?}");
        assert!(first.len() >= 32, "{env:?}");
    }
}

#[test]
fn production_checks_a_set_token_in_every_role() {
    for role in [Role::AllInOne, Role::PlayerService, Role::GameServer] {
        for weak in [DEV_FLEET_TOKEN, "short", "REPLACE-WITH-24-RANDOM-BYTES-AS-HEX"] {
            assert!(
                load(Env::Production, role, Some(weak)).is_err(),
                "{role:?} accepts {weak}"
            );
        }
        let secrets = load(Env::Production, role, Some(TOKEN)).expect("a strong token");
        assert_eq!(secrets.fleet_token, TOKEN, "{role:?}");
    }
}

#[test]
fn split_roles_need_a_token_in_production_and_share_the_dev_one() {
    for role in [Role::PlayerService, Role::GameServer] {
        assert!(
            matches!(load(Env::Production, role, None), Err(ConfigError::MissingSecret(_))),
            "{role:?}"
        );
        let secrets = load(Env::Dev, role, None).expect("dev starts without a token");
        assert_eq!(secrets.fleet_token, DEV_FLEET_TOKEN, "{role:?}");
    }
}
