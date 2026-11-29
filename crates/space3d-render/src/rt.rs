//! Hardware ray tracing scene: bottom-level acceleration structures (one per mesh of the mesh
//! arena), the top-level one over the ECS instances, and the tables the traced effects read at a
//! hit (per-instance mesh placement and material constants). Only exists on devices that were
//! granted `Features::EXPERIMENTAL_RAY_QUERY` ([`crate::GraphicsCaps::ray_tracing`]) and only
//! while a camera asks for a traced effect (docs/graphics/ray-tracing.md).
//!
//! * BLAS: built when a mesh is first seen or uploaded again (`MeshEntry::epoch`), never per
//!   frame; the geometry is read from the arena buffers in place (`first_vertex` /
//!   `first_index`), flagged opaque. No compaction (the scenes are many small meshes; the saving
//!   does not pay for the readback round trip).
//! * TLAS: rebuilt only when the instance list changed: a 64-bit hash over (mesh, epoch, material,
//!   transform) of every ECS instance, computed while the list is gathered; a static scene
//!   costs the gather and the hash, no GPU work and no uploads.
//! * Instance table (`GpuRtInstance`, indexed by the TLAS instance's custom data) and material
//!   table (`GpuRtMaterial`, deduplicated) are storage buffers rewritten with the TLAS.

use crate::assets::RenderAssets;
use crate::components::{Material, Mesh3d, Visibility};
use crate::handles::{FastMap, MeshHandle};
use crate::material::BlendMode;
use crate::stats::RenderStats;
use bytemuck::{Pod, Zeroable};
use space3d_core::{GlobalTransform, World};

/// Instance mask of opaque instances (shadow rays use it alone).
pub(crate) const MASK_OPAQUE: u8 = 1;
/// Instance mask of blended / additive instances (seen by reflection rays only).
pub(crate) const MASK_BLENDED: u8 = 2;
/// Instance mask of alpha-masked instances (foliage cards, fences): the acceleration structure
/// has no texture to test, so no ray sees them (they are solid quads to it, which would shade
/// and occlude as walls).
pub(crate) const MASK_MASKED: u8 = 4;

/// Matches `RtInstance` in rt.wgsl: where the instance's mesh lives in the arena and its material.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub(crate) struct GpuRtInstance {
    /// Arena vertex index of the mesh's first vertex.
    pub vertex_base: u32,
    /// Arena index-buffer position of the mesh's first index.
    pub first_index: u32,
    /// Index into the material table.
    pub material: u32,
    pub flags: u32,
}

/// Matches `RtMaterial` in rt.wgsl.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuRtMaterial {
    /// Linear base color (rgb) and alpha.
    pub base: [f32; 4],
    /// Emissive radiance (rgb), w: 1 for unlit.
    pub emissive: [f32; 4],
    /// x metallic, y roughness, z 1 for blended, w 1 for alpha-masked.
    pub params: [f32; 4],
}

const _: () = assert!(std::mem::size_of::<GpuRtInstance>() == 16);
const _: () = assert!(std::mem::size_of::<GpuRtMaterial>() == 48);

/// One gathered instance (CPU side, before the hash and the build).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RtInstance {
    pub mesh: MeshHandle,
    pub epoch: u32,
    pub material: u32,
    pub mask: u8,
    /// Row-major 3x4 object-to-world matrix (the layout of `TlasInstance::transform`).
    pub transform: [f32; 12],
}

/// Row-major 3x4 of a column-major `glam` matrix.
pub(crate) fn transform_3x4(m: &glam::Mat4) -> [f32; 12] {
    let c = m.to_cols_array_2d();
    [
        c[0][0], c[1][0], c[2][0], c[3][0], //
        c[0][1], c[1][1], c[2][1], c[3][1], //
        c[0][2], c[1][2], c[2][2], c[3][2],
    ]
}

/// The material table entry of `m`.
pub(crate) fn rt_material(m: &Material) -> GpuRtMaterial {
    let blend = m.effective_blend();
    let blended = matches!(
        blend,
        BlendMode::AlphaBlend | BlendMode::Premultiplied | BlendMode::Additive
    );
    GpuRtMaterial {
        base: m.base_color.to_array(),
        emissive: [
            m.emissive.x,
            m.emissive.y,
            m.emissive.z,
            if m.unlit { 1.0 } else { 0.0 },
        ],
        params: [
            m.metallic.clamp(0.0, 1.0),
            m.roughness.clamp(0.0, 1.0),
            if blended { 1.0 } else { 0.0 },
            if blend == BlendMode::AlphaMask { 1.0 } else { 0.0 },
        ],
    }
}

fn material_key(m: &GpuRtMaterial) -> [u32; 12] {
    let mut k = [0u32; 12];
    for (d, s) in k.iter_mut().zip(m.base.iter().chain(&m.emissive).chain(&m.params)) {
        *d = s.to_bits();
    }
    k
}

/// 64-bit FNV-1a step over a word.
#[inline]
fn mix(h: u64, w: u32) -> u64 {
    (h ^ w as u64).wrapping_mul(0x0000_0100_0000_01B3)
}

/// Hash of an instance list (what decides whether the TLAS must be rebuilt).
pub(crate) fn hash_instances(list: &[RtInstance], materials: u32) -> u64 {
    let mut h = 0xCBF2_9CE4_8422_2325u64;
    h = mix(h, list.len() as u32);
    h = mix(h, materials);
    for i in list {
        h = mix(h, i.mesh.index());
        h = mix(h, i.mesh.generation());
        h = mix(h, i.epoch);
        h = mix(h, i.material | (i.mask as u32) << 24);
        for t in i.transform {
            h = mix(h, t.to_bits());
        }
    }
    h
}

struct BlasEntry {
    blas: wgpu::Blas,
    /// What it was built from: placement in the arena and the mesh's upload epoch.
    key: (u32, u32, u32, u32, u32),
    last_seen: u64,
}

struct TlasState {
    tlas: wgpu::Tlas,
    capacity: u32,
    /// Instances set in the last build.
    used: u32,
}

/// Buffers and structures the traced passes bind (valid for the frame that updated them).
#[derive(Clone)]
pub(crate) struct RtBindings {
    pub tlas: wgpu::Tlas,
    pub instances: wgpu::Buffer,
    pub materials: wgpu::Buffer,
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
}

/// Device and frame access of [`RtScene::update`].
pub(crate) struct RtUpdate<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub encoder: &'a mut wgpu::CommandEncoder,
    pub world: &'a World,
    pub assets: &'a RenderAssets,
    pub frame: u64,
    /// The most instances the traced cameras allow (`RayTracing::max_instances`).
    pub max_instances: u32,
    pub stats: &'a mut RenderStats,
}

#[derive(Default)]
pub(crate) struct RtScene {
    blas: FastMap<MeshHandle, BlasEntry>,
    tlas: Option<TlasState>,
    instance_buf: Option<(wgpu::Buffer, u64)>,
    material_buf: Option<(wgpu::Buffer, u64)>,
    vertices: Option<wgpu::Buffer>,
    indices: Option<wgpu::Buffer>,
    list: Vec<RtInstance>,
    materials: Vec<GpuRtMaterial>,
    material_ids: FastMap<[u32; 12], u32>,
    gpu_instances: Vec<GpuRtInstance>,
    hash: u64,
    ready: bool,
    warned_limit: bool,
    warned_empty: bool,
}

impl RtScene {
    /// Instances gathered by the last update that were put into the TLAS.
    pub fn instance_count(&self) -> u32 {
        self.tlas.as_ref().map_or(0, |t| t.used)
    }

    /// The acceleration structure and tables, when the last update built a non-empty scene.
    pub fn bindings(&self) -> Option<RtBindings> {
        if !self.ready {
            return None;
        }
        Some(RtBindings {
            tlas: self.tlas.as_ref()?.tlas.clone(),
            instances: self.instance_buf.as_ref()?.0.clone(),
            materials: self.material_buf.as_ref()?.0.clone(),
            vertices: self.vertices.clone()?,
            indices: self.indices.clone()?,
        })
    }

    /// Gather the ECS instances (the same query as the forward extraction: visible
    /// `Mesh3d` + `Material` + `GlobalTransform` of uploaded meshes).
    pub(crate) fn gather(&mut self, world: &World, assets: &RenderAssets) {
        self.list.clear();
        self.materials.clear();
        self.material_ids.clear();
        let mut last: Option<(MeshHandle, Option<u32>)> = None;
        for arch in world.archetypes() {
            if arch.is_empty() || !(arch.has::<GlobalTransform>() && arch.has::<Mesh3d>() && arch.has::<Material>()) {
                continue;
            }
            let (Some(transforms), Some(meshes), Some(materials)) = (
                arch.get::<&GlobalTransform>(),
                arch.get::<&Mesh3d>(),
                arch.get::<&Material>(),
            ) else {
                continue;
            };
            let visibility = arch.get::<&Visibility>();
            for (row, ((mesh, mat), tf)) in meshes.iter().zip(materials.iter()).zip(transforms.iter()).enumerate() {
                if visibility.as_ref().is_some_and(|v| v[row] == Visibility::Hidden) {
                    continue;
                }
                let epoch = match last {
                    Some((m, e)) if m == mesh.0 => e,
                    _ => {
                        let e = assets
                            .rt_mesh(mesh.0)
                            .filter(|(g, _)| g.alloc.index_count >= 3)
                            .map(|(_, e)| e);
                        last = Some((mesh.0, e));
                        e
                    }
                };
                let Some(epoch) = epoch else { continue };
                let rm = rt_material(mat);
                let next = self.materials.len() as u32;
                let id = *self.material_ids.entry(material_key(&rm)).or_insert(next);
                if id == next {
                    self.materials.push(rm);
                }
                self.list.push(RtInstance {
                    mesh: mesh.0,
                    epoch,
                    material: id,
                    mask: if rm.params[3] > 0.5 {
                        MASK_MASKED
                    } else if rm.params[2] > 0.5 {
                        MASK_BLENDED
                    } else {
                        MASK_OPAQUE
                    },
                    transform: transform_3x4(&tf.0),
                });
            }
        }
    }

    /// Build what changed. Returns whether a usable scene exists afterwards.
    pub fn update(&mut self, cx: &mut RtUpdate<'_>) -> bool {
        self.gather(cx.world, cx.assets);
        cx.stats.rt_instances = 0;
        let n = self.list.len() as u32;
        let device_limit = cx.device.limits().max_tlas_instance_count;
        if n == 0 {
            self.ready = false;
            if !self.warned_empty {
                self.warned_empty = true;
                tracing::debug!("ray tracing: no uploaded ECS meshes to trace");
            }
            return false;
        }
        if n > cx.max_instances.min(device_limit) {
            self.ready = false;
            if !self.warned_limit {
                self.warned_limit = true;
                tracing::warn!(
                    instances = n,
                    limit = cx.max_instances.min(device_limit),
                    "ray tracing skipped: more instances than RayTracing::max_instances (or the device's TLAS limit); \
                     the screen-space effects run instead"
                );
            }
            return false;
        }
        self.warned_limit = false;
        let arena = &cx.assets.arena;
        let (Some(vertex), Some(index)) = (arena.vertex.clone(), arena.index.clone()) else {
            self.ready = false;
            return false;
        };
        if !vertex.usage().contains(wgpu::BufferUsages::BLAS_INPUT) {
            self.ready = false;
            return false;
        }
        let storage_limit = cx.device.limits().max_storage_buffer_binding_size;
        if vertex.size() > storage_limit || index.size() > storage_limit {
            self.ready = false;
            if !self.warned_limit {
                self.warned_limit = true;
                tracing::warn!("ray tracing skipped: the mesh arena exceeds max_storage_buffer_binding_size");
            }
            return false;
        }
        let mut changed = self.vertices.as_ref() != Some(&vertex) || self.indices.as_ref() != Some(&index);
        self.vertices = Some(vertex.clone());
        self.indices = Some(index.clone());

        // BLAS per distinct mesh: (re)build when the placement or the upload epoch changed.
        let mut builds: Vec<(wgpu::Blas, wgpu::BlasTriangleGeometrySizeDescriptor, u32, u32)> = Vec::new();
        let frame = cx.frame;
        let mut distinct: Vec<MeshHandle> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for i in &self.list {
            if seen.insert(i.mesh) {
                distinct.push(i.mesh);
            }
        }
        for h in distinct {
            let Some((g, epoch)) = cx.assets.rt_mesh(h) else {
                continue;
            };
            let a = g.alloc;
            let key = (a.base_vertex, a.vertex_count, a.first_index, a.index_count, epoch);
            if let Some(e) = self.blas.get_mut(&h) {
                e.last_seen = frame;
                if e.key == key {
                    continue;
                }
            }
            let size = wgpu::BlasTriangleGeometrySizeDescriptor {
                vertex_format: wgpu::VertexFormat::Float32x3,
                vertex_count: a.vertex_count,
                index_format: Some(wgpu::IndexFormat::Uint32),
                index_count: Some(a.index_count - a.index_count % 3),
                flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
            };
            let blas = cx.device.create_blas(
                &wgpu::CreateBlasDescriptor {
                    label: Some("space3d rt blas"),
                    flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                    update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                },
                wgpu::BlasGeometrySizeDescriptors::Triangles {
                    descriptors: vec![size.clone()],
                },
            );
            self.blas.insert(
                h,
                BlasEntry {
                    blas: blas.clone(),
                    key,
                    last_seen: frame,
                },
            );
            builds.push((blas, size, a.base_vertex, a.first_index));
        }
        // Meshes nothing references any more.
        let before = self.blas.len();
        self.blas.retain(|_, e| e.last_seen + 120 > frame);
        changed |= self.blas.len() != before;

        let rebuilt_blas = !builds.is_empty();
        let hash = hash_instances(&self.list, self.materials.len() as u32);
        let need_tlas = changed || rebuilt_blas || hash != self.hash || self.tlas.is_none();
        if !need_tlas {
            cx.stats.rt_instances = self.instance_count();
            self.ready = true;
            return true;
        }
        self.hash = hash;

        // TLAS: grown (power of two) when the instance count needs it.
        let need = n.max(256).next_power_of_two().min(device_limit.max(n));
        if self.tlas.as_ref().is_none_or(|t| t.capacity < n) {
            self.tlas = Some(TlasState {
                tlas: cx.device.create_tlas(&wgpu::CreateTlasDescriptor {
                    label: Some("space3d rt tlas"),
                    max_instances: need,
                    flags: wgpu::AccelerationStructureFlags::PREFER_FAST_TRACE,
                    update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                }),
                capacity: need,
                used: 0,
            });
        }
        let state = self.tlas.as_mut().expect("created above");
        self.gpu_instances.clear();
        for (k, inst) in self.list.iter().enumerate() {
            let Some(entry) = self.blas.get(&inst.mesh) else {
                state.tlas[k] = None;
                self.gpu_instances.push(GpuRtInstance::default());
                continue;
            };
            let (vertex_base, first_index) = (entry.key.0, entry.key.2);
            state.tlas[k] = Some(wgpu::TlasInstance::new(
                &entry.blas,
                inst.transform,
                k as u32,
                inst.mask,
            ));
            self.gpu_instances.push(GpuRtInstance {
                vertex_base,
                first_index,
                material: inst.material,
                flags: 0,
            });
        }
        for k in n as usize..state.used as usize {
            state.tlas[k] = None;
        }
        state.used = n;

        // Tables.
        let upload = |slot: &mut Option<(wgpu::Buffer, u64)>, bytes: &[u8], label: &str| {
            let size = (bytes.len() as u64).max(16).next_power_of_two();
            if slot.as_ref().is_none_or(|(_, s)| *s < bytes.len() as u64) {
                *slot = Some((
                    cx.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some(label),
                        size,
                        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    }),
                    size,
                ));
            }
            cx.queue.write_buffer(&slot.as_ref().expect("set").0, 0, bytes);
        };
        upload(
            &mut self.instance_buf,
            bytemuck::cast_slice(&self.gpu_instances),
            "space3d rt instances",
        );
        upload(
            &mut self.material_buf,
            bytemuck::cast_slice(&self.materials),
            "space3d rt materials",
        );

        // Build: BLASes first, then the TLAS over them, in one call.
        let sizes: Vec<_> = builds.iter().map(|(_, s, _, _)| s).collect();
        let entries: Vec<wgpu::BlasBuildEntry<'_>> = builds
            .iter()
            .zip(&sizes)
            .map(|((blas, _, base_vertex, first_index), size)| wgpu::BlasBuildEntry {
                blas,
                geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                    size,
                    vertex_buffer: &vertex,
                    first_vertex: *base_vertex,
                    vertex_stride: crate::arena::VERTEX_SIZE,
                    index_buffer: Some(&index),
                    first_index: Some(*first_index),
                    transform_buffer: None,
                    transform_buffer_offset: None,
                }]),
            })
            .collect();
        cx.encoder
            .build_acceleration_structures(entries.iter(), std::iter::once(&state.tlas));
        cx.stats.rt_blas_builds += builds.len() as u32;
        cx.stats.rt_tlas_builds += 1;
        cx.stats.rt_instances = n;
        self.ready = true;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Mat4, Quat, Vec3};

    fn inst(mesh: u32, material: u32, t: Vec3) -> RtInstance {
        RtInstance {
            mesh: MeshHandle::from_raw(crate::handles::RawHandle {
                index: mesh,
                generation: 1,
            }),
            epoch: 1,
            material,
            mask: MASK_OPAQUE,
            transform: transform_3x4(&Mat4::from_translation(t)),
        }
    }

    #[test]
    fn transform_is_row_major_3x4() {
        let m =
            Mat4::from_scale_rotation_translation(Vec3::new(2.0, 3.0, 4.0), Quat::IDENTITY, Vec3::new(5.0, 6.0, 7.0));
        let t = transform_3x4(&m);
        assert_eq!(t, [2.0, 0.0, 0.0, 5.0, 0.0, 3.0, 0.0, 6.0, 0.0, 0.0, 4.0, 7.0]);
        // A rotation keeps the row/column order: x axis maps to (0, 1, 0) for +90 deg about Z.
        let r = transform_3x4(&Mat4::from_quat(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)));
        assert!((r[1] + 1.0).abs() < 1e-6 && (r[4] - 1.0).abs() < 1e-6, "{r:?}");
    }

    #[test]
    fn hash_changes_with_transform_material_mesh_and_count() {
        let a = [inst(1, 0, Vec3::ZERO), inst(2, 0, Vec3::X)];
        let h = hash_instances(&a, 1);
        assert_eq!(h, hash_instances(&a, 1), "stable");
        let mut moved = a;
        moved[1] = inst(2, 0, Vec3::new(1.0, 0.0, 0.001));
        assert_ne!(h, hash_instances(&moved, 1), "a transform moved");
        let mut mat = a;
        mat[0].material = 1;
        assert_ne!(h, hash_instances(&mat, 2));
        let mut epoch = a;
        epoch[0].epoch = 2;
        assert_ne!(h, hash_instances(&epoch, 1), "a mesh was uploaded again");
        assert_ne!(h, hash_instances(&a[..1], 1), "an instance was removed");
        let mut order = a;
        order.swap(0, 1);
        assert_ne!(
            h,
            hash_instances(&order, 1),
            "custom data (the table index) follows the order"
        );
    }

    #[test]
    fn materials_pack_blend_unlit_and_clamp() {
        let m = rt_material(&Material {
            metallic: 3.0,
            roughness: -1.0,
            unlit: true,
            emissive: Vec3::new(10.0, 0.0, 0.0),
            ..Material::default()
        });
        assert_eq!(m.params, [1.0, 0.0, 0.0, 0.0]);
        let masked = rt_material(&Material {
            blend: BlendMode::AlphaMask,
            ..Material::default()
        });
        assert_eq!((masked.params[2], masked.params[3]), (0.0, 1.0));
        assert_eq!(m.emissive, [10.0, 0.0, 0.0, 1.0]);
        let glass = rt_material(&Material {
            alpha_blend: true,
            ..Material::default()
        });
        assert_eq!(glass.params[2], 1.0);
        let additive = rt_material(&Material {
            blend: BlendMode::Additive,
            ..Material::default()
        });
        assert_eq!(additive.params[2], 1.0);
        assert_eq!(rt_material(&Material::default()).params[2], 0.0);
    }

    #[test]
    fn gpu_records_have_the_shader_sizes() {
        assert_eq!(std::mem::size_of::<GpuRtInstance>(), 16);
        assert_eq!(std::mem::size_of::<GpuRtMaterial>(), 48);
    }
}
