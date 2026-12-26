use super::*;

struct Slots(Vec<PhaseSlot>);
impl RenderNode for Slots {
    fn slots(&self) -> &[PhaseSlot] {
        &self.0
    }
    fn draw(&mut self, _: &mut wgpu::RenderPass<'static>, _: &DrawContext<'_>) {}
}

#[test]
fn bit_sets() {
    assert!(SceneReads::DEPTH.contains(SceneReads::NONE));
    assert!((SceneReads::NONE | SceneReads::DEPTH).contains(SceneReads::DEPTH));
    assert!(!SceneReads::NONE.contains(SceneReads::DEPTH));
    let m = SlotMask::only(3).with(0).with(40);
    assert!(m.contains(0) && m.contains(3) && !m.contains(1) && !m.contains(40));
    assert_eq!(SlotMask::only(32), SlotMask::NONE);
    assert!(SlotMask::ALL.contains(31) && !SlotMask::NONE.contains(0));
    let s = PhaseSlot::new(RenderPhase::Transparent, 5).reading(SceneReads::DEPTH);
    assert_eq!(
        (s.phase, s.order, s.reads),
        (RenderPhase::Transparent, 5, SceneReads::DEPTH)
    );
}

#[test]
fn registry_orders_by_phase_order_and_registration() {
    let mut nodes = RenderNodes::default();
    let g0 = nodes.generation();
    nodes.insert(
        "b",
        Slots(vec![
            PhaseSlot::new(RenderPhase::Transparent, 0),
            PhaseSlot::new(RenderPhase::Opaque, 10),
        ]),
    );
    nodes.insert("a", Slots(vec![PhaseSlot::new(RenderPhase::Transparent, 0)]));
    nodes.insert("c", Slots(vec![PhaseSlot::new(RenderPhase::Transparent, -1)]));
    assert_ne!(nodes.generation(), g0);
    let order: Vec<_> = nodes.schedule().collect();
    assert_eq!(
        order,
        [
            ("b", 1, RenderPhase::Opaque, 10),
            ("c", 0, RenderPhase::Transparent, -1),
            ("b", 0, RenderPhase::Transparent, 0),
            ("a", 0, RenderPhase::Transparent, 0),
        ]
    );
    assert_eq!(nodes.names().collect::<Vec<_>>(), ["b", "a", "c"]);
    // Replacing keeps the name, moves it to the end of the registration order.
    assert!(nodes.insert_shared("b", Arc::new(Mutex::new(Slots(vec![])))).is_some());
    assert_eq!(nodes.names().collect::<Vec<_>>(), ["a", "c", "b"]);
    let g = nodes.generation();
    nodes.invalidate();
    assert_ne!(nodes.generation(), g);
    assert!(nodes.remove("a").is_some() && nodes.remove("a").is_none());
    assert_eq!(
        (nodes.len(), nodes.contains("c"), nodes.get("zz").is_none()),
        (2, true, true)
    );
}

#[test]
fn poisoned_nodes_still_lock() {
    let node: SharedNode = Arc::new(Mutex::new(Slots(vec![])));
    let n2 = node.clone();
    let _ = std::thread::spawn(move || {
        let _g = n2.lock().unwrap();
        panic!("node panicked");
    })
    .join();
    assert!(node.is_poisoned());
    assert!(lock_node(&node).slots().is_empty());
}

#[test]
fn pass_targets() {
    let t = PassTarget {
        color: wgpu::TextureFormat::Rgba16Float,
        samples: 4,
        depth: Some(wgpu::TextureFormat::Depth32Float),
        depth_read_only: true,
        depth_access: DepthAccess::ReadOnlyAttached,
        output: OutputEncoding::Linear,
    };
    let d = t.depth_stencil(wgpu::CompareFunction::LessEqual, true).unwrap();
    assert_eq!(d.depth_write_enabled, Some(false), "read-only attachment");
    assert_eq!(t.multisample().count, 4);
    assert_eq!(t.color_target(None).format, wgpu::TextureFormat::Rgba16Float);
    let gl = PassTarget {
        depth: None,
        depth_read_only: false,
        depth_access: DepthAccess::SampledOnly,
        ..t
    };
    assert!(gl.depth_stencil(wgpu::CompareFunction::Always, false).is_none());
    assert_eq!(scene_wgsl(&gl), SCENE_DEPTH_WGSL);
    assert_eq!(
        scene_wgsl(&PassTarget {
            depth_access: DepthAccess::None,
            ..gl
        }),
        SCENE_NO_DEPTH_WGSL
    );
}

/// The shared WGSL modules validate on their own and composed the way nodes use them.
#[test]
fn wgsl_modules_validate() {
    use crate::pipeline::validate_wgsl;
    let fs = "@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {
        let px = vec2<i32>(p.xy);
        let fade = s3d_soft_fade(px, 3.0, 0.5) * f32(!s3d_scene_occluded(px, p.z));
        let d = s3d_view_depth_at(px) + s3d_view_depth_of(vec3<f32>(0.0)) + s3d_exposure_ev();
        return s3d_output(vec4<f32>(s3d_scene_uv(p.xy), d, fade), view.output.x, view.exposure.x, view.output.y);
    }";
    for depth in [SCENE_DEPTH_WGSL, SCENE_NO_DEPTH_WGSL] {
        let src = format!("{VIEW_WGSL}\n{depth}\n{}\n{fs}", crate::output::OUTPUT_WGSL);
        validate_wgsl(&src).unwrap_or_else(|e| panic!("{e}\n{src}"));
        let distortion = format!(
            "{VIEW_WGSL}\n{depth}\n{}\n@fragment fn fs(@builtin(position) p: vec4<f32>) -> @location(0) vec4<f32> {{
                return distortion_encode(vec2<f32>(0.01, -0.02), distortion_depth_fade(p, vec2<f32>(64.0), 0.5));
            }}",
            DISTORTION_WGSL
        );
        validate_wgsl(&distortion).unwrap_or_else(|e| panic!("{e}\n{distortion}"));
    }
    validate_wgsl(&format!("{FULLSCREEN_WGSL}\n@fragment fn fs(i: FullscreenOut) -> @location(0) vec4<f32> {{ return vec4<f32>(i.uv, 0.0, 1.0); }}"))
        .unwrap_or_else(|e| panic!("{e}"));
}

/// `View` in `VIEW_WGSL` is the 1408-byte layout of graphics spec §3.3 (its first 752 bytes
/// are today's forward `View`, the first 1312 the layout frozen at F3; `inv_proj_rot` is
/// appended after them, then `sky_ground` and `globals`).
#[test]
fn view_wgsl_layout() {
    let module = wgpu::naga::front::wgsl::parse_str(VIEW_WGSL).unwrap();
    let (_, view) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("View"))
        .unwrap();
    let wgpu::naga::TypeInner::Struct { members, span } = &view.inner else {
        panic!("View is a struct")
    };
    assert_eq!(*span, 1408);
    let offset = |name: &str| members.iter().find(|m| m.name.as_deref() == Some(name)).unwrap().offset;
    assert_eq!(offset("view"), 752, "the forward prefix is unchanged");
    assert_eq!(offset("viewport"), 1008);
    assert_eq!(offset("shadow_view_proj"), 1088);
    assert_eq!(offset("sky_params"), 1296);
    assert_eq!(offset("inv_proj_rot"), 1312, "appended after the frozen layout");
    assert_eq!(offset("globals"), 1392);
}
