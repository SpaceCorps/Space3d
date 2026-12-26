//! Run the engine's `ServerMain` with a C# game.

use crate::abi::Callbacks;
use crate::{CsGame, check_deployment};
use space3d_server::{GameDefinition, NoGame, ServerError, ServerMain};

/// The built-in settings of `Space3d.Server`, under `--config` and `SPACE3D__SECTION__KEY`.
pub const DEFAULTS: &str = include_str!("defaults.toml");

pub(crate) fn run(game: Option<Callbacks>, args: &[u8]) -> u8 {
    let mut list = vec!["Space3d.Server".to_owned()];
    if !args.is_empty() {
        let args = args.strip_suffix(&[0]).unwrap_or(args);
        list.extend(args.split(|b| *b == 0).map(|a| String::from_utf8_lossy(a).into_owned()));
    }
    // What only asks starts no server, so there is nothing to check a deployment for.
    let asks = only_asks(&list);
    match game {
        // SAFETY: promised to `s3ds_run`.
        Some(callbacks) => match unsafe { CsGame::new(callbacks) } {
            Ok(game) => serve(ServerMain::from_args(game, list, Some(DEFAULTS)), asks),
            Err(error) => {
                eprintln!("Space3d.Server: {error}");
                2
            }
        },
        None if asks => serve(ServerMain::from_args(NoGame, list, Some(DEFAULTS)), asks),
        None => {
            eprintln!("Space3d.Server: there is no game");
            2
        }
    }
}

/// Whether these arguments ask something and start no server, so that no game is needed.
fn only_asks(args: &[String]) -> bool {
    args.get(1).is_some_and(|a| a == "healthcheck")
        || args
            .iter()
            .any(|a| matches!(a.as_str(), "--print-default-config" | "--help" | "-h"))
}

fn serve<G: GameDefinition>(main: Result<ServerMain<G>, ServerError>, asks: bool) -> u8 {
    let main = match main {
        Ok(main) => main,
        Err(error) => {
            eprintln!("{error}");
            return 2;
        }
    };
    if asks {
        return main.run_status();
    }
    match check_deployment(main.config()) {
        Ok(warnings) => {
            if !warnings.is_empty() {
                // The engine installs its logs when it runs: now with the same settings, so these are not lost.
                space3d_server::logging::init(&main.config().log);
                for warning in &warnings {
                    tracing::warn!("{warning}");
                }
            }
            main.run_status()
        }
        Err(why) => {
            eprintln!("Space3d.Server: {why}");
            2
        }
    }
}
