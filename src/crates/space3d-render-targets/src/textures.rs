//! Frame-owned scene color, depth and resolve textures of intermediate target groups
//! (graphics spec §1.3), and copies of render targets that views sample while drawing into them.

use crate::plan::{GroupTarget, TargetGroup};
use space3d_render_data::handles::{FastMap, TextureHandle};
use space3d_render_pipeline::pipeline::DEPTH_FORMAT;
use space3d_render_resources::{assets::RenderAssets, node::FrameMode};
use space3d_render_settings::stats::RenderStats;

/// Reusable color, depth and feedback textures for a renderer.
#[derive(Default)]
pub struct TargetTextures {
    group_textures: FastMap<GroupTarget, GroupTextures>,
    texture_generation: u64,
    resolved_depth: FastMap<GroupTarget, ResolvedDepth>,
    feedback: FastMap<TextureHandle, Feedback>,
}

impl TargetTextures {
    pub fn group(&self, target: GroupTarget) -> Option<&GroupTextures> {
        self.group_textures.get(&target)
    }

    pub fn group_mut(&mut self, target: GroupTarget) -> Option<&mut GroupTextures> {
        self.group_textures.get_mut(&target)
    }

    pub fn feedback(&self, target: TextureHandle) -> Option<&Feedback> {
        self.feedback.get(&target)
    }
}

/// What an intermediate group's textures are made for: equal keys reuse the textures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GroupKey {
    scene_size: (u32, u32),
    format: wgpu::TextureFormat,
    samples: u32,
    /// Size of the 1-sample depth of display views, if the group has any.
    display: Option<(u32, u32)>,
}

/// Textures of an intermediate target group: the scene color `S` (1 sample, sampled by the
/// composite, `COPY_SRC` for `capture_scene_hdr`), its multisampled twin, the group depth
/// (scene size and samples) and the 1-sample depth display views draw with into `D`. They are
/// (re)created only while planning a frame whose key changed, so a capture between frames reads
/// the last frame's `S`.
pub struct GroupTextures {
    key: GroupKey,
    pub scene: wgpu::Texture,
    pub scene_view: wgpu::TextureView,
    pub scene_msaa: Option<wgpu::TextureView>,
    pub depth: wgpu::TextureView,
    pub display_depth: Option<wgpu::TextureView>,
    /// Unique per creation: bind groups sampling `S` are cached by it.
    pub generation: u64,
    last_used: u64,
    /// Bytes of all these textures.
    bytes: u64,
    /// Mode the group rendered in when last planned.
    mode: FrameMode,
    /// Renderer frame index whose scene views `S` holds (0: none yet). A windowed frame whose
    /// surface texture was unavailable (occluded, minimized) skips them: captures then render
    /// them first (graphics spec §1.10).
    pub scene_frame: u64,
}

fn texture_bytes(format: wgpu::TextureFormat, (w, h): (u32, u32), samples: u32) -> u64 {
    let texel = format.block_copy_size(None).unwrap_or(4) as u64;
    texel * w as u64 * h as u64 * samples as u64
}

impl GroupTextures {
    fn new(device: &wgpu::Device, key: GroupKey, msaa_depth_binding: bool, generation: u64) -> Self {
        use wgpu::TextureUsages as U;
        let texture = |label, format, (width, height): (u32, u32), samples, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                texture_binding_view_dimension: None,
                label: Some(label),
                size: wgpu::Extent3d {
                    width: width.max(1),
                    height: height.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let size = key.scene_size;
        let scene = texture(
            "space3d scene color",
            key.format,
            size,
            1,
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC,
        );
        let scene_msaa = (key.samples > 1).then(|| {
            texture(
                "space3d scene color (msaa)",
                key.format,
                size,
                key.samples,
                U::RENDER_ATTACHMENT,
            )
            .create_view(&Default::default())
        });
        // Sampleable at 1 sample, multisampled only where it can be resolved (spec §1.6).
        let depth_usage = if key.samples == 1 || msaa_depth_binding {
            U::RENDER_ATTACHMENT | U::TEXTURE_BINDING
        } else {
            U::RENDER_ATTACHMENT
        };
        let depth = texture("space3d scene depth", DEPTH_FORMAT, size, key.samples, depth_usage);
        let display_depth = key.display.map(|d| {
            texture(
                "space3d display depth",
                DEPTH_FORMAT,
                d,
                1,
                U::RENDER_ATTACHMENT | U::TEXTURE_BINDING,
            )
            .create_view(&Default::default())
        });
        let mut bytes = texture_bytes(key.format, size, 1) + texture_bytes(DEPTH_FORMAT, size, key.samples);
        if key.samples > 1 {
            bytes += texture_bytes(key.format, size, key.samples);
        }
        if let Some(d) = key.display {
            bytes += texture_bytes(DEPTH_FORMAT, d, 1);
        }
        Self {
            key,
            scene_view: scene.create_view(&Default::default()),
            scene,
            scene_msaa,
            depth: depth.create_view(&Default::default()),
            display_depth,
            generation,
            last_used: 0,
            bytes,
            mode: FrameMode::Direct,
            scene_frame: 0,
        }
    }
}

impl TargetTextures {
    /// The textures of every intermediate group of this frame's plan, created where missing or
    /// made for another key (only here, at the start of a frame). Textures of groups not
    /// planned for 3 frames are freed. Counts `textures_created` and `target_bytes`.
    pub fn prepare_group_textures(
        &mut self,
        groups: &[TargetGroup],
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        frame_index: u64,
        msaa_depth_binding: bool,
        stats: &mut RenderStats,
    ) {
        let f = self;
        for g in groups {
            if let Some(t) = f.group_textures.get_mut(&g.target)
                && !g.intermediate()
            {
                t.mode = FrameMode::Direct;
            }
            if !g.intermediate() {
                continue;
            }
            let key = GroupKey {
                scene_size: g.scene_size,
                format: g.scene_format,
                samples: g.samples,
                display: g.display_views.then_some(g.display_size),
            };
            let entry = f.group_textures.get(&g.target);
            if entry.is_none_or(|t| t.key != key) {
                f.texture_generation += 1;
                let t = GroupTextures::new(device, key, msaa_depth_binding, f.texture_generation);
                // Windows GL can return black on the first MSAA blit into a fresh scene
                // texture. Initialize the destination once on allocation, before any view
                // draws. Later views and frames keep their resolved color.
                if cfg!(windows) && t.scene_msaa.is_some() && device.adapter_info().backend == wgpu::Backend::Gl {
                    let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("space3d initialize GL scene resolve"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &t.scene_view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                }
                stats.textures_created += 2 + (key.samples > 1) as u32 + key.display.is_some() as u32;
                f.group_textures.insert(g.target, t);
            }
            let t = f.group_textures.get_mut(&g.target).expect("inserted");
            t.last_used = frame_index;
            t.mode = g.mode;
            stats.target_bytes += t.bytes;
        }
        f.group_textures.retain(|_, t| t.last_used + 3 > frame_index);
    }

    /// The last frame's textures of `target`'s group, if it rendered through a scene texture.
    pub fn intermediate_textures(&self, target: GroupTarget) -> Option<&GroupTextures> {
        self.group_textures.get(&target).filter(|t| t.mode != FrameMode::Direct)
    }
}

/// The single-sample depth a multisampled group's depth is resolved into for scene-depth
/// readers (graphics spec §1.6: `depth_1x`), by target. Created at the start of a frame that
/// needs it, freed 3 frames after the last.
struct ResolvedDepth {
    view: wgpu::TextureView,
    size: (u32, u32),
    last_used: u64,
}

impl TargetTextures {
    /// The resolved depth of `target`'s group at `size`, (re)created only here (while
    /// preparing a frame). Counts `textures_created` and `target_bytes`.
    pub fn ensure_resolved_depth(
        &mut self,
        device: &wgpu::Device,
        target: GroupTarget,
        size: (u32, u32),
        frame_index: u64,
        stats: &mut RenderStats,
    ) {
        let fresh = self.resolved_depth.get(&target).is_none_or(|d| d.size != size);
        if fresh {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                texture_binding_view_dimension: None,
                label: Some("space3d resolved depth"),
                size: wgpu::Extent3d {
                    width: size.0.max(1),
                    height: size.1.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            stats.textures_created += 1;
            self.resolved_depth.insert(
                target,
                ResolvedDepth {
                    view: texture.create_view(&Default::default()),
                    size,
                    last_used: frame_index,
                },
            );
        }
        let d = self.resolved_depth.get_mut(&target).expect("inserted");
        if d.last_used != frame_index || fresh {
            stats.target_bytes += texture_bytes(DEPTH_FORMAT, size, 1);
        }
        d.last_used = frame_index;
    }

    /// The resolved depth of `target`'s group, if it has one of `size`.
    pub fn resolved_depth(&self, target: GroupTarget, size: (u32, u32)) -> Option<&wgpu::TextureView> {
        self.resolved_depth
            .get(&target)
            .filter(|d| d.size == size)
            .map(|d| &d.view)
    }

    /// Free resolved depths unused for 3 frames.
    pub fn evict_resolved_depth(&mut self, frame_index: u64) {
        self.resolved_depth.retain(|_, d| d.last_used + 3 > frame_index);
    }
}

/// Copy of a render target sampled by materials drawn into that same target.
pub struct Feedback {
    /// `TextureEntry::version` of the render target it was created for.
    version: u32,
    pub size: (u32, u32),
    format: wgpu::TextureFormat,
    pub texture: wgpu::Texture,
    /// Sampled in place of the render target by the material bind groups of the views drawing
    /// into it (`frame/draws.rs`).
    pub view: wgpu::TextureView,
    last_used: u64,
}

impl TargetTextures {
    /// Update copies of the render targets sampled while being drawn into.
    pub fn prepare_feedback(
        &mut self,
        device: &wgpu::Device,
        assets: &RenderAssets,
        frame_index: u64,
        targets: impl Iterator<Item = TextureHandle>,
    ) {
        let f = self;
        for handle in targets {
            let Some(e) = assets.textures.get(handle.raw()) else {
                continue;
            };
            let Some(g) = &e.gpu else {
                continue;
            };
            let size = (e.width, e.height);
            let fb = match f.feedback.entry(handle) {
                std::collections::hash_map::Entry::Occupied(o)
                    if o.get().version == e.version && o.get().size == size && o.get().format == g.format =>
                {
                    o.into_mut()
                }
                entry => {
                    let texture = device.create_texture(&wgpu::TextureDescriptor {
                        texture_binding_view_dimension: None,
                        label: Some("space3d render target feedback"),
                        size: wgpu::Extent3d {
                            width: size.0,
                            height: size.1,
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: g.format,
                        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                        view_formats: &[],
                    });
                    let view = texture.create_view(&wgpu::TextureViewDescriptor {
                        dimension: Some(wgpu::TextureViewDimension::D2),
                        ..Default::default()
                    });
                    let fresh = Feedback {
                        version: e.version,
                        size,
                        format: g.format,
                        texture,
                        view,
                        last_used: frame_index,
                    };
                    match entry {
                        std::collections::hash_map::Entry::Occupied(mut o) => {
                            o.insert(fresh);
                            o.into_mut()
                        }
                        std::collections::hash_map::Entry::Vacant(v) => v.insert(fresh),
                    }
                }
            };
            fb.last_used = frame_index;
        }
        // Free copies of targets that stopped sampling themselves (or were removed).
        f.feedback.retain(|_, fb| fb.last_used + 60 > frame_index);
    }
}
