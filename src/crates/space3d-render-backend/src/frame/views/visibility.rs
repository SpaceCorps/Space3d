//! Visibility tests for ECS instances and layout encoding for the GPU culler.

use crate::culling::{Frustum, Sphere};
use crate::instance::{CullFloat, CullSource, ScaleKind};
use glam::Mat4;
#[cfg(test)]
use glam::Vec3;
#[cfg(target_arch = "x86_64")]
use glam::Vec4;

/// Early test of a tiny matrix batch. Reject only if every transformed sphere
/// is clearly out. Draw directly only if every sphere is safely inside.
/// Leave edge cases, size thresholds and mixed batches to the GPU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EarlyVisibility {
    Outside,
    Inside,
    Uncertain,
}

pub(super) fn early_visibility(
    matrices: impl Iterator<Item = Mat4>,
    allow_direct: bool,
    sphere: Sphere,
    frustum: &Frustum,
) -> EarlyVisibility {
    let mut result = None;
    for m in matrices {
        let s = sphere.transformed(&m);
        let point = s.center.extend(1.0);
        // Include transform and plane magnitudes in the margin for large translated worlds.
        let scale = m.w_axis.abs().max_element() + s.center.abs().max_element() + s.radius + 1.0;
        let mut inside = allow_direct && frustum.small.w == 0.0;
        let outside = frustum.planes.iter().any(|plane| {
            let margin = 32.0 * f32::EPSILON * (scale + plane.w.abs());
            let distance = plane.dot(point);
            inside &= distance > s.radius + margin;
            distance < -s.radius - margin
        });
        let visibility = if outside {
            EarlyVisibility::Outside
        } else if inside {
            EarlyVisibility::Inside
        } else {
            return EarlyVisibility::Uncertain;
        };
        if result.is_some_and(|previous| previous != visibility) {
            return EarlyVisibility::Uncertain;
        }
        result = Some(visibility);
    }
    result.unwrap_or(EarlyVisibility::Uncertain)
}

/// ECS batches at or above this many instances are frustum-tested on all rayon workers.
#[cfg(not(target_arch = "wasm32"))]
const PARALLEL_CULL: usize = 16_384;

/// Frustum-test one ECS batch (`order` indexes `matrices`), one bit per instance in `mask`;
/// returns the number visible.
pub(super) fn cull_mask(
    matrices: &[[f32; 16]],
    order: &[u32],
    sphere: Sphere,
    frustum: &Frustum,
    mask: &mut Vec<u64>,
) -> usize {
    // Each word is overwritten, including the last partial word.
    mask.resize(order.len().div_ceil(64), 0);
    // Test the four side planes together. Preserve glam's x86-64 dot product
    // reduction order so a sphere tangent to a plane gets exactly the same bit.
    #[cfg(target_arch = "x86_64")]
    let sides = Mat4::from_cols(
        frustum.planes[0],
        frustum.planes[1],
        frustum.planes[2],
        frustum.planes[3],
    )
    .transpose();
    let visible = |s: Sphere| {
        #[cfg(target_arch = "x86_64")]
        if frustum.small.w <= 0.0 {
            let p = s.center.extend(1.0);
            let d = (sides.x_axis * p.x + sides.z_axis * p.z) + (sides.y_axis * p.y + sides.w_axis);
            return d.cmpge(Vec4::splat(-s.radius)).all()
                && frustum.planes[4].dot(p) >= -s.radius
                && frustum.planes[5].dot(p) >= -s.radius;
        }
        frustum.intersects_sphere(&s)
    };
    let word = |w: &mut u64, items: &[u32]| {
        let mut bits = 0u64;
        for (k, &i) in items.iter().enumerate() {
            let m = Mat4::from_cols_array(&matrices[i as usize]);
            bits |= (visible(sphere.transformed(&m)) as u64) << k;
        }
        *w = bits;
        bits.count_ones() as usize
    };
    #[cfg(not(target_arch = "wasm32"))]
    if order.len() >= PARALLEL_CULL {
        use rayon::prelude::*;
        return mask
            .par_iter_mut()
            .zip(order.par_chunks(64))
            .with_min_len(16)
            .map(|(w, items)| word(w, items))
            .sum();
    }
    mask.iter_mut()
        .zip(order.chunks(64))
        .map(|(w, items)| word(w, items))
        .sum()
}

/// Transform a mesh-local sphere for culling instances of a given kind (mirror of cull.wgsl).
#[cfg(test)]
pub(in crate::frame) fn instance_sphere(mesh: &Sphere, cull: CullSource, bytes: &[u8]) -> Option<Sphere> {
    let f = |o: u32| -> f32 {
        let o = o as usize;
        f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]])
    };
    let h = |o: u32| -> f32 {
        let o = o as usize;
        crate::instance::f16_to_f32(u16::from_le_bytes([bytes[o], bytes[o + 1]]))
    };
    let v = |o: u32, format: CullFloat| match format {
        CullFloat::F32 => Vec3::new(f(o), f(o + 4), f(o + 8)),
        CullFloat::F16 => Vec3::new(h(o), h(o + 2), h(o + 4)),
    };
    match cull {
        CullSource::Matrix { offset } => {
            let m = Mat4::from_cols_array(&std::array::from_fn(|i| f(offset + i as u32 * 4)));
            Some(mesh.transformed(&m))
        }
        CullSource::TranslationScale {
            translation,
            format,
            scale,
        } => {
            let s = match scale {
                None => 1.0,
                Some((o, ScaleKind::Uniform, CullFloat::F32)) => f(o).abs(),
                Some((o, ScaleKind::Uniform, CullFloat::F16)) => h(o).abs(),
                Some((o, ScaleKind::Vector, sf)) => v(o, sf).abs().max_element(),
            };
            Some(Sphere {
                center: v(translation, format),
                radius: (mesh.center.length() + mesh.radius) * s,
            })
        }
        CullSource::None => None,
    }
}

/// `(kind, t_off, s_off, s_kind)` of a [`crate::pipeline::GpuCullJob`] (see `Job` in cull.wgsl): translation
/// offset in words, scale offset in bytes (f16 scales may sit in the upper half of a word).
pub(super) fn cull_job_encoding(cull: CullSource) -> (u32, u32, u32, u32) {
    match cull {
        CullSource::Matrix { offset } => (0, offset / 4, 0, 0),
        CullSource::TranslationScale {
            translation,
            format,
            scale,
        } => {
            let kind = match format {
                CullFloat::F32 => 1,
                CullFloat::F16 => 2,
            };
            let (s_off, s_kind) = match scale {
                None => (0, 0),
                Some((o, ScaleKind::Uniform, CullFloat::F32)) => (o, 1),
                Some((o, ScaleKind::Vector, CullFloat::F32)) => (o, 2),
                Some((o, ScaleKind::Uniform, CullFloat::F16)) => (o, 3),
                Some((o, ScaleKind::Vector, CullFloat::F16)) => (o, 4),
            };
            (kind, translation / 4, s_off, s_kind)
        }
        CullSource::None => unreachable!("not GPU-culled"),
    }
}
