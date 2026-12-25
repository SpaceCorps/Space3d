//! What a server that other machines reach needs. As shipped, `Space3d.Server` is for developing: loopback, players
//! with only a name (dev auth) and, in `env = "dev"`, the public dev key.

use space3d_server::ServerConfig;
use space3d_server::config::Env;
use url::{Host, Url};

/// Refuses a server that listens beyond this machine without `env = "production"`. Else gives what looks wrong for
/// players, for the log.
pub fn check_deployment(config: &ServerConfig) -> Result<Vec<String>, String> {
    let listeners = [
        (config.runs_game_server(), "game.bind", config.game.bind),
        (
            config.runs_player_service(),
            "player_service.bind",
            config.player_service.bind,
        ),
    ];
    let url = &config.game.public_url;
    // Where the tickets of the player service send players.
    let elsewhere = config.runs_game_server() && !this_machine(url);
    let mut warnings = Vec::new();
    if config.env != Env::Production {
        if let Some((_, key, bind)) = listeners
            .iter()
            .find(|(runs, _, bind)| *runs && !bind.ip().is_loopback())
        {
            return Err(format!(
                "{key} = {bind} can be reached from other machines, and env = \"dev\" is for developing only: set \
                 SPACE3D__ENV=production (with SPACE3D_KEYS and SPACE3D_ADMIN_TOKENS), or listen on 127.0.0.1"
            ));
        }
        if elsewhere && config.game.allow_dev_auth {
            warnings.push(format!(
                "game.public_url = {url} is another machine, and whoever connects there joins with any name: for \
                 players elsewhere set env = \"production\""
            ));
        }
        return Ok(warnings);
    }
    if config.runs_game_server() {
        if !elsewhere {
            warnings.push(format!(
                "game.public_url = {url} sends players to this machine: players on other machines need \
                 SPACE3D__GAME__PUBLIC_URL=wss://HOST/play"
            ));
        } else if url.starts_with("ws://") {
            warnings.push(format!(
                "game.public_url = {url} is not encrypted: players of an https server take only wss:// rooms (TLS at \
                 a proxy)"
            ));
        }
    }
    if config.security.trusted_proxies.is_empty() {
        warnings.push(
            "security.trusted_proxies is empty: behind a proxy, all players share its address and the limits of one \
             address; set SPACE3D__SECURITY__TRUSTED_PROXIES to where the proxy connects from"
                .to_owned(),
        );
    }
    Ok(warnings)
}

/// Whether the host of `url` is this machine.
fn this_machine(url: &str) -> bool {
    match Url::parse(url).ok().as_ref().and_then(Url::host) {
        Some(Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    }
}
