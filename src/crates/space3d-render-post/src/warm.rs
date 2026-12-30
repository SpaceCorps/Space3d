//! Native speculative builds. Only the renderer publishes handles, and a real draw
//! can always build the same pipeline first. No worker owns frame or camera state.
use super::*;
use space3d_tasks::{Task, TaskState, spawn_compute};
use wgpu::TextureFormat;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Composite(TextureFormat, OutputKind),
    Fxaa(TextureFormat, OutputKind),
    Bloom(TextureFormat),
    Meter(MeterPath, TextureFormat),
}

type Publish = Box<dyn FnOnce(&mut PostState) + Send + Sync>;

pub(super) struct Pending {
    key: Key,
    task: Task<Publish>,
}

impl PostState {
    fn missing(&self, key: Key) -> bool {
        !self.warming.iter().any(|job| job.key == key)
    }

    fn queue(
        &mut self,
        device: &wgpu::Device,
        key: Key,
        build: impl FnOnce(&wgpu::Device) -> Publish + Send + 'static,
    ) {
        let device = device.clone();
        let task = spawn_compute(move || build(&device));
        self.warming.push(Pending { key, task });
    }

    pub(super) fn poll_warming(&mut self) {
        let mut i = 0;
        while i < self.warming.len() {
            if self.warming[i].task.state() == TaskState::Pending {
                i += 1;
            } else if let Some(publish) = self.warming.swap_remove(i).task.poll() {
                publish(self);
            }
        }
    }

    /// Queue the same variants as [`Self::prewarm`] on a native non-GL device.
    pub fn prewarm_background(&mut self, device: &wgpu::Device, format: TextureFormat, manual_srgb: bool) {
        let kind = OutputKind::of(format, manual_srgb);
        for (f, k) in [(format, kind), (LDR_FORMAT, OutputKind::Srgb)] {
            let key = Key::Composite(f, k);
            if !self.composite.contains_key(&(f, k, None)) && self.missing(key) {
                let (layout, module) = (self.layout.clone(), self.module.clone());
                self.queue(device, key, move |d| {
                    let pipeline = encode::fullscreen_pipeline(d, &layout, &module, "fs_composite", f, k);
                    Box::new(move |post| {
                        post.composite.entry((f, k, None)).or_insert(pipeline);
                    })
                });
            }
        }
        let q = FxaaQuality::Medium;
        let key = Key::Fxaa(format, kind);
        if !self.fxaa.contains_key(&(q, format, kind)) && self.missing(key) {
            let layout = self.layout.clone();
            let module = self.fxaa_modules.get(device, q).clone();
            self.queue(device, key, move |d| {
                let pipeline = encode::fullscreen_pipeline(d, &layout, &module, "fs_fxaa", format, kind);
                Box::new(move |post| {
                    post.fxaa.entry((q, format, kind)).or_insert(pipeline);
                })
            });
        }
        for f in [self.caps.bloom_format, self.caps.hdr_format].into_iter().flatten() {
            let key = Key::Bloom(f);
            if !self.bloom.pipelines.contains_key(&f) && self.missing(key) {
                let (layout, module) = (self.bloom.layout.clone(), self.bloom.module.clone());
                let params = self.bloom.down_params(f).cloned();
                self.queue(device, key, move |d| {
                    let pipelines = bloom::BloomPipelines::new(d, &module, &layout, f, params.as_ref());
                    Box::new(move |post| {
                        post.bloom.pipelines.entry(f).or_insert(pipelines);
                    })
                });
            }
        }
        if let Some((path, f)) = MeterPath::of(&self.frame_caps) {
            let key = Key::Meter(path, f);
            if !self.meters.has_pipelines(path, f) && self.missing(key) {
                self.queue(device, key, move |d| {
                    let mut meters = Meters::new(d.limits().min_uniform_buffer_offset_alignment as usize);
                    meters.prewarm(d, path, f);
                    Box::new(move |post| post.meters.publish_pipelines(meters))
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_post_warms_once_and_never_replaces_a_live_pipeline() {
        let Ok(r) = pollster::block_on(crate::test_device::request()) else {
            eprintln!("skipping GPU test: no adapter available");
            return;
        };
        if r.backend == wgpu::Backend::Gl {
            return;
        }
        let device = &r.device;
        let mut post = PostState::new(device, &r.graphics);
        let format = TextureFormat::Bgra8UnormSrgb;
        let kind = OutputKind::of(format, false);
        post.prewarm_background(device, format, false);
        let jobs = post.warming.len();
        assert!(jobs >= 2 && post.composite.is_empty() && post.fxaa.is_empty());
        post.prewarm_background(device, format, false);
        assert_eq!(jobs, post.warming.len());
        // The synchronous path wins the race on one target while the second is still queued.
        let other = TextureFormat::Rgba8Unorm;
        post.prewarm_background(device, other, true);
        post.prewarm(device, format, false);
        let live = post.composite[&(format, kind, None)].clone();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !post.warming.is_empty() {
            post.poll_warming();
            assert!(std::time::Instant::now() < until);
            std::thread::yield_now();
        }
        assert_eq!(post.composite[&(format, kind, None)], live);
        assert!(post.composite.contains_key(&(other, OutputKind::of(other, true), None)));
        assert!(
            post.fxaa
                .contains_key(&(FxaaQuality::Medium, other, OutputKind::of(other, true)))
        );
        post.prewarm_background(device, other, true);
        assert!(post.warming.is_empty());
        assert_eq!(r.errors(), 0);
    }
}
