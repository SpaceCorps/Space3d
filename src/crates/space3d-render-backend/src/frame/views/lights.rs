//! Collect lights in scene order and select a bounded set for each camera.

use crate::components::{DirectionalLight, PointLight};
use crate::pipeline::{GpuDirLight, GpuPointLight, MAX_DIR_LIGHTS, MAX_POINT_LIGHTS};
use bytemuck::Zeroable;
use glam::Vec3;
use space3d_core::{GlobalTransform, World};

/// The frame's directional lights, as written into every view's `GpuView` (the first
/// `MAX_DIR_LIGHTS` in query order). Point lights are collected into
/// `FrameState::point_lights` and chosen per view ([`select_point_lights`]).
#[derive(Clone, Copy)]
pub(in crate::frame) struct SceneLights {
    pub(super) dir: [GpuDirLight; MAX_DIR_LIGHTS],
    pub(super) nd: usize,
}

impl SceneLights {
    /// The directional lights; every point light (in query order) goes into `points`.
    pub(in crate::frame) fn collect(world: &World, points: &mut Vec<GpuPointLight>) -> Self {
        let mut dir = [GpuDirLight::zeroed(); MAX_DIR_LIGHTS];
        let mut nd = 0;
        for (gt, l) in world.query::<(&GlobalTransform, &DirectionalLight)>().iter() {
            if nd < MAX_DIR_LIGHTS {
                let d = (-gt.0.z_axis.truncate()).normalize_or(Vec3::NEG_Y);
                dir[nd] = GpuDirLight {
                    direction: d.extend(0.0).to_array(),
                    color: (l.color * l.intensity).extend(1.0).to_array(),
                };
                nd += 1;
            }
        }
        points.clear();
        for (gt, l) in world.query::<(&GlobalTransform, &PointLight)>().iter() {
            points.push(GpuPointLight {
                position_range: gt.0.w_axis.truncate().extend(l.range.max(1e-3)).to_array(),
                color: (l.color * l.intensity).extend(1.0).to_array(),
            });
        }
        Self { dir, nd }
    }
}

/// The point lights a view shades with (graphics spec D19): all of them, in query order, when
/// there are at most `MAX_POINT_LIGHTS` (exactly the lights of the original renderer); else the
/// `MAX_POINT_LIGHTS` nearest to the view's camera, still in query order (ties: query order).
/// `scratch` is reused. Returns the number written into `out`.
pub(in crate::frame) fn select_point_lights(
    all: &[GpuPointLight],
    camera: Vec3,
    scratch: &mut Vec<(f32, u32)>,
    out: &mut [GpuPointLight; MAX_POINT_LIGHTS],
) -> usize {
    if all.len() <= MAX_POINT_LIGHTS {
        out[..all.len()].copy_from_slice(all);
        return all.len();
    }
    scratch.clear();
    scratch.extend(all.iter().enumerate().map(|(i, l)| {
        let p = Vec3::from_slice(&l.position_range[..3]);
        (p.distance_squared(camera), i as u32)
    }));
    let nearer = |a: &(f32, u32), b: &(f32, u32)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
    scratch.select_nth_unstable_by(MAX_POINT_LIGHTS - 1, nearer);
    let chosen = &mut scratch[..MAX_POINT_LIGHTS];
    chosen.sort_unstable_by_key(|&(_, i)| i);
    for (slot, &(_, i)) in out.iter_mut().zip(chosen.iter()) {
        *slot = all[i as usize];
    }
    MAX_POINT_LIGHTS
}
