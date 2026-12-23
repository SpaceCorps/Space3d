//! The one entity the grid is made of.

use space3d_core::glam::Vec3;
use space3d_core::hecs::World;
use space3d_core::{GlobalTransform, Transform};
use space3d_ground_grid::GroundGrid;
use space3d_render::{Material, Mesh3d, RenderAssets, Visibility};

#[test]
fn there_is_none_until_it_is_shown() {
    let (mut world, mut assets) = (World::new(), RenderAssets::default());
    let mut grid = GroundGrid::default();
    assert_eq!(grid.show(&mut world, &mut assets, None), None);
    assert_eq!(world.len(), 0);
    assert_eq!(assets.mesh_count(), 0);
}

#[test]
fn it_follows_the_camera_on_the_ground() {
    let (mut world, mut assets) = (World::new(), RenderAssets::default());
    let mut grid = GroundGrid::default();
    let e = grid
        .show(&mut world, &mut assets, Some(Vec3::new(3.0, 2.0, -4.0)))
        .unwrap();
    let near = *world.get::<&Transform>(e).unwrap();
    assert_eq!(near.translation, Vec3::new(3.0, 0.0, -4.0));
    assert!(near.scale.x >= 100.0, "{near:?}");
    let same = grid
        .show(&mut world, &mut assets, Some(Vec3::new(3.0, 200.0, -4.0)))
        .unwrap();
    assert_eq!(same, e);
    let high = *world.get::<&Transform>(e).unwrap();
    assert!(high.scale.x > near.scale.x * 10.0, "seen from high above it is larger");
    assert_eq!((world.len(), assets.mesh_count()), (1, 1));
}

#[test]
fn hidden_it_stays_for_the_next_time() {
    let (mut world, mut assets) = (World::new(), RenderAssets::default());
    let mut grid = GroundGrid::default();
    let e = grid.show(&mut world, &mut assets, Some(Vec3::Y)).unwrap();
    for eye in [None, Some(Vec3::NAN), Some(Vec3::INFINITY)] {
        assert_eq!(grid.show(&mut world, &mut assets, eye), Some(e));
        assert_eq!(*world.get::<&Visibility>(e).unwrap(), Visibility::Hidden);
        grid.show(&mut world, &mut assets, Some(Vec3::Y));
        assert_eq!(*world.get::<&Visibility>(e).unwrap(), Visibility::Visible);
    }
    assert_eq!((world.len(), assets.mesh_count()), (1, 1));
}

#[test]
fn it_is_made_again_when_a_game_clears_the_world() {
    let (mut world, mut assets) = (World::new(), RenderAssets::default());
    let mut grid = GroundGrid::default();
    grid.show(&mut world, &mut assets, Some(Vec3::Y));
    world.clear();
    assert_eq!(grid.show(&mut world, &mut assets, None), None);
    let e = grid.show(&mut world, &mut assets, Some(Vec3::Y)).unwrap();
    assert!(world.satisfies::<(&Mesh3d, &Material, &Transform)>(e));
    assert_eq!(assets.mesh_count(), 1, "with the same mesh");
    assert!(!world.satisfies::<&GlobalTransform>(e), "which the engine works out");
}
