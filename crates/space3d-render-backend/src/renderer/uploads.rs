//! Frame upload scheduling, texture creation and mesh arena updates.

use super::Renderer;
use crate::assets::RenderAssets;
use crate::texture::create_gpu_texture;

impl Renderer {
    /// Upload all pending meshes/textures now (normally done at the start of each frame),
    /// whatever the [`crate::UploadBudget`]: tools and tests call it to have everything on the
    /// GPU before a frame.
    pub fn upload_assets(&mut self, assets: &mut RenderAssets) {
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("space3d asset upload"),
        });
        self.upload_assets_into(&mut encoder, assets, None);
        self.uploader.finish();
        self.queue.submit([encoder.finish()]);
        self.uploader.recall();
    }

    /// Encode pending asset uploads (textures, then the mesh arena): everything queued, or with a
    /// `budget` in bytes the first of it (see [`crate::UploadBudget`]). What is left stays in
    /// the queues in its order, and the stats say how much that is.
    pub(crate) fn upload_assets_into(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        assets: &mut RenderAssets,
        budget: Option<u64>,
    ) {
        let mut allowance = UploadAllowance::new(budget);
        // Free removed meshes first so their space can be reused this frame.
        for a in assets.freed_allocs.drain(..) {
            assets.arena.free(a);
        }
        // Textures before meshes: an entity is drawn as soon as its mesh is uploaded, so a mesh
        // must not arrive ahead of the maps queued with it (its material would draw without
        // them meanwhile). The frame stops at the first item that does not fit, so no new mesh
        // is uploaded while a texture still waits.
        if !assets.pending_textures.is_empty() {
            self.upload_textures(encoder, assets, &mut allowance);
        }
        if !assets.pending_meshes.is_empty() {
            self.upload_meshes(encoder, assets, &mut allowance);
        }
        let (meshes, textures, bytes) = assets.pending_uploads();
        self.stats.pending_meshes = meshes;
        self.stats.pending_textures = textures;
        self.stats.pending_upload_bytes = bytes;
    }

    /// Create the queued textures the frame's allowance admits, and every queued render target.
    fn upload_textures(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        assets: &mut RenderAssets,
        allowance: &mut UploadAllowance,
    ) {
        let mut pending = std::mem::take(&mut assets.pending_textures);
        for h in &pending {
            let Some(entry) = assets.textures.get_mut(h.raw()) else {
                continue;
            };
            if entry.render_target {
                // A render target holds no data, and cameras that draw into it are skipped
                // until it exists: it never waits behind queued images.
                entry.queued = false;
                if entry.gpu.is_some() {
                    continue;
                }
            } else {
                // Until its turn the texture keeps what it has: nothing for a new one (its
                // materials draw without it), the previous contents for a replaced one.
                if entry.source.is_some() && !allowance.admit(entry.pending_bytes()) {
                    assets.pending_textures.push(*h);
                    continue;
                }
                entry.queued = false;
                if entry.source.is_none() {
                    continue;
                }
            }
            let targets = crate::texture::TargetCaps {
                hdr_format: self.frame_graphics.hdr_format,
                hdr_msaa: self.frame_graphics.hdr_msaa,
                max_msaa: self.caps.max_msaa,
                msaa_depth_binding: self.graphics.msaa_depth_resolve,
            };
            match create_gpu_texture(
                &self.adapter,
                &self.device,
                &self.queue,
                encoder,
                &mut self.pipelines,
                &mut self.samplers,
                targets,
                entry,
            ) {
                Ok(bytes) => {
                    self.uploader.bytes += bytes;
                    self.stats.textures_uploaded += 1;
                }
                Err(e) => tracing::error!(texture = ?h, "texture upload failed: {e}"),
            }
        }
        if assets.pending_textures.is_empty() {
            // Nothing waits: keep the queue's memory for the next uploads.
            pending.clear();
            assets.pending_textures = pending;
        }
    }

    /// Upload the queued meshes the frame's allowance admits, and every replaced mesh that has
    /// a GPU copy.
    fn upload_meshes(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        assets: &mut RenderAssets,
        allowance: &mut UploadAllowance,
    ) {
        // The meshes uploaded in this call are moved to the front of `pending` (it then lists
        // exactly them); the ones that wait go back into the queue in their order.
        let mut pending = std::mem::take(&mut assets.pending_meshes);
        let mut uploading = 0;
        // Convert; keep the existing placement when the size is unchanged.
        let scratch = &mut self.frame.mesh_scratch;
        scratch.clear();
        for k in 0..pending.len() {
            let h = pending[k];
            let Some(entry) = assets.meshes.get_mut(h.raw()) else {
                continue;
            };
            // Decided from the data's size, before anything is converted or taken.
            let bytes = entry.pending_bytes();
            if entry.cpu.is_some() {
                if entry.gpu.is_some() {
                    // A replaced mesh that is being drawn: it shows its new data in this frame,
                    // as it does without a budget. Its bytes still count against the frame.
                    allowance.charge(bytes);
                } else if !allowance.admit(bytes) {
                    assets.pending_meshes.push(h);
                    continue;
                }
            }
            entry.queued = false;
            let Some(data) = entry.cpu.take() else {
                continue;
            };
            let mut v = Vec::new();
            let mut i = Vec::new();
            crate::arena::build_vertices(&data, &mut v, &mut i);
            let (vc, ic) = (v.len() as u32, i.len() as u32);
            let alloc = match entry.gpu {
                Some(g) if g.alloc.vertex_count == vc && g.alloc.index_count == ic => Some(g.alloc),
                Some(g) => {
                    assets.arena.free(g.alloc);
                    entry.gpu = None;
                    None
                }
                None => None,
            };
            scratch.push((h, alloc, v, i, data));
            pending[uploading] = h;
            uploading += 1;
        }
        pending.truncate(uploading);

        // Allocate, growing only the buffer(s) that are short, until everything fits or the
        // device's max_buffer_size is reached.
        let arena = &mut assets.arena;
        let old = (arena.vertices.capacity(), arena.indices.capacity());
        if arena.vertex.is_none() || arena.index.is_none() {
            arena.grow_capacity(0, 0, self.caps.max_buffer_size);
        }
        // A mesh larger than a whole buffer can ever be is not worth growing for.
        let (max_v, max_i) = crate::arena::MeshArena::max_capacity(self.caps.max_buffer_size);
        let fits = |v: &Vec<_>, i: &Vec<u32>| v.len() as u64 <= max_v as u64 && i.len() as u64 <= max_i as u64;
        loop {
            let (mut short_v, mut short_i) = (0u32, 0u32);
            for (_, alloc, v, i, _) in scratch.iter_mut().filter(|e| e.1.is_none() && fits(&e.2, &e.3)) {
                match arena.try_alloc(v.len() as u32, i.len() as u32) {
                    Ok(a) => *alloc = Some(a),
                    Err(short) => {
                        if short.vertices {
                            short_v = short_v.saturating_add(v.len() as u32);
                        }
                        if short.indices {
                            short_i = short_i.saturating_add(i.len() as u32);
                        }
                    }
                }
            }
            if (short_v, short_i) == (0, 0) {
                break;
            }
            let before = (arena.vertices.capacity(), arena.indices.capacity());
            arena.grow_capacity(short_v, short_i, self.caps.max_buffer_size);
            if (arena.vertices.capacity(), arena.indices.capacity()) == before {
                break; // At the device limit: what is left does not fit.
            }
        }
        if arena.vertex.is_none()
            || arena.index.is_none()
            || (arena.vertices.capacity(), arena.indices.capacity()) != old
        {
            // Recorded before the writes below, so they land after the old contents' copy.
            arena.realloc_gpu(&self.device, encoder, old, &mut self.uploader);
        }
        arena.write_all(
            encoder,
            scratch,
            |(_, alloc, v, i, _)| {
                alloc.map(|alloc| crate::arena::ArenaWrite {
                    alloc,
                    vertices: v,
                    indices: i,
                })
            },
            &mut self.uploader,
        );
        for (h, alloc, v, i, data) in scratch.drain(..) {
            let Some(entry) = assets.meshes.get_mut(h.raw()) else {
                continue;
            };
            let Some(alloc) = alloc else {
                tracing::error!(
                    mesh = ?h,
                    vertices = v.len(),
                    indices = i.len(),
                    max_buffer_size = self.caps.max_buffer_size,
                    "mesh does not fit the mesh arena; it is not drawn (update or remove it)"
                );
                entry.cpu = Some(data);
                continue;
            };
            entry.gpu = Some(crate::assets::GpuMesh {
                alloc,
                sphere: entry.sphere,
            });
            entry.epoch = entry.epoch.wrapping_add(1);
            self.stats.meshes_uploaded += 1;
        }
        // The extension stream (tangents, second UV set) of the meshes just placed, and of no
        // other: a mesh placed in an earlier frame has given its extension vertices away, and
        // would have its range of the stream cleared.
        assets.upload_extras(&self.device, encoder, &pending, &mut self.uploader);
    }
}

/// What is left of a frame's [`crate::UploadBudget`] while its uploads are chosen.
struct UploadAllowance {
    /// Bytes left (`None`: no limit).
    left: Option<u64>,
    /// An item was admitted in this frame: the next ones have to fit.
    any: bool,
    /// An item did not fit: everything after it waits too, so the order is kept.
    stopped: bool,
}

impl UploadAllowance {
    fn new(budget: Option<u64>) -> Self {
        Self {
            left: budget,
            any: false,
            stopped: false,
        }
    }

    /// Whether an item of `bytes` is uploaded in this frame: the first one always (an item
    /// larger than the budget would otherwise never be), a later one while it fits in what is
    /// left. After the first refusal everything is refused.
    fn admit(&mut self, bytes: u64) -> bool {
        let Some(left) = self.left else { return true };
        if self.stopped || (self.any && bytes > left) {
            self.stopped = true;
            return false;
        }
        self.any = true;
        self.left = Some(left.saturating_sub(bytes));
        true
    }

    /// Count the bytes of an item that is uploaded whatever the budget.
    fn charge(&mut self, bytes: u64) {
        if let Some(left) = &mut self.left {
            *left = left.saturating_sub(bytes);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_upload_allowance_admits_a_prefix_and_always_one_item() {
        // no budget: everything
        let mut all = UploadAllowance::new(None);
        assert!(all.admit(u64::MAX) && all.admit(u64::MAX));
        // 100 bytes: 60 fits, 50 does not, and nothing after it does either (the order is kept)
        let mut a = UploadAllowance::new(Some(100));
        assert_eq!([a.admit(60), a.admit(50), a.admit(10)], [true, false, false]);
        // an item that fills the budget exactly fits; an empty one after it does too
        let mut a = UploadAllowance::new(Some(100));
        assert_eq!(
            [a.admit(60), a.admit(40), a.admit(0), a.admit(1)],
            [true, true, true, false]
        );
        // the first item goes whatever its size, alone
        let mut a = UploadAllowance::new(Some(100));
        assert_eq!([a.admit(5000), a.admit(1)], [true, false]);
        // and so it does when exempt uploads have used the frame up
        let mut a = UploadAllowance::new(Some(100));
        a.charge(500);
        assert_eq!([a.admit(70), a.admit(1)], [true, false]);
    }
}
