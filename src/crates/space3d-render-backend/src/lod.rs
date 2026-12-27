//! Camera-driven mesh selection at runtime.

use crate::renderer::Renderer;
use space3d_core::{Resources, World};

pub use space3d_render_lod::{LodSettings, MAX_LOD_LEVELS, MeshLod};

pub(crate) fn select_lods(world: &mut World, resources: &Resources) {
    let height = resources.get::<Renderer>().map(|renderer| renderer.size().1);
    space3d_render_lod::select_lods(world, resources, height);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Camera3d, Mesh3d, MeshHandle, RenderAssets};
    use glam::Mat4;
    use space3d_core::{GlobalTransform, MeshData, Transform};

    /// With a renderer, a level whose mesh is not uploaded is not drawn while another level
    /// is: the nearest uploaded one stands in, and the wanted one takes over when it arrives,
    /// also inside the hysteresis band, where a level read back from the stand-in would stick.
    #[test]
    fn a_level_that_is_not_uploaded_is_stood_in_for_by_the_nearest_that_is() {
        let renderer = match pollster::block_on(Renderer::new_headless(1280, 720)) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("skipping GPU test: no adapter available ({e})");
                return;
            }
        };
        let mut resources = Resources::default();
        resources.insert(renderer);
        resources.insert(RenderAssets::default());
        let upload = |resources: &mut Resources| {
            let mut assets = std::mem::take(resources.get_mut::<RenderAssets>().unwrap());
            resources.get_mut::<Renderer>().unwrap().upload_assets(&mut assets);
            *resources.get_mut::<RenderAssets>().unwrap() = assets;
        };
        let add = |resources: &mut Resources| {
            resources
                .get_mut::<RenderAssets>()
                .unwrap()
                .add_mesh(MeshData::cube(1.0))
        };
        // only the simplest level is on the GPU
        let low = add(&mut resources);
        upload(&mut resources);
        let (full, mid) = (add(&mut resources), add(&mut resources));
        let merged = add(&mut resources);

        let mut world = World::new();
        world.spawn((Camera3d::default(), GlobalTransform(Mat4::IDENTITY)));
        let at = |z: f32| GlobalTransform(Transform::from_xyz(0.0, 0.0, -z).matrix());
        let lod = MeshLod::new(1.0, &[full, mid, low]);
        // 624 / d px: 5 is well inside the full level, 11.5 (54 px) inside the band under its
        // threshold, where the full mesh is kept and the second level is not left for the
        // first, and 20 inside the second level
        let near = world.spawn((lod, Mesh3d(full), at(5.0)));
        let band = world.spawn((lod, Mesh3d(full), at(11.5)));
        let middle = world.spawn((lod, Mesh3d(full), at(20.0)));
        // a carrier whose only mesh is not uploaded has nothing to stand in: a level that
        // draws nothing is never chosen in place of a mesh
        let carrier = world.spawn((
            MeshLod::from_levels(1.0, &[None, None, Some(merged)]),
            Mesh3d(MeshHandle::NONE),
            at(100.0),
        ));
        // and a part far away draws nothing because that is its level, uploaded or not
        let part = world.spawn((
            MeshLod::from_levels(1.0, &[Some(full), Some(mid), None]),
            Mesh3d(full),
            at(100.0),
        ));
        let mesh = |world: &World, e| world.get::<&Mesh3d>(e).unwrap().0;
        for _ in 0..2 {
            select_lods(&mut world, &resources);
            assert_eq!([near, band, middle].map(|e| mesh(&world, e)), [low, low, low]);
            assert_eq!((mesh(&world, carrier), mesh(&world, part)), (merged, MeshHandle::NONE));
        }
        // everything arrives: each draws the level its size asks for, the one in the band its
        // full mesh (from the stand-in, the third level, it would have stopped at the second)
        upload(&mut resources);
        select_lods(&mut world, &resources);
        assert_eq!([near, band, middle].map(|e| mesh(&world, e)), [full, full, mid]);
        assert_eq!(mesh(&world, carrier), merged);

        // of two levels equally near the simpler one stands in; a nearer one wins over both
        let wanted = add(&mut resources);
        let lod = MeshLod::new(1.0, &[full, wanted, low]);
        let e = world.spawn((lod, Mesh3d(full), at(20.0)));
        select_lods(&mut world, &resources);
        assert_eq!(mesh(&world, e), low);
        let far = world.spawn((MeshLod::new(1.0, &[full, mid, wanted]), Mesh3d(full), at(100.0)));
        select_lods(&mut world, &resources);
        assert_eq!(mesh(&world, far), mid);
        // a mesh whose update waits still has its previous copy: it is drawn, not stood in for
        let assets = resources.get_mut::<RenderAssets>().unwrap();
        assert!(assets.update_mesh(mid, MeshData::cube(2.0)) && !assets.is_mesh_uploaded(mid));
        select_lods(&mut world, &resources);
        assert_eq!((mesh(&world, middle), mesh(&world, far)), (mid, mid));
        upload(&mut resources);
        select_lods(&mut world, &resources);
        assert_eq!((mesh(&world, e), mesh(&world, far)), (wanted, wanted));
        assert_eq!(resources.get::<Renderer>().unwrap().gpu_error_count(), 0);
    }
}
