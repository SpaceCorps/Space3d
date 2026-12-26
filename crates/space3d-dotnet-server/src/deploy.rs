//! What a server that other machines reach needs. As shipped, `Space3d.Server` is for developing: loopback, players
//! with only a name (dev auth) and, in `env = "dev"`, the public dev key.

use space3d_server::ServerConfig;
use space3d_server::config::Env;
use url::{Host, Url};

/// Refuses a server that others reach without `env = "production"`: one that listens beyond this machine, one that
/// names a proxy, or one that sends players elsewhere and takes them with only a name. Refuses a public address that
/// no player can join too. Else gives what looks wrong for players, for the log.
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
    let parsed = Url::parse(url).ok();
    if config.runs_game_server() && !parsed.as_ref().is_some_and(|u| matches!(u.scheme(), "ws" | "wss")) {
        return Err(format!(
            "game.public_url = {url} is where players join a room by WebSocket: write wss://HOST/play, or ws:// for \
             this machine"
        ));
    }
    // Where the tickets of the player service send players.
    let elsewhere = config.runs_game_server() && !this_machine(url);
    let mut warnings = Vec::new();
    if let Some(parsed) = parsed.filter(|u| config.runs_game_server() && u.path() != config.game.path) {
        warnings.push(format!(
            "game.public_url = {url} has the path {}, and rooms are at game.path = {}: players reach nothing there \
             unless a proxy rewrites it",
            parsed.path(),
            config.game.path
        ));
    }
    if config.env != Env::Production {
        // What to set for a server that others reach: the engine takes `env = "production"` only without dev auth.
        let production = if config.game.allow_dev_auth {
            "SPACE3D__ENV=production and SPACE3D__GAME__ALLOW_DEV_AUTH=false (with SPACE3D_KEYS and SPACE3D_ADMIN_TOKENS)"
        } else {
            "SPACE3D__ENV=production (with SPACE3D_KEYS and SPACE3D_ADMIN_TOKENS)"
        };
        if let Some((_, key, bind)) = listeners
            .iter()
            .find(|(runs, _, bind)| *runs && !bind.ip().is_loopback())
        {
            return Err(format!(
                "{key} = {bind} can be reached from other machines, and env = \"dev\" is for developing only: set \
                 {production}, or listen on 127.0.0.1"
            ));
        }
        // A proxy makes a loopback listener reachable, and the public dev key would then sign for anyone.
        if !config.security.trusted_proxies.is_empty() {
            return Err(format!(
                "security.trusted_proxies names a proxy, which lets others reach this server, and env = \"dev\" is for \
                 developing only: set {production}"
            ));
        }
        // And dev auth would let anyone in.
        if elsewhere && config.game.allow_dev_auth {
            return Err(format!(
                "game.public_url = {url} is another machine, and dev auth (game.allow_dev_auth) lets whoever connects \
                 there join with any name: set {production}"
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
