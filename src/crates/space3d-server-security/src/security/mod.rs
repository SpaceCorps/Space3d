//! Security building blocks: signed tokens, passwords, rate limits, bans, client-IP resolution.

// Preserve existing per-module log filters for the server's configuration warnings.
const LOG_TARGET: &str = "space3d_server::security";

pub mod bans;
pub mod netaddr;
#[cfg(feature = "password-auth")]
pub mod password;
pub mod ratelimit;
pub mod token;

/// Fill `buf` from the OS CSPRNG (`getrandom`). Panics only if the OS has no entropy source.
pub fn random_bytes<const N: usize>() -> [u8; N] {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).expect("OS random source unavailable");
    buf
}

/// Constant-time equality for secrets (bearer tokens, hashes).
pub fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    space3d_replication::server::handshake::ct_eq(a, b)
}

use crate::config::{ConfigError, Env, Role, ServerConfig};
use std::sync::Arc;
use token::KeyRing;

/// Fleet token of the split roles in `env = "dev"` (refused in production).
pub const DEV_FLEET_TOKEN: &str = "space3d-dev-fleet-token";

/// Whether anyone beyond this machine can reach the server: a role listens on an address other
/// than loopback, or the address clients are sent to is not this machine (a proxy in front).
fn reachable_from_elsewhere(config: &ServerConfig) -> bool {
    let listens_outside = (config.runs_player_service() && !config.player_service.bind.ip().is_loopback())
        || (config.runs_game_server() && !config.game.bind.ip().is_loopback());
    listens_outside || (config.runs_game_server() && !is_this_machine(&config.game.public_url))
}

/// Whether the host of `url` is `localhost` or a loopback address. Anything unreadable is not.
fn is_this_machine(url: &str) -> bool {
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
    let host = match host_port.strip_prefix('[') {
        Some(v6) => v6.split(']').next().unwrap_or_default(),
        None => host_port.split(':').next().unwrap_or_default(),
    };
    host.eq_ignore_ascii_case("localhost") || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

/// Text a value copied from a template still carries (`deploy/k8s/secret.example.yaml` says
/// `REPLACE-WITH-...`), compared case-insensitively. Random hex / base64 tokens cannot contain
/// them (the `-` and `_` are not in hex, and `-` is not in standard base64).
const PLACEHOLDER_MARKERS: &[&str] = &["replace-with", "replace_with", "change-me", "changeme"];

/// Whether `token` is a placeholder someone forgot to replace.
fn is_placeholder(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    PLACEHOLDER_MARKERS.iter().any(|m| lower.contains(m))
}

/// 32 random bytes as text: a token nobody else knows.
fn random_token() -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(random_bytes::<32>())
}

/// Secrets resolved from env vars / files named by `[security]` (never from the config file).
#[derive(Clone)]
pub struct Secrets {
    /// Token signing / verification keys.
    pub keys: Arc<KeyRing>,
    /// Fleet bearer token (game server ↔ player service).
    pub fleet_token: String,
    /// Admin bearer tokens (plain; hashed by the admin router).
    pub admin_tokens: Vec<String>,
}

impl std::fmt::Debug for Secrets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Secrets")
            .field("kids", &self.keys.kids())
            .field("fleet_token", &"<redacted>")
            .field("admin_tokens", &self.admin_tokens.len())
            .finish()
    }
}

fn read_secret_file(path: &std::path::Path, key: &str) -> Result<String, ConfigError> {
    std::fs::read_to_string(path)
        .map(|s| s.trim().to_owned())
        .map_err(|e| ConfigError::Invalid {
            key: key.to_owned(),
            message: format!("{}: {e}", path.display()),
        })
}

impl Secrets {
    /// Resolve secrets for `config` using `env` for variable lookups. The public dev values are
    /// used (with a warning) only in `env = "dev"` on a server nothing outside this machine can
    /// reach: every listener on loopback and `game.public_url` on this machine. Any other server
    /// refuses them; all-in-one then makes random keys for the run. `env = "production"` also
    /// refuses missing, short or template-placeholder (`REPLACE-WITH-...`) secrets.
    /// All-in-one with no fleet token set gets a random one, in every env.
    pub fn load(config: &ServerConfig, env: &dyn Fn(&str) -> Option<String>) -> Result<Self, ConfigError> {
        let s = &config.security;
        let prod = config.env == Env::Production;
        let public_dev_values_allowed = !prod && !reachable_from_elsewhere(config);
        let invalid = |key: &str, message: String| ConfigError::Invalid {
            key: key.to_owned(),
            message,
        };
        let fleet_token = match &s.fleet_token_file {
            Some(path) => Some(read_secret_file(path, "security.fleet_token_file")?),
            None => env(&s.fleet_token_env)
                .map(|v| v.trim().to_owned())
                .filter(|v| !v.is_empty()),
        };
        let keys = if let Some(path) = &s.keys_file {
            KeyRing::from_toml_file(&s.signing_kid, path).map_err(|e| invalid("security.keys_file", e))?
        } else if let Some(spec) = env(&s.keys_env).filter(|v| !v.trim().is_empty()) {
            KeyRing::from_spec(&s.signing_kid, &spec).map_err(|e| invalid("security.keys_env", e))?
        } else if public_dev_values_allowed {
            tracing::warn!(target: LOG_TARGET, "no signing keys configured: using the PUBLIC dev key ring (dev only)");
            KeyRing::dev_default()
        } else if !prod && config.role == Role::AllInOne && fleet_token.is_none() {
            // Nothing else has to know the keys of a process that is the whole server.
            tracing::warn!(target: LOG_TARGET,
                "no signing keys configured on a server others can reach: made random ones for this run \
                 (set {} to keep players signed in across restarts)",
                s.keys_env
            );
            KeyRing::ephemeral()
        } else {
            return Err(ConfigError::MissingSecret(format!(
                "signing keys (set {} or security.keys_file)",
                s.keys_env
            )));
        };
        if !public_dev_values_allowed && keys.uses_dev_key() {
            return Err(invalid(
                "security.keys_env",
                "the public dev key is only allowed in env = \"dev\" on a server only this machine can reach".into(),
            ));
        }
        let fleet_token = match fleet_token {
            Some(t) => t,
            // All-in-one: the player service and the game server are this one process and talk in
            // memory, so nothing outside needs a token. `/internal/v1/*` is on the public port all
            // the same, and a random token keeps it shut.
            None if config.role == Role::AllInOne => random_token(),
            None if public_dev_values_allowed => {
                tracing::warn!(target: LOG_TARGET, "no fleet token configured: using the PUBLIC dev fleet token (dev only)");
                DEV_FLEET_TOKEN.to_owned()
            }
            None => {
                return Err(ConfigError::MissingSecret(format!(
                    "fleet token (set {} or security.fleet_token_file)",
                    s.fleet_token_env
                )));
            }
        };
        if !prod && !public_dev_values_allowed && fleet_token == DEV_FLEET_TOKEN {
            return Err(invalid(
                "security.fleet_token_env",
                "the dev fleet token is public: set your own on a server others can reach".into(),
            ));
        }
        if prod && (fleet_token.len() < 16 || fleet_token == DEV_FLEET_TOKEN) {
            return Err(invalid(
                "security.fleet_token_env",
                "fleet token must be ≥ 16 characters and not the dev default".into(),
            ));
        }
        if prod && is_placeholder(&fleet_token) {
            return Err(invalid(
                "security.fleet_token_env",
                "fleet token is still the placeholder from the secret template: generate a random one".into(),
            ));
        }
        let admin_raw = match &s.admin_token_file {
            Some(path) => Some(read_secret_file(path, "security.admin_token_file")?),
            None => env(&s.admin_token_env),
        };
        let admin_tokens: Vec<String> = admin_raw
            .unwrap_or_default()
            .split(',')
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty())
            .collect();
        if prod && admin_tokens.is_empty() {
            return Err(ConfigError::MissingSecret(format!(
                "admin token ≥ 16 characters (set {} or security.admin_token_file)",
                s.admin_token_env
            )));
        }
        // Every accepted token must be strong: one short token next to a long one would
        // still open the admin API.
        if prod && admin_tokens.iter().any(|t| t.len() < 16) {
            return Err(invalid(
                "security.admin_token_env",
                "every admin token must be ≥ 16 characters in production".into(),
            ));
        }
        if prod && admin_tokens.iter().any(|t| is_placeholder(t)) {
            return Err(invalid(
                "security.admin_token_env",
                "an admin token is still the placeholder from the secret template: generate a random one".into(),
            ));
        }
        Ok(Self {
            keys: Arc::new(keys),
            fleet_token,
            admin_tokens,
        })
    }

    /// Fixed secrets for tests (random keys, given tokens).
    pub fn for_tests(fleet_token: &str, admin_tokens: &[&str]) -> Self {
        Self {
            keys: Arc::new(KeyRing::ephemeral()),
            fleet_token: fleet_token.to_owned(),
            admin_tokens: admin_tokens.iter().map(|t| (*t).to_owned()).collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).to_owned())
    }

    #[test]
    fn dev_falls_back_production_refuses() {
        let cfg = ServerConfig::default();
        let s = Secrets::load(&cfg, &env_of(&[])).unwrap();
        assert!(!s.keys.uses_dev_key(), "the default binds are public");
        assert_ne!(s.fleet_token, DEV_FLEET_TOKEN, "all-in-one gets a random one");
        assert!(s.admin_tokens.is_empty());
        let mut prod = cfg.clone();
        prod.env = Env::Production;
        prod.role = Role::GameServer;
        assert!(matches!(
            Secrets::load(&prod, &env_of(&[])),
            Err(ConfigError::MissingSecret(_))
        ));
        let key = "k1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE=";
        assert!(
            Secrets::load(
                &prod,
                &env_of(&[
                    ("SPACE3D_KEYS", "k1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE="),
                    ("SPACE3D_FLEET_TOKEN", "a-long-fleet-token-123"),
                    ("SPACE3D_ADMIN_TOKENS", "abc, a-long-admin-token-xyz"),
                ]),
            )
            .is_err(),
            "a short admin token next to a long one is refused in production"
        );
        let ok = Secrets::load(
            &prod,
            &env_of(&[
                ("SPACE3D_KEYS", "k1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE="),
                ("SPACE3D_FLEET_TOKEN", "a-long-fleet-token-123"),
                (
                    "SPACE3D_ADMIN_TOKENS",
                    "another-long-admin-token, a-long-admin-token-xyz",
                ),
            ]),
        )
        .unwrap();
        let _ = key;
        assert_eq!(ok.admin_tokens.len(), 2);
        assert!(!ok.keys.uses_dev_key());
        assert!(format!("{ok:?}").contains("redacted"));
        assert!(
            Secrets::load(
                &prod,
                &env_of(&[
                    ("SPACE3D_KEYS", "k1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE="),
                    ("SPACE3D_FLEET_TOKEN", "space3d-dev-fleet-token"),
                    ("SPACE3D_ADMIN_TOKENS", "a-long-admin-token-xyz"),
                ]),
            )
            .is_err(),
            "dev fleet token refused in production"
        );
    }

    /// Regression: the secret template's placeholders (`REPLACE-WITH-24-RANDOM-BYTES-AS-HEX`, 35
    /// characters) are longer than the 16-character minimum, so an operator who replaced only the
    /// signing key ran production with publicly known fleet and admin tokens.
    #[test]
    fn production_refuses_the_secret_templates_placeholder_tokens() {
        let prod = ServerConfig {
            env: Env::Production,
            role: Role::GameServer,
            ..ServerConfig::default()
        };
        let load = |fleet: &str, admin: &str| {
            let vars = [
                ("SPACE3D_KEYS", "k1:AQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQE="),
                ("SPACE3D_FLEET_TOKEN", fleet),
                ("SPACE3D_ADMIN_TOKENS", admin),
            ];
            Secrets::load(&prod, &|k| {
                vars.iter().find(|(n, _)| *n == k).map(|(_, v)| (*v).to_owned())
            })
        };
        const REAL: &str = "0123456789abcdef0123456789abcdef";
        const PLACEHOLDER: &str = "REPLACE-WITH-24-RANDOM-BYTES-AS-HEX";
        load(REAL, REAL).expect("real tokens are accepted");
        for (fleet, admin, which) in [
            (PLACEHOLDER, REAL, "fleet"),
            (REAL, PLACEHOLDER, "admin"),
            (
                REAL,
                "0123456789abcdef0123456789abcdef, replace-with-a-token-of-your-own",
                "second admin",
            ),
            ("please_Change-Me_before_use_1", REAL, "fleet, other spelling"),
        ] {
            let err = load(fleet, admin).expect_err(which).to_string();
            assert!(err.contains("placeholder"), "{which}: {err}");
        }
        // Not a production check: dev keeps running with whatever it is given.
        let mut dev = ServerConfig::default();
        dev.game.bind = "127.0.0.1:7777".parse().unwrap();
        dev.player_service.bind = dev.game.bind;
        let env = env_of(&[("SPACE3D_FLEET_TOKEN", PLACEHOLDER)]);
        Secrets::load(&dev, &env).expect("dev is not affected");
        // The placeholder key of the template is not valid base64.
        let key = env_of(&[
            ("SPACE3D_KEYS", "k1:REPLACE-WITH-BASE64-OF-32-RANDOM-BYTES"),
            ("SPACE3D_FLEET_TOKEN", REAL),
            ("SPACE3D_ADMIN_TOKENS", REAL),
        ]);
        assert!(Secrets::load(&prod, &key).is_err());
        // A random token never trips the check.
        assert!(!is_placeholder(REAL));
        assert!(!is_placeholder("Zm9vYmFyYmF6cXV4MTIzNDU2Nzg5MGFiY2RlZg=="));
    }
}
