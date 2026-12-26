//! Pictures without a window: `JUNGLE_SHOTS=spawn,temple` (or `all`) places the camera at
//! named viewpoints and lets each settle; `JUNGLE_PLAY_SHOTS=5,12` takes the player's own view
//! that many seconds after the level stands. PNGs go to `JUNGLE_SHOT_DIR`, then the game exits.
//! `JUNGLE_REPORT=1` prints frame rate and GPU time.

use space3d::prelude::*;
use space3d::render::{GpuTimings, RenderStats, Renderer};
use space3d::tasks::Task;

/// Name, eye, target.
pub const VIEWS: [(&str, [f32; 3], [f32; 3]); 10] = [
    ("spawn", [0.4, 1.9, 51.0], [-0.5, 7.0, -10.0]),
    ("plaza", [4.5, 1.8, 3.5], [-2.0, 11.0, -52.0]),
    ("temple", [19.0, 10.0, -2.0], [-4.0, 15.0, -52.0]),
    ("bank", [-10.6, 1.02, 28.0], [-8.3, 0.54, 26.8]),
    ("trail", [1.1, 1.04, 49.8], [3.6, 0.55, 48.1]),
    ("stream", [-13.0, 1.5, 29.0], [3.0, 0.3, 19.0]),
    ("jungle", [-20.0, 2.0, 34.0], [-42.0, 8.0, 2.0]),
    ("tower", [-26.0, 2.0, 2.0], [-46.0, 24.0, -16.0]),
    ("up", [-16.0, 1.7, 6.0], [-24.0, 30.0, -6.0]),
    ("above", [42.0, 66.0, 66.0], [-8.0, 6.0, -44.0]),
];

pub struct Shots {
    views: Vec<usize>,
    /// Seconds into the game of the pictures of play (empty for viewpoints).
    times: Vec<f32>,
    since: Option<f64>,
    index: usize,
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    dir: String,
    waited: u32,
    pending: Option<Task<Result<ImageData, space3d::render::RenderError>>>,
}

pub fn from_env() -> Option<Shots> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let times: Vec<f32> = std::env::var("JUNGLE_PLAY_SHOTS")
            .map(|v| v.split(',').filter_map(|t| t.trim().parse().ok()).collect())
            .unwrap_or_default();
        let wanted = std::env::var("JUNGLE_SHOTS").unwrap_or_default();
        let views: Vec<usize> = if !times.is_empty() {
            Vec::new()
        } else if wanted.trim() == "all" {
            (0..VIEWS.len()).collect()
        } else {
            wanted
                .split(',')
                .filter_map(|name| VIEWS.iter().position(|v| v.0 == name.trim()))
                .collect()
        };
        if views.is_empty() && times.is_empty() {
            return None;
        }
        let dir = std::env::var("JUNGLE_SHOT_DIR").unwrap_or_else(|_| ".".into());
        let _ = std::fs::create_dir_all(&dir);
        Some(Shots {
            views,
            times,
            since: None,
            index: 0,
            dir,
            waited: 0,
            pending: None,
        })
    }
    #[cfg(target_arch = "wasm32")]
    None
}

impl Shots {
    /// Where the camera stands now.
    pub fn view(&self) -> Option<(Vec3, Vec3)> {
        let v = VIEWS[*self.views.get(self.index)?];
        Some((Vec3::from(v.1), Vec3::from(v.2)))
    }

    fn count(&self) -> usize {
        self.views.len() + self.times.len()
    }

    /// Runs after rendering; `ready` once the level stands.
    pub fn step(&mut self, ctx: &mut SystemCtx, ready: bool) {
        if !ready || self.index >= self.count() {
            return;
        }
        let now = ctx.time().elapsed_secs();
        let since = now - *self.since.get_or_insert(now);
        let Some(pending) = self.pending.as_mut() else {
            let due = match self.times.get(self.index) {
                Some(&at) => since >= f64::from(at),
                // The sky's light bakes and the exposure adapts first.
                None if self.waited < if self.index == 0 { 150 } else { 60 } => {
                    self.waited += 1;
                    false
                }
                None => true,
            };
            if due && let Some(renderer) = ctx.resources.get_mut::<Renderer>() {
                self.pending = Some(renderer.capture());
            }
            return;
        };
        let Some(result) = pending.poll() else {
            return;
        };
        self.pending = None;
        #[cfg(not(target_arch = "wasm32"))]
        {
            let name = match self.times.get(self.index) {
                Some(at) => format!("play_{at}s"),
                None => VIEWS[self.views[self.index]].0.to_string(),
            };
            let path = format!("{}/jungle_{name}.png", self.dir);
            match result {
                Ok(image) => match space3d::test::save_png(&path, &image) {
                    Ok(()) => println!("wrote {path} ({} x {})", image.width, image.height),
                    Err(e) => eprintln!("could not write {path}: {e}"),
                },
                Err(e) => eprintln!("capture failed: {e}"),
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = result;
        self.index += 1;
        self.waited = 0;
        if self.index >= self.count() {
            if let Some(r) = ctx.resources.get::<Renderer>() {
                println!("gpu errors: {}", r.gpu_error_count());
            }
            ctx.send(AppExit);
        }
    }
}

/// Frames per second and GPU time every two seconds.
#[derive(Default)]
pub struct Report {
    frames: u32,
    since: f64,
}

impl Report {
    pub fn step(&mut self, ctx: &mut SystemCtx) {
        self.frames += 1;
        let now = ctx.time().elapsed_secs();
        let span = now - self.since;
        if span < 2.0 {
            return;
        }
        let gpu = ctx.resources.get::<GpuTimings>().map_or(0.0, |t| t.total_ms);
        let stats = ctx.resources.get::<RenderStats>().cloned().unwrap_or_default();
        println!(
            "fps {:.1} ({:.2} ms), GPU {:.2} ms, {} draws",
            f64::from(self.frames) / span,
            span * 1000.0 / f64::from(self.frames),
            gpu,
            stats.draw_calls
        );
        self.frames = 0;
        self.since = now;
    }
}
