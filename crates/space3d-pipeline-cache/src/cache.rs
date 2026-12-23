//! One cache for each device, its file, and when that is written.

use crate::file;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// The file is written when pipelines were made and then none for this long.
const QUIET: Duration = Duration::from_secs(3);

/// The caches that are open: few, one for each renderer that keeps one.
static OPEN: Mutex<Vec<(wgpu::Device, Arc<Shared>)>> = Mutex::new(Vec::new());

/// Nothing in this crate leaves shared state half changed.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The cache that pipelines of `device` are created with: the `cache` of a
/// `wgpu::RenderPipelineDescriptor` or `wgpu::ComputePipelineDescriptor`. `None` when no
/// [`CacheFile`] is open for it. Ask again for each pipeline: this is also how the cache notices
/// that there is something new to write.
pub fn of(device: &wgpu::Device) -> Option<wgpu::PipelineCache> {
    let open = lock(&OPEN);
    let (_, shared) = open.iter().find(|(d, _)| d == device)?;
    shared.asked.fetch_add(1, Ordering::Relaxed);
    Some(shared.cache.clone())
}

struct Shared {
    cache: wgpu::PipelineCache,
    /// How often [`of`] gave it away.
    asked: AtomicU64,
    path: PathBuf,
    stamp: String,
    /// Checksum of the data in the file. Locked while it is written.
    written: Mutex<Option<u64>>,
}

impl Shared {
    fn save(&self) -> std::io::Result<bool> {
        let mut written = lock(&self.written);
        let Some(data) = self.cache.get_data() else {
            return Ok(false);
        };
        let sum = file::checksum(&data);
        if *written == Some(sum) {
            return Ok(false);
        }
        let Some(file) = file::seal(&self.stamp, &data) else {
            // Too large by now: the next run starts with an empty cache.
            if self.path.exists() {
                std::fs::remove_file(&self.path)?;
            }
            return Ok(false);
        };
        if let Some(folder) = self.path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        // Whoever reads at the same time sees the old file or the new one, and what a program
        // leaves behind that ends in the middle of this is not taken for a cache. (Another
        // program may be writing too: each has a name of its own.)
        let new = self.path.with_extension(format!("{}.new", std::process::id()));
        std::fs::write(&new, file)
            .and_then(|()| std::fs::rename(&new, &self.path))
            .inspect_err(|_| drop(std::fs::remove_file(&new)))?;
        *written = Some(sum);
        Ok(true)
    }
}

/// The pipeline cache of a device and the file it comes from and goes to. Written by itself
/// ([`Self::tick`]) and when this is dropped, which also ends the cache.
pub struct CacheFile {
    device: wgpu::Device,
    shared: Arc<Shared>,
    loaded: usize,
    /// `asked` when it last changed, and when that was seen.
    seen: (u64, Instant),
    /// `asked` when the file was last written.
    saved: u64,
}

impl CacheFile {
    /// Open the cache of `device` on graphics card `card` with its file in `folder` (a folder
    /// that only the user's programs write to, such as one in the user's cache folder). A file
    /// that is missing, damaged or of another card, driver or engine counts as an empty one.
    /// `None` when the device was made without `wgpu::Features::PIPELINE_CACHE`.
    pub fn open(device: &wgpu::Device, card: &wgpu::AdapterInfo, folder: &Path) -> Option<Self> {
        if !device.features().contains(wgpu::Features::PIPELINE_CACHE) {
            return None;
        }
        let path = folder.join(wgpu::util::pipeline_cache_key(card)?).with_extension("bin");
        let stamp = file::stamp(card);
        let bytes = std::fs::read(&path).unwrap_or_default();
        let data = file::open(&bytes, &stamp);
        // SAFETY: `data` has to come from `PipelineCache::get_data`, because drivers do not
        // check it well. `file::open` returns only what `Shared::save` wrote, unchanged (its
        // checksum), on this card with this driver (the stamp), and `Shared::save` writes only
        // what `get_data` returned. wgpu compares the driver's own identity of the cache too,
        // and with `fallback` it makes an empty cache of data that does not fit.
        let cache = unsafe {
            device.create_pipeline_cache(&wgpu::PipelineCacheDescriptor {
                label: Some("space3d pipeline cache"),
                data,
                fallback: true,
            })
        };
        let loaded = data.map_or(0, <[u8]>::len);
        tracing::debug!(path = %path.display(), bytes = loaded, "pipeline cache opened");
        let shared = Arc::new(Shared {
            cache,
            asked: AtomicU64::new(0),
            path,
            stamp,
            written: Mutex::new(data.map(file::checksum)),
        });
        lock(&OPEN).push((device.clone(), shared.clone()));
        Some(Self {
            device: device.clone(),
            shared,
            loaded,
            seen: (0, Instant::now()),
            saved: 0,
        })
    }

    /// Bytes of compiled pipelines that the file had.
    pub fn loaded(&self) -> usize {
        self.loaded
    }

    pub fn path(&self) -> &Path {
        &self.shared.path
    }

    /// Call this once a frame: when pipelines were made and no more have come for some seconds,
    /// it writes the file in the background. `busy`: some are still being compiled.
    pub fn tick(&mut self, busy: bool) {
        let asked = self.shared.asked.load(Ordering::Relaxed);
        if busy || asked != self.seen.0 {
            self.seen = (asked, Instant::now());
            return;
        }
        if asked == self.saved || self.seen.1.elapsed() < QUIET {
            return;
        }
        self.saved = asked;
        // (When this is dropped before the pool comes to it, that has written the file.)
        let shared = Arc::downgrade(&self.shared);
        space3d_tasks::spawn_compute(move || {
            if let Some(shared) = shared.upgrade() {
                log(shared.save());
            }
        });
    }

    /// Write the file now, if there is anything new in the cache. Whether there was.
    pub fn save(&self) -> std::io::Result<bool> {
        self.shared.save()
    }
}

fn log(saved: std::io::Result<bool>) {
    match saved {
        Ok(true) => tracing::debug!("pipeline cache written"),
        Ok(false) => {}
        // The next run compiles again, nothing worse.
        Err(e) => tracing::warn!("the pipeline cache could not be written: {e}"),
    }
}

impl Drop for CacheFile {
    fn drop(&mut self) {
        lock(&OPEN).retain(|(d, _)| *d != self.device);
        // This also waits for a file that is being written.
        if self.shared.asked.load(Ordering::Relaxed) > 0 {
            log(self.shared.save());
        }
    }
}
