//! `SPACE3D_SCREENSHOT`: save frames of any headless example or game as PNG files, then exit.
//!
//! Installed by [`DefaultPlugins`](crate::DefaultPlugins) when [`ENV_SCREENSHOT`] is set (native only, with the
//! `render` and `test` features: the PNG writer is `space3d_test::save_png`). The renderer is captured through
//! [`Renderer::capture`](space3d_render::Renderer::capture), which never blocks the frame: the system polls the task.
//!
//! ```text
//! SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT=out/pbr.png SPACE3D_SCREENSHOT_AT_FRAME=300 \
//!     cargo run -p pbr_showcase --release --features space3d/test
//! SPACE3D_HEADLESS=1920x1080 SPACE3D_SCREENSHOT='out/city-{n}.png' SPACE3D_SCREENSHOT_COUNT=5 \
//!     SPACE3D_SCREENSHOT_EVERY=60 cargo run -p city_demo --release --features space3d/test
//! ```

use space3d_core::{App, AppExit, ImageData, Plugin, Stage};
use space3d_render::{RenderError, Renderer};
use space3d_tasks::Task;

/// Environment variable: the PNG path to write. A `{n}` in it is replaced by the shot number (1, 2, ...).
pub const ENV_SCREENSHOT: &str = "SPACE3D_SCREENSHOT";
/// Environment variable: the frame of the first shot (default 120).
pub const ENV_SCREENSHOT_AT_FRAME: &str = "SPACE3D_SCREENSHOT_AT_FRAME";
/// Environment variable: how many shots to take (default 1). With more than one, the path should hold `{n}`.
pub const ENV_SCREENSHOT_COUNT: &str = "SPACE3D_SCREENSHOT_COUNT";
/// Environment variable: frames between shots (default 30).
pub const ENV_SCREENSHOT_EVERY: &str = "SPACE3D_SCREENSHOT_EVERY";

fn env_num(name: &str) -> Option<u64> {
    std::env::var(name).ok()?.trim().parse().ok()
}

/// Takes `count` screenshots of the renderer, the first at frame `at_frame` and then every `every` frames, writes
/// them as PNG files and sends [`AppExit`] after the last one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenshotPlugin {
    /// File path; `{n}` is replaced by the shot's number, starting at 1.
    pub path: String,
    /// Frame of the first shot.
    pub at_frame: u64,
    /// Number of shots.
    pub count: u64,
    /// Frames between two shots.
    pub every: u64,
}

impl ScreenshotPlugin {
    /// Reads [`ENV_SCREENSHOT`] and its companions; `None` when no path is set.
    pub fn from_env() -> Option<Self> {
        let path = std::env::var(ENV_SCREENSHOT).ok()?.trim().to_owned();
        if path.is_empty() {
            return None;
        }
        Some(Self {
            path,
            at_frame: env_num(ENV_SCREENSHOT_AT_FRAME).unwrap_or(120),
            count: env_num(ENV_SCREENSHOT_COUNT).unwrap_or(1).max(1),
            every: env_num(ENV_SCREENSHOT_EVERY).unwrap_or(30).max(1),
        })
    }

    fn file(&self, n: u64) -> String {
        self.path.replace("{n}", &format!("{n:03}"))
    }
}

impl Plugin for ScreenshotPlugin {
    fn build(&self, app: &mut App) {
        let plan = self.clone();
        let mut taken = 0u64;
        let mut pending: Option<Task<Result<ImageData, RenderError>>> = None;
        app.add_system_named(Stage::Last, "space3d::screenshot", move |ctx| {
            if let Some(task) = pending.as_mut() {
                let Some(result) = task.poll() else {
                    return;
                };
                pending = None;
                taken += 1;
                let file = plan.file(taken);
                match result {
                    Ok(image) => match space3d_test::save_png(&file, &image) {
                        Ok(()) => eprintln!("space3d: wrote {file} ({} x {})", image.width, image.height),
                        Err(e) => eprintln!("space3d: could not write {file}: {e}"),
                    },
                    Err(e) => eprintln!("space3d: screenshot failed: {e}"),
                }
                if taken >= plan.count {
                    ctx.send(AppExit);
                }
                return;
            }
            let frame = ctx.time().frame;
            if taken >= plan.count || frame < plan.at_frame + taken * plan.every {
                return;
            }
            if let Some(renderer) = ctx.resources.get_mut::<Renderer>() {
                pending = Some(renderer.capture());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shot_number_goes_into_the_path() {
        let plan = ScreenshotPlugin {
            path: "out/a-{n}.png".into(),
            at_frame: 1,
            count: 3,
            every: 1,
        };
        assert_eq!(plan.file(2), "out/a-002.png");
        let plain = ScreenshotPlugin {
            path: "a.png".into(),
            ..plan
        };
        assert_eq!(plain.file(1), "a.png");
    }
}
