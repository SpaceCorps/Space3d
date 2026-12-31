//! The egui [`RenderOverlay`]: draws the tessellated UI with `egui_wgpu::Renderer`.
//!
//! One `egui_wgpu::Renderer` exists per target format (the window surface and the capture
//! target can differ, e.g. `Bgra8UnormSrgb` vs `Rgba8UnormSrgb`). egui-managed textures are
//! mirrored on the CPU with a version number, so every renderer (including ones created later)
//! can be brought up to date independently. Native textures (render targets) are copied into a
//! non-sRGB twin each frame — egui samples textures as gamma-encoded values — and bound to an
//! egui-managed placeholder id, which keeps texture ids identical across renderers. The GL backend
//! draws the twin instead (`space3d_ui_srgb_blit`): WebGL2 and GLES cannot copy sRGB into it.

use space3d_render::wgpu;
use space3d_render::{OverlayTarget, RenderOverlay};
use space3d_ui_srgb_blit::{SrgbBlit, SrgbDraw};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

/// Lock a typed overlay handle, recovering from poisoning.
pub(crate) fn lock<T>(m: &Arc<Mutex<T>>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

struct MirrorTexture {
    image: Arc<egui::ColorImage>,
    options: egui::TextureOptions,
    version: u64,
}

/// One frame's dirty rectangle. The full mirror remains authoritative for
/// new renderers, skipped frames and native texture replacements.
struct TexturePatch {
    base: u64,
    delta: egui::epaint::ImageDelta,
}

impl MirrorTexture {
    fn patch(&self, delta: &egui::epaint::ImageDelta) -> Option<TexturePatch> {
        let [x, y] = delta.pos?;
        let [width, height] = self.image.resolution();
        let [w, h] = delta.image.resolution();
        // apply_delta clips patches at the mirror edge. Never send an
        // unclipped write to the GPU if the mirror had to clip it.
        if w == 0 || h == 0 || w > width.saturating_sub(x) || h > height.saturating_sub(y) {
            return None;
        }
        Some(TexturePatch {
            base: self.version,
            delta: delta.clone(),
        })
    }

    fn upload(
        &self,
        patch: Option<&TexturePatch>,
        synced: Option<u64>,
        native_bound: bool,
    ) -> egui::epaint::ImageDelta {
        if let Some(patch) = patch
            && synced == Some(patch.base)
            && !native_bound
        {
            return patch.delta.clone();
        }
        egui::epaint::ImageDelta::full(egui::ImageData::Color(self.image.clone()), self.options)
    }
}

struct NativeTexture {
    source: wgpu::TextureView,
    present: bool,
    /// Non-sRGB copy of an sRGB source (`None` when the source can be bound directly).
    copy: Option<wgpu::TextureView>,
    /// Fills `copy` with a draw (`None`: with a texture copy).
    draw: Option<SrgbDraw>,
    generation: u64,
}

/// Only vertex and index bytes are resident. Scissors, clears and textures
/// still come from the current frame. Callbacks always need preparation.
fn same_geometry(old: &[egui::ClippedPrimitive], new: &[egui::ClippedPrimitive]) -> bool {
    use egui::epaint::Primitive;
    // Reject changing overlays before walking large static meshes. These
    // probes only reject. A hit still requires byte equality of every mesh.
    if old.len() != new.len()
        || !old.iter().zip(new).all(|(a, b)| match (&a.primitive, &b.primitive) {
            (Primitive::Mesh(a), Primitive::Mesh(b)) => {
                a.vertices.len() == b.vertices.len()
                    && a.indices.len() == b.indices.len()
                    && a.vertices.first() == b.vertices.first()
                    && a.vertices.last() == b.vertices.last()
                    && a.indices.last() == b.indices.last()
            }
            (Primitive::Clear(_), Primitive::Clear(_)) => true,
            _ => false,
        })
    {
        return false;
    }
    old.iter().zip(new).all(|(a, b)| match (&a.primitive, &b.primitive) {
        (Primitive::Mesh(a), Primitive::Mesh(b)) => {
            bytemuck::cast_slice::<_, u8>(&a.vertices) == bytemuck::cast_slice::<_, u8>(&b.vertices)
                && a.indices == b.indices
        }
        (Primitive::Clear(_), Primitive::Clear(_)) => true,
        _ => false,
    })
}

struct FormatRenderer {
    format: wgpu::TextureFormat,
    renderer: egui_wgpu::Renderer,
    uploaded: Option<([u32; 2], u32)>,
    synced: HashMap<egui::TextureId, u64>,
    bound: HashMap<egui::TextureId, u64>,
}

pub(crate) struct EguiOverlay {
    pub(crate) base_vertex: bool,
    primitives: Vec<egui::ClippedPrimitive>,
    pixels_per_point: f32,
    textures: HashMap<egui::TextureId, MirrorTexture>,
    patches: HashMap<egui::TextureId, TexturePatch>,
    pending_free: Vec<egui::TextureId>,
    natives: HashMap<egui::TextureId, NativeTexture>,
    /// Pipelines of the drawn twins, made when the first one is.
    blit: Option<SrgbBlit>,
    renderers: Vec<FormatRenderer>,
    dithering: bool,
    next_version: u64,
}

impl EguiOverlay {
    pub(crate) fn new(dithering: bool) -> Self {
        Self {
            base_vertex: false,
            primitives: Vec::new(),
            pixels_per_point: 1.0,
            textures: HashMap::new(),
            patches: HashMap::new(),
            pending_free: Vec::new(),
            natives: HashMap::new(),
            blit: None,
            renderers: Vec::new(),
            dithering,
            next_version: 1,
        }
    }

    /// Nothing to draw (UI disabled).
    pub(crate) fn clear_frame(&mut self) {
        self.primitives.clear();
    }

    /// Install one egui pass and return the retired primitives for storage reuse.
    pub(crate) fn set_frame(
        &mut self,
        primitives: Vec<egui::ClippedPrimitive>,
        pixels_per_point: f32,
        mut delta: egui::TexturesDelta,
        natives: impl IntoIterator<Item = (egui::TextureId, wgpu::TextureView)>,
    ) -> Vec<egui::ClippedPrimitive> {
        // egui frees textures *after* painting the frame that freed them.
        for id in self.pending_free.drain(..) {
            self.textures.remove(&id);
        }
        self.patches.clear();
        for (id, deltas) in std::mem::take(&mut delta.set) {
            // New glyphs usually change one small region. Multiple edits to
            // the same texture still use the final, fully composed image.
            if let [change] = deltas.as_slice()
                && change.pos.is_some()
                && let Some(patch) = self.textures.get(&id).and_then(|t| t.patch(change))
            {
                self.patches.insert(id, patch);
            }
            for d in deltas {
                self.apply_delta(id, d);
            }
        }
        self.pending_free.extend(std::mem::take(&mut delta.free));
        if !same_geometry(&self.primitives, &primitives) {
            for r in &mut self.renderers {
                r.uploaded = None;
            }
        }
        let retired = std::mem::replace(&mut self.primitives, primitives);
        self.pixels_per_point = pixels_per_point;

        // Native textures: keep entries whose source is unchanged.
        for (id, view) in natives {
            if let Some(n) = self.natives.get_mut(&id)
                && n.source == view
            {
                n.present = true;
                continue;
            }
            self.natives.insert(
                id,
                NativeTexture {
                    source: view,
                    present: true,
                    copy: None,
                    draw: None,
                    generation: self.next_version,
                },
            );
            self.next_version += 1;
        }
        self.natives.retain(|_, n| std::mem::take(&mut n.present));
        retired
    }

    fn apply_delta(&mut self, id: egui::TextureId, d: egui::epaint::ImageDelta) {
        let version = self.next_version;
        self.next_version += 1;
        let egui::ImageData::Color(image) = d.image;
        match d.pos {
            None => {
                self.textures.insert(
                    id,
                    MirrorTexture {
                        image,
                        options: d.options,
                        version,
                    },
                );
            }
            Some([x, y]) => {
                let Some(t) = self.textures.get_mut(&id) else {
                    tracing::warn!(?id, "partial update of an unknown egui texture");
                    return;
                };
                let dst = Arc::make_mut(&mut t.image);
                let [w, h] = image.resolution();
                let dst_w = dst.resolution()[0];
                for row in 0..h {
                    let dy = y + row;
                    if dy >= dst.resolution()[1] || x >= dst_w {
                        continue;
                    }
                    let n = w.min(dst_w - x);
                    let s = row * w;
                    let di = dy * dst_w + x;
                    dst.pixels_mut()[di..di + n].copy_from_slice(&image.pixels()[s..s + n]);
                }
                t.options = d.options;
                t.version = version;
            }
        }
    }

    fn renderer_index(&mut self, device: &wgpu::Device, format: wgpu::TextureFormat) -> usize {
        if let Some(i) = self.renderers.iter().position(|r| r.format == format) {
            return i;
        }
        let renderer = egui_wgpu::Renderer::new(
            device,
            format,
            egui_wgpu::RendererOptions {
                msaa_samples: 1,
                depth_stencil_format: None,
                dithering: self.dithering,
                ..Default::default()
            },
        );
        self.renderers.push(FormatRenderer {
            format,
            renderer,
            uploaded: None,
            synced: HashMap::new(),
            bound: HashMap::new(),
        });
        self.renderers.len() - 1
    }

    /// Fill the non-sRGB twins (recreated on size change) of sRGB native sources: by copy, on
    /// the GL backend by a draw.
    fn update_natives(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder) {
        for n in self.natives.values_mut() {
            let src = n.source.texture();
            let format = src.format();
            if !format.has_srgb_suffix() {
                continue;
            }
            let size = src.size();
            let stale = n.copy.as_ref().is_none_or(|c| c.texture().size() != size);
            if stale {
                // (`adapter_info` allocates: asked only when a twin is made.)
                let gl = device.adapter_info().backend == wgpu::Backend::Gl;
                let drawn = gl && SrgbBlit::supports(src);
                if gl && !drawn {
                    tracing::warn!(
                        ?format,
                        "native texture cannot be drawn (no TEXTURE_BINDING?): WebGL2 and GLES leave it blank"
                    );
                }
                let fill = if drawn {
                    wgpu::TextureUsages::RENDER_ATTACHMENT
                } else {
                    wgpu::TextureUsages::COPY_DST
                };
                let copy = device.create_texture(&wgpu::TextureDescriptor {
                    texture_binding_view_dimension: None,
                    label: Some("space3d_ui native texture copy"),
                    size,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: format.remove_srgb_suffix(),
                    usage: fill | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                let view = copy.create_view(&Default::default());
                n.draw = drawn.then(|| {
                    let blit = self.blit.get_or_insert_with(|| SrgbBlit::new(device));
                    blit.draw(device, src, &view)
                });
                n.copy = Some(view);
                n.generation = self.next_version;
                self.next_version += 1;
            }
            if let Some(draw) = &n.draw {
                draw.encode(encoder);
            } else if src.usage().contains(wgpu::TextureUsages::COPY_SRC) {
                let dst = n.copy.as_ref().expect("created above").texture();
                encoder.copy_texture_to_texture(src.as_image_copy(), dst.as_image_copy(), size);
            }
        }
    }
}

impl RenderOverlay for EguiOverlay {
    fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &OverlayTarget,
    ) {
        self.update_natives(device, encoder);
        let i = self.renderer_index(device, target.format);
        let r = &mut self.renderers[i];

        // Managed textures: upload what changed since this renderer last saw it.
        r.synced.retain(|id, _| {
            if self.textures.contains_key(id) {
                return true;
            }
            r.renderer.free_texture(id);
            r.bound.remove(id);
            false
        });
        for (id, t) in &self.textures {
            let synced = r.synced.get(id).copied();
            if synced != Some(t.version) {
                let delta = t.upload(self.patches.get(id), synced, r.bound.contains_key(id));
                r.renderer.update_texture(device, queue, *id, &delta);
                r.synced.insert(*id, t.version);
                r.bound.remove(id);
            }
        }
        // Native textures replace the bind group of their placeholder id.
        for (id, n) in &self.natives {
            if !r.synced.contains_key(id) || r.bound.get(id) == Some(&n.generation) {
                continue;
            }
            let view = n.copy.as_ref().unwrap_or(&n.source);
            r.renderer
                .update_egui_texture_from_wgpu_texture(device, view, wgpu::FilterMode::Linear, *id);
            r.bound.insert(*id, n.generation);
        }

        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [target.size.0, target.size.1],
            pixels_per_point: self.pixels_per_point,
        };
        let key = (screen.size_in_pixels, screen.pixels_per_point.to_bits());
        if r.uploaded == Some(key) {
            return;
        }
        // Callbacks must run on each prepare, even for repeated captures.
        let cacheable = !self
            .primitives
            .iter()
            .any(|p| matches!(p.primitive, egui::epaint::Primitive::Callback(_)));
        let _ = r
            .renderer
            .update_buffers(device, queue, encoder, &self.primitives, &screen);
        r.uploaded = cacheable.then_some(key);
    }

    fn render(&self, pass: &mut wgpu::RenderPass<'static>, target: &OverlayTarget) {
        if self.primitives.is_empty() {
            return;
        }
        let Some(r) = self.renderers.iter().find(|r| r.format == target.format) else {
            return;
        };
        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [target.size.0, target.size.1],
            pixels_per_point: self.pixels_per_point,
        };
        r.renderer
            .render_with_base_vertex(pass, &self.primitives, &screen, self.base_vertex);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn geometry_checks_each_mesh_and_all_vertex_bytes() {
        use egui::epaint::{Mesh, Primitive, Vertex};
        let mut mesh = Mesh::default();
        mesh.vertices.resize(3, Vertex::default());
        mesh.indices.extend([0, 1, 2]);
        let item = egui::ClippedPrimitive {
            clip_rect: egui::Rect::EVERYTHING,
            primitive: Primitive::Mesh(mesh),
        };
        let old = [item.clone(), item];
        let mut new = old.clone();
        new[0].clip_rect = egui::Rect::NOTHING;
        assert!(same_geometry(&old, &new));
        assert!(!same_geometry(&old, &new[..1]));
        if let Primitive::Mesh(m) = &mut new[1].primitive {
            m.indices.swap(0, 1);
        }
        assert!(!same_geometry(&old, &new));
        if let Primitive::Mesh(m) = &mut new[1].primitive {
            m.indices.swap(0, 1);
            m.vertices[2].pos.x = -0.0;
        }
        assert!(!same_geometry(&old, &new));
    }

    fn delta(size: [usize; 2], c: egui::Color32, pos: Option<[usize; 2]>) -> egui::epaint::ImageDelta {
        let image = egui::ColorImage::filled(size, c);
        match pos {
            None => egui::epaint::ImageDelta::full(image, egui::TextureOptions::LINEAR),
            Some(p) => egui::epaint::ImageDelta::partial(p, image, egui::TextureOptions::LINEAR),
        }
    }

    #[test]
    fn mirror_applies_partial_updates_and_deferred_frees() {
        let mut o = EguiOverlay::new(false);
        let id = egui::TextureId::Managed(3);
        let mut d = egui::TexturesDelta::default();
        d.set
            .insert(id, [delta([4, 4], egui::Color32::BLACK, None)].into_iter().collect());
        o.set_frame(Vec::new(), 1.0, d, Vec::new());
        let v1 = o.textures[&id].version;

        let mut d = egui::TexturesDelta::default();
        d.set.insert(
            id,
            [delta([2, 1], egui::Color32::WHITE, Some([1, 2]))]
                .into_iter()
                .collect(),
        );
        d.free.insert(id);
        o.set_frame(Vec::new(), 1.0, d, Vec::new());
        let t = &o.textures[&id];
        assert!(t.version > v1);
        assert_eq!(t.image.pixels()[2 * 4 + 1], egui::Color32::WHITE);
        assert_eq!(t.image.pixels()[2 * 4 + 3], egui::Color32::BLACK);
        assert_eq!(t.image.pixels()[4 + 1], egui::Color32::BLACK);
        let patch = o.patches.get(&id);
        assert_eq!(t.upload(patch, Some(v1), false).pos, Some([1, 2]));
        for (version, native) in [(None, false), (Some(v1 - 1), false), (Some(v1), true)] {
            let full = t.upload(patch, version, native);
            assert_eq!(full.pos, None);
            assert_eq!(full.image.resolution(), [4, 4]);
        }
        assert!(t.patch(&delta([2, 1], egui::Color32::WHITE, Some([3, 0]))).is_none());
        // Freed only after the next frame.
        o.set_frame(Vec::new(), 1.0, Default::default(), Vec::new());
        assert!(o.textures.is_empty());
        assert!(o.patches.is_empty());
    }
}

#[cfg(test)]
mod mesh_tests;
