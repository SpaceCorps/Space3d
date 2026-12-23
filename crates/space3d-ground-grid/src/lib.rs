//! A grid on the ground (`y = 0`) for editors: lines every 1, 10 and 100 units that fade with
//! distance, the x axis in red and the z axis in blue.
//!
//! [`GroundGrid::show`] draws it with one entity that follows the camera. Its shader works out the
//! lines, so there is no more to it than two triangles, and lines are as thin on every screen.
#![warn(missing_docs)]

use space3d_core::glam::{Vec3, Vec4};
use space3d_core::hecs::{Entity, World};
use space3d_core::{MeshData, Transform};
use space3d_render::{BlendMode, CustomShader, Material, Mesh3d, RenderAssets, ShadowMode, Visibility};

const SHADER: &str = include_str!("grid.wgsl");

/// How far the grid reaches: this far for every unit that the camera is above the ground, and at
/// least and at most so far. (`grid.wgsl` fades it by the same numbers.)
const REACH_PER_HEIGHT: f32 = 30.0;
const LEAST_REACH: f32 = 100.0;
const MOST_REACH: f32 = 100_000.0;

/// The grid. It is made when it is first shown.
#[derive(Clone, Copy, Debug, Default)]
pub struct GroundGrid {
    drawn: Option<Drawn>,
}

#[derive(Clone, Copy, Debug)]
struct Drawn {
    entity: Entity,
    /// What draws it, to make it again if the entity is lost.
    looks: (Mesh3d, space3d_render::ShaderHandle),
}

impl GroundGrid {
    /// Show the grid to a camera at `eye`, or hide it (`None`). Call it every frame, before the
    /// transforms are worked out (in `Stage::Update`).
    ///
    /// The entity that draws it is returned, once there is one, for the caller to mark as its own:
    /// it is nothing of the scene.
    pub fn show(&mut self, world: &mut World, assets: &mut RenderAssets, eye: Option<Vec3>) -> Option<Entity> {
        let Some(eye) = eye.filter(|eye| eye.is_finite()) else {
            let entity = self.drawn?.entity;
            // Not despawned: what remembers the world (Play and Stop) would bring it back.
            let _ = world.insert_one(entity, Visibility::Hidden);
            return world.contains(entity).then_some(entity);
        };
        let looks = match self.drawn {
            Some(drawn) => drawn.looks,
            None => (
                Mesh3d(assets.add_mesh(MeshData::plane(1.0))),
                assets.add_shader(CustomShader::new("ground grid", SHADER)),
            ),
        };
        let entity = match self.drawn {
            Some(drawn) if world.contains(drawn.entity) => drawn.entity,
            _ => world.spawn(()),
        };
        self.drawn = Some(Drawn { entity, looks });
        // New, or brought back without them.
        if !world.satisfies::<(&Mesh3d, &Material)>(entity) {
            let _ = world.insert(entity, (looks.0, material(looks.1)));
        }
        let reach = (eye.y.abs() * REACH_PER_HEIGHT).clamp(LEAST_REACH, MOST_REACH);
        let under = Transform::from_xyz(eye.x, 0.0, eye.z).with_scale(Vec3::new(reach * 2.0, 1.0, reach * 2.0));
        let _ = world.insert(entity, (under, Visibility::Visible));
        Some(entity)
    }
}

fn material(shader: space3d_render::ShaderHandle) -> Material {
    Material {
        base_color: Vec4::ONE,
        unlit: true,
        double_sided: true,
        blend: BlendMode::AlphaBlend,
        shadows: ShadowMode::None,
        shader: Some(shader),
        // Under everything else that can be seen through.
        render_order: i16::MIN,
        ..Default::default()
    }
}
