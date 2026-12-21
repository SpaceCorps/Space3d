//! Where the CC0 asset files (`assets/`, see `ASSETS.md`) come from. Native builds embed them
//! (`include_bytes!`), so the binary is self-contained. The web build embeds nothing: it
//! fetches what the chosen tier needs from `assets/` next to the page (non-blocking, in
//! parallel), keeps the bytes for the generators, and the demo starts once they are in. A file
//! that did not arrive makes its user fall back to the procedural stand-in.

/// The bytes of `assets/<path>` (`Option<&'static [u8]>`).
macro_rules! asset {
    ($path:expr) => {{
        #[cfg(not(target_arch = "wasm32"))]
        {
            Some(include_bytes!(concat!("../assets/", $path)).as_slice())
        }
        #[cfg(target_arch = "wasm32")]
        {
            $crate::files::get($path)
        }
    }};
}

/// The three maps of a Poly Haven set under `tex/`.
pub const TEXTURE_SETS: [&str; 6] = [
    "asphalt_02",
    "concrete_pavement",
    "bitumen",
    "brushed_concrete_04",
    "brick_wall_10",
    "beige_wall_002",
];
/// Every file a tier needs, as (path to fetch, name the loaders ask for). Low and Medium take
/// the 1k sky and the 512 px textures (`tex512/`, stored under the `tex/` names), Medium and
/// Low skip the street-prop scans. Medium keeps the 1k road. All tiers use the same car packs. High takes the 2k sky, the 1k textures and the props.
/// (`tier`: 0 Low, 1 Medium, 2 High.)
#[allow(dead_code)]
pub fn needed(tier: u8) -> Vec<(String, String)> {
    let same = |p: String| (p.clone(), p);
    let mut v = vec![same(format!(
        "hdri/sunset_jhbcentral_{}.hdr",
        if tier == 2 { "2k" } else { "1k" }
    ))];
    for set in TEXTURE_SETS {
        for map in ["Diffuse", "arm", "nor_gl"] {
            let name = format!("tex/{set}_{map}.jpg");
            v.push(if tier == 2 || (tier > 0 && set == "asphalt_02") {
                same(name)
            } else {
                (format!("tex512/{set}_{map}.jpg"), name)
            });
        }
    }
    v.push(same("models/jacaranda.glb".into()));
    v.push(same("tex/jacaranda.png".into()));
    if tier > 0 {
        for channel in ["diff", "nor_gl", "arm"] {
            v.push(same(format!("tex/bark_{channel}.jpg")));
        }
    }
    for model in ["saloon", "compact", "coupe", "utility"] {
        v.push(same(format!("models/{model}.glb")));
    }
    if tier == 2 {
        for m in ["fire_hydrant", "metal_trash_can", "painted_wooden_bench"] {
            v.push(same(format!("models/polyhaven_{m}.glb")));
        }
    }
    v.push(same("models/quaternius_human_walk.bin".into()));
    v.push(same("models/quaternius_human_umbrella.bin".into()));
    v
}

#[cfg(target_arch = "wasm32")]
pub use web::{get, start};

/// Native builds embed everything: nothing to fetch.
#[cfg(not(target_arch = "wasm32"))]
pub fn start(_tier: u8) -> Option<std::sync::Arc<Progress>> {
    None
}

/// How far the fetch is.
pub struct Progress {
    pub total: usize,
    pub done: std::sync::atomic::AtomicUsize,
    pub failed: std::sync::atomic::AtomicUsize,
    pub bytes: std::sync::atomic::AtomicUsize,
}

impl Progress {
    pub fn finished(&self) -> bool {
        use std::sync::atomic::Ordering::Relaxed;
        self.done.load(Relaxed) + self.failed.load(Relaxed) >= self.total
    }

    pub fn text(&self) -> String {
        use std::sync::atomic::Ordering::Relaxed;
        format!(
            "{}/{} files, {:.1} MB",
            self.done.load(Relaxed) + self.failed.load(Relaxed),
            self.total,
            self.bytes.load(Relaxed) as f64 / 1e6
        )
    }
}

#[cfg(target_arch = "wasm32")]
mod web {
    use super::Progress;
    use space3d::assets::{AssetPath, AssetSource, HttpSource};
    use std::collections::HashMap;
    use std::sync::atomic::Ordering::Relaxed;
    use std::sync::{Arc, LazyLock, Mutex};

    static STORE: LazyLock<Mutex<HashMap<String, &'static [u8]>>> = LazyLock::new(Default::default);

    /// A fetched file (kept for the life of the page).
    pub fn get(path: &str) -> Option<&'static [u8]> {
        STORE.lock().ok()?.get(path).copied()
    }

    /// Start fetching every file the tier needs from `assets/` next to the page.
    pub fn start(tier: u8) -> Option<Arc<Progress>> {
        let names = super::needed(tier);
        let progress = Arc::new(Progress {
            total: names.len(),
            done: Default::default(),
            failed: Default::default(),
            bytes: Default::default(),
        });
        let source = Arc::new(HttpSource::new("assets"));
        for (fetch, name) in names {
            let (progress, source) = (progress.clone(), source.clone());
            let _ = space3d::tasks::spawn(async move {
                match source.read(&AssetPath::new(&fetch)).await {
                    Ok(bytes) => {
                        progress.bytes.fetch_add(bytes.len(), Relaxed);
                        if let Ok(mut s) = STORE.lock() {
                            s.insert(name, Box::leak(bytes.into_boxed_slice()));
                        }
                        progress.done.fetch_add(1, Relaxed);
                    }
                    Err(e) => {
                        eprintln!("city_demo: {name}: {e}");
                        progress.failed.fetch_add(1, Relaxed);
                    }
                }
            });
        }
        Some(progress)
    }
}
