use crate::pass::{ReadMode, read_mode};
use crate::plan::{ViewportRect, viewport_rect};
use glam::{Mat4, Vec4};

/// Viewport rects are whole pixels with rounded edges (neighbours share edges exactly);
/// scissors are their part within the target, at least one pixel.
#[test]
fn viewport_rects_and_scissors() {
    let rect = |v, size| {
        let r = viewport_rect(v, size);
        (r.x, r.y, r.w, r.h)
    };
    assert_eq!(rect([0.25, 0.25, 0.375, 0.5], (8, 4)), (2, 1, 3, 2));
    // Thirds of 100 px: 0..33, 33..67, 67..100.
    let thirds: Vec<_> = (0..3)
        .map(|i| rect([i as f32 / 3.0, 0.0, 1.0 / 3.0, 1.0], (100, 10)))
        .collect();
    assert_eq!(thirds, [(0, 0, 33, 10), (33, 0, 34, 10), (67, 0, 33, 10)]);
    // Sevenths of 100 px (the rows of `culling_dispatches_scale_with_buffers_not_views`).
    let rows: Vec<_> = (0..7)
        .map(|i| rect([0.0, i as f32 / 7.0, 0.1, 1.0 / 7.0], (140, 100)))
        .map(|(_, y, _, h)| (y, h))
        .collect();
    assert_eq!(
        rows,
        [(0, 14), (14, 15), (29, 14), (43, 14), (57, 14), (71, 15), (86, 14)]
    );
    let r = viewport_rect([0.25, 0.25, 0.375, 0.5], (8, 4));
    assert_eq!(r.scissor((8, 4)), [2, 1, 3, 2]);
    assert!(!r.covers((8, 4)));
    assert!(viewport_rect([0.0, 0.0, 1.0, 1.0], (8, 4)).covers((8, 4)));
    assert!(viewport_rect([-0.1, 0.0, 1.2, 1.0], (8, 4)).covers((8, 4)));
    // Degenerate and out-of-range viewports: at least one pixel, scissor within the target.
    assert_eq!(rect([0.5, 0.5, 0.0, 0.0], (10, 10)), (5, 5, 1, 1));
    // Thinner than a pixel: the pixel holding the center, inside the target at its edges
    // (the far edge used to grow past the target: x = 97, nothing drawn).
    assert_eq!(rect([0.999, 0.0, 0.001, 1.0], (97, 61)), (96, 0, 1, 61));
    assert_eq!(rect([0.0, 0.999, 1.0, 0.001], (97, 61)), (0, 60, 97, 1));
    assert_eq!(rect([0.0, 0.0, 1e-6, 1e-6], (97, 61)), (0, 0, 1, 1));
    assert_eq!(rect([0.9999, 0.0, 0.001, 1.0], (97, 61)), (96, 0, 1, 61));
    assert_eq!(rect([0.52, 0.0, 0.001, 1.0], (10, 10)), (5, 0, 1, 10));
    assert_eq!(rect([0.3, 0.0, -0.1, 1.0], (10, 10)), (2, 0, 1, 10));
    // Entirely outside the target, it stays outside (nothing is drawn).
    assert_eq!(rect([1.0, 1.0, 0.0, 0.0], (10, 10)), (10, 10, 1, 1));
    assert_eq!(rect([-0.5, 0.0, 0.01, 1.0], (10, 10)), (-5, 0, 1, 10));
    // Viewports within 0..1 stay within the target.
    for size in [(1, 1), (2, 3), (97, 61), (1920, 1080)] {
        for x in [0.0f32, 0.1, 0.5, 0.97, 0.999, 0.9999, 1.0 - f32::EPSILON] {
            for w in [0.0f32, 1e-6, 1e-4, 1e-3, 0.01, 0.5, 1.0]
                .into_iter()
                .filter(|w| x + w <= 1.0)
            {
                let r = viewport_rect([x, 0.0, w, 1.0], size);
                let [sx, _, sw, _] = r.scissor(size);
                assert!(r.x >= 0 && r.x as u32 + r.w <= size.0, "{x} {w} {size:?}: {r:?}");
                assert_eq!((sx, sw), (r.x as u32, r.w), "{x} {w} {size:?}");
            }
        }
    }
    let outside = viewport_rect([1.0, 1.0, 0.5, 0.5], (10, 10));
    assert_eq!((outside.x, outside.w), (10, 5));
    assert_eq!(outside.scissor((10, 10)), [9, 9, 1, 1]);
    let wide = viewport_rect([-0.5, 0.0, 2.0, 1.0], (10, 10));
    assert_eq!((wide.x, wide.w), (-5, 20));
    assert_eq!(wide.scissor((10, 10)), [0, 0, 10, 10]);
}

/// Viewports within wgpu's limits are drawn as they are; others through their part within
/// the target, remapped so each pixel shows what the whole viewport would.
#[test]
fn out_of_range_viewport_rects_are_fitted_to_the_target() {
    // In range (incl. partly or entirely outside the target): unchanged, no correction.
    for (v, size) in [
        ([0.25, 0.25, 0.375, 0.5], (8, 4)),
        ([-0.5, 0.0, 2.0, 1.0], (10, 10)),
        ([1.0, 1.0, 0.5, 0.5], (10, 10)),
        ([0.0, 0.0, 1.0, 1.0], (8192, 8192)),
    ] {
        let r = viewport_rect(v, size);
        assert_eq!(r.fitted(size, 8192), (r, Mat4::IDENTITY), "{v:?}");
    }
    // 101× the target, centered (6464 × 4848 px > 2048): the target itself, remapped.
    let size = (64, 48);
    let big = viewport_rect([-50.0, -50.0, 101.0, 101.0], size);
    assert_eq!((big.x, big.y, big.w, big.h), (-3200, -2400, 6464, 4848));
    let (fit_rect, fit) = big.fitted(size, 2048);
    assert_eq!((fit_rect.x, fit_rect.y, fit_rect.w, fit_rect.h), (0, 0, 64, 48));
    // A clip-space point lands on the same pixel either way.
    let pixel = |r: ViewportRect, clip: Vec4| {
        let n = clip / clip.w;
        (
            r.x as f64 + (n.x as f64 + 1.0) / 2.0 * r.w as f64,
            r.y as f64 + (1.0 - n.y as f64) / 2.0 * r.h as f64,
        )
    };
    for clip in [
        Vec4::new(0.0, 0.0, 0.5, 1.0),
        Vec4::new(0.004, -0.007, 0.5, 1.0),
        Vec4::new(-0.018, 0.012, 0.4, 2.0),
    ] {
        let (a, b) = (pixel(big, clip), pixel(fit_rect, fit * clip));
        assert!(
            (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3,
            "{clip}: {a:?} vs {b:?}"
        );
    }
    // Off-center and partly outside: the visible part only.
    let wide = viewport_rect([0.5, 0.0, 1000.0, 1.0], size);
    let (r, fit) = wide.fitted(size, 2048);
    assert_eq!((r.x, r.y, r.w, r.h), (32, 0, 32, 48));
    let clip = Vec4::new(-0.9999, 0.25, 0.5, 1.0);
    let (a, b) = (pixel(wide, clip), pixel(r, fit * clip));
    assert!((a.0 - b.0).abs() < 1e-2 && (a.1 - b.1).abs() < 1e-3, "{a:?} vs {b:?}");
    // Entirely outside or non-finite: whatever is drawn is valid for wgpu.
    for v in [
        [2e5, 0.0, 1.0, 1.0],
        [-2e5, -2e5, 1.0, 1.0],
        [f32::INFINITY, 0.0, 1.0, 1.0],
        [f32::NEG_INFINITY, 0.0, 1.0, 1.0],
        [0.0, 0.0, f32::INFINITY, 1.0],
        [0.0, f32::NEG_INFINITY, 1.0, f32::INFINITY],
        [f32::NAN; 4],
    ] {
        let (r, fit) = viewport_rect(v, size).fitted(size, 2048);
        let (x, y, w, h) = (r.x as i64, r.y as i64, r.w as i64, r.h as i64);
        assert!(
            w <= 2048 && h <= 2048 && x >= -4096 && y >= -4096 && x + w < 4096 && y + h < 4096,
            "{v:?}: {r:?}"
        );
        assert!(fit.is_finite(), "{v:?}: {fit}");
    }
}

#[test]
fn read_modes_follow_the_depth_matrix() {
    use ReadMode::*;
    assert_eq!(read_mode(1, true, true, false), Attached);
    assert_eq!(read_mode(1, false, false, false), Sampled);
    assert_eq!(read_mode(4, true, true, true), Resolved);
    assert_eq!(read_mode(4, true, true, false), InPass, "multi-view MSAA");
    assert_eq!(read_mode(4, false, false, true), InPass, "GL + MSAA");
    assert_eq!(read_mode(4, true, false, true), InPass, "no resolve target");
}

#[test]
fn temporal_input_overrides_only_the_active_frame() {
    use crate::plan::{FramePlan, PlanWarnings, PrimaryDisplay};
    use space3d_core::{GlobalTransform, World};
    use space3d_render_data::components::Camera3d;
    use space3d_render_post::api::{AntiAliasing, FxaaQuality, PostProcess};
    use space3d_render_resources::{assets::RenderAssets, caps::GraphicsCapsInit, node::FrameMode};
    use space3d_render_settings::settings::FrameSettings;

    let caps = GraphicsCapsInit {
        hdr_format: Some(wgpu::TextureFormat::Rgba16Float),
        hdr_msaa: true,
        compact_hdr_format: None,
        compact_hdr_storage: false,
        bloom_format: None,
        exposure_format: None,
        read_only_depth: false,
        msaa_depth_resolve: false,
        sample_attached_depth: false,
        compute: false,
        compute_histogram: false,
        timestamps: false,
        depth_bias_clamp: false,
        max_texture_2d: 8192,
        max_texture_cube: 8192,
        max_bind_groups: 4,
        ray_tracing: false,
        rt_max_instances: 0,
    }
    .into();
    let mut world = World::new();
    let post = PostProcess::default().with_fxaa(FxaaQuality::Medium);
    world.spawn((Camera3d::default(), GlobalTransform(Mat4::IDENTITY), post));
    let mut plan = FramePlan::default();
    let assets = RenderAssets::default();
    let mut warnings = PlanWarnings::default();
    for temporal_size in [None, Some((800, 450)), None] {
        let display = PrimaryDisplay {
            size: (1600, 900),
            format: wgpu::TextureFormat::Bgra8UnormSrgb,
            samples: 4,
            manual_srgb: false,
            temporal_size,
        };
        plan.collect_cameras(&world);
        plan.plan_frame(&assets, display, &FrameSettings::default(), &caps, 4, &mut warnings);
        assert_eq!(plan.groups.len(), 1);
        assert_eq!(plan.post_groups.len(), 1);
        let group = &plan.groups[0];
        assert_eq!(group.mode, FrameMode::Hdr);
        assert_eq!(group.display_size, display.size);
        assert_eq!(group.scene_size, temporal_size.unwrap_or(display.size));
        let aa = plan.post_groups[0].settings.anti_aliasing;
        if temporal_size.is_some() {
            assert_eq!(group.samples, 1);
            assert_eq!(aa, AntiAliasing::None);
        } else {
            assert_eq!(group.samples, display.samples);
            assert_eq!(aa, post.anti_aliasing);
        }
    }
}
