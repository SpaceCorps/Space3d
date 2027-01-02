//! Device tests use the complete renderer. Offline shader tests live with the pipelines.
use crate::instance::*;
use crate::material::CLASS_EXT;
use crate::pipeline::{fixtures::*, *};
use crate::{CustomShader, OutputEncoding, ShaderHandle};
use std::sync::Arc;
/// Custom shaders the tests use (their fixtures), plus ones reading the pipeline overrides
/// and the view fields added for the graphics upgrade.
const PERMUTATION_FIXTURES: [&str; 6] = [
    // tests/custom_shader.rs `TINT`
    "fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {
            var o = out;
            o.custom = instance_custom0(inst);
            o.color = vec4<f32>(o.color.rgb + instance_custom3(inst).rgb, o.color.a);
            return o;
        }
        fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {
            return vec4<f32>(color.rgb * in.custom.rgb, color.a);
        }",
    "fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> { return c.bgra; }",
    "var<private> k: vec4<f32> = vec4<f32>(0.5);
         fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> {
             return c * k * material.base_color * sample_base(in.uv, in.layer) + view.ambient;
         }",
    "override strength: f32 = 0.5;
         fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {
             var o = out;
             o.clip = view.proj * view.view * vec4<f32>(o.world_pos, 1.0);
             return o;
         }
         fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> { return c * strength; }",
    // The legacy `MANUAL_SRGB` flag (an override now) and the output helpers.
    "fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> {
             if (MANUAL_SRGB || S3D_OUTPUT == S3D_OUTPUT_TONEMAPPED) { return c * 0.5; }
             return vec4<f32>(s3d_tonemap(view.output.y, c.rgb * view.exposure.x), c.a);
         }",
    "fn my_luma(c: vec3<f32>) -> f32 { return s3d_luma(c) + f32(view.counts.y); }
         fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> {
             let uv = (in.clip.xy - view.viewport.xy) * view.target_size.zw;
             return vec4<f32>(c.rgb * my_luma(c.rgb) + vec3<f32>(uv, view.depth.x), c.a);
         }",
];

/// Every custom-shader fixture builds against every forward permutation — instance
/// layouts, texture kinds and every value of the output override — on the device (inside
/// the custom-shader error scopes) and through the GLSL ES 3.00 translation (graphics spec
/// §3.2).
#[test]
fn custom_shaders_compile_against_every_permutation() {
    let Ok(mut r) = pollster::block_on(crate::Renderer::new_headless(4, 4)) else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let mut assets = crate::RenderAssets::default();
    let fixtures: Vec<(ShaderHandle, Arc<CustomShader>)> = PERMUTATION_FIXTURES
        .iter()
        .enumerate()
        .map(|(i, wgsl)| {
            let shader = CustomShader::new(format!("fixture {i}"), *wgsl);
            (assets.add_shader(shader.clone()), Arc::new(shader))
        })
        .collect();
    let layouts: Vec<u16> = [
        InstanceTransform::LAYOUT,
        InstanceTransformColor::LAYOUT,
        InstanceCompact::LAYOUT,
        InstancePacked::LAYOUT,
        InstanceHalf::LAYOUT,
        ATLAS,
        HALF_SPLIT,
    ]
    .into_iter()
    .map(|l| r.pipelines.layout_id(l))
    .collect();
    let mut built = 0;
    for (handle, shader) in &fixtures {
        r.pipelines.sync_custom(*handle, 0, shader);
        for &layout in &layouts {
            for kinds in [0, KIND_COLOR_LAYERED] {
                let (module, info) = parse_and_validate(&forward_shader(
                    r.pipelines.layouts[layout as usize],
                    kinds,
                    false,
                    Some(shader),
                ))
                .unwrap();
                assert_eq!(gles3_translation_error(&module, &info), None, "{}", shader.name);
                for output in [
                    OutputEncoding::Linear,
                    OutputEncoding::ManualSrgb,
                    OutputEncoding::Tonemapped,
                ] {
                    for (format, samples) in [
                        (wgpu::TextureFormat::Rgba8UnormSrgb, 1),
                        (wgpu::TextureFormat::Rgba16Float, 4),
                    ] {
                        let key = PipelineKey {
                            layout,
                            class: CLASS_BLEND,
                            format,
                            samples,
                            output,
                            kinds,
                            shader: Some((*handle, 0)),
                            pass: PassKind::Forward,
                            globals: 0,
                        };
                        r.pipelines.forward(&r.device, key);
                        assert_eq!(r.pipelines.custom_error(*handle), None, "{} × {key:?}", shader.name);
                        built += 1;
                    }
                }
            }
        }
    }
    assert_eq!(built, fixtures.len() * layouts.len() * 2 * 3 * 2);
    assert_eq!(r.gpu_error_count(), 0);
}

#[test]
fn depth_pipelines_build_and_are_cached_per_bias() {
    let Ok(mut r) = pollster::block_on(crate::Renderer::new_headless(4, 4)) else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let key = PipelineKey {
        layout: 0,
        class: 0,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        samples: 4,
        output: crate::output::OutputEncoding::Linear,
        kinds: 0,
        shader: None,
        pass: PassKind::Depth,
        globals: 0,
    };
    let bias = wgpu::DepthBiasState {
        constant: 2,
        slope_scale: 1.5,
        clamp: 0.01,
    };
    let device = r.device.clone();
    r.pipelines.depth(&device, key, bias);
    // Format, samples and output do not select a depth pipeline.
    r.pipelines.depth(
        &device,
        PipelineKey {
            format: wgpu::TextureFormat::Rgba16Float,
            samples: 1,
            ..key
        },
        bias,
    );
    assert_eq!(r.pipelines.depth_pipeline_count(), 1);
    r.pipelines.depth(&device, key, Default::default());
    for (pass, kinds, class) in [
        (PassKind::DepthMask, 0, 0),
        (PassKind::DepthMask, KIND_COLOR_LAYERED, CLASS_DOUBLE_SIDED),
    ] {
        r.pipelines.depth(
            &device,
            PipelineKey {
                pass,
                kinds,
                class,
                ..key
            },
            bias,
        );
    }
    assert_eq!(r.pipelines.depth_pipeline_count(), 4);
    assert_eq!(r.gpu_error_count(), 0);
}
/// Every material pipeline variant builds on the device without errors: blend modes (and
/// alpha to coverage with MSAA), texture kinds, the extension stream, globals, custom shaders.
#[test]
fn material_pipelines_build_on_the_device() {
    use crate::material::BlendMode as B;
    let Ok(mut r) = pollster::block_on(crate::Renderer::new_headless(4, 4)) else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let mut assets = crate::RenderAssets::default();
    let custom = CustomShader::new("fixture", FIXTURES[0]);
    let handle = assets.add_shader(custom.clone());
    r.pipelines.sync_custom(handle, 0, &Arc::new(custom));
    let ids: Vec<u16> = [InstanceTransform::LAYOUT, WIDE]
        .into_iter()
        .map(|l| r.pipelines.layout_id(l))
        .collect();
    let mut built = 0;
    for &layout in &ids {
        for mode in [B::Opaque, B::AlphaMask, B::AlphaBlend, B::Premultiplied, B::Additive] {
            let transparent = if mode.is_transparent() { CLASS_BLEND } else { 0 };
            for ext in [0, CLASS_EXT] {
                if ext != 0 && layout == ids[1] {
                    continue;
                }
                for kinds in 0..4u8 {
                    // Globals: none; Standard + no normal maps + the 9-tap shadow.
                    for (samples, globals) in [(1, 0), (4, 3 | 3 << GLOBAL_SHADOW_SHIFT)] {
                        for shader in [None, Some((handle, 0))] {
                            let key = PipelineKey {
                                layout,
                                class: mode.class_bits() | transparent | ext | CLASS_DOUBLE_SIDED,
                                format: wgpu::TextureFormat::Rgba16Float,
                                samples,
                                output: OutputEncoding::Linear,
                                kinds,
                                shader,
                                pass: PassKind::Forward,
                                globals,
                            };
                            r.pipelines.forward(&r.device, key);
                            assert_eq!(r.pipelines.custom_error(handle), None, "{key:?}");
                            built += 1;
                        }
                    }
                }
            }
        }
    }
    assert_eq!(built, 5 * (2 + 1) * 4 * 2 * 2);
    assert_eq!(r.gpu_error_count(), 0);
}

/// Forward keys of two instance layouts, every texture kind and two outputs.
fn some_keys(r: &mut crate::Renderer, shader: Option<(ShaderHandle, u32)>) -> Vec<PipelineKey> {
    let layouts = [InstanceTransform::LAYOUT, InstanceCompact::LAYOUT].map(|l| r.pipelines.layout_id(l));
    let mut keys = Vec::new();
    for layout in layouts {
        for kinds in 0..4u8 {
            for output in [OutputEncoding::Linear, OutputEncoding::Tonemapped] {
                keys.push(PipelineKey {
                    layout,
                    class: 0,
                    format: wgpu::TextureFormat::Rgba8UnormSrgb,
                    samples: 1,
                    output,
                    kinds,
                    shader,
                    pass: PassKind::Forward,
                    globals: 0,
                });
            }
        }
    }
    keys
}

/// Pipelines that are asked for are on their way until they are collected, each of them once,
/// and `ready` says which can draw.
#[test]
fn requested_pipelines_are_ready_when_they_are_done() {
    let Ok(mut r) = pollster::block_on(crate::Renderer::new_headless(4, 4)) else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let device = r.device.clone();
    let keys = some_keys(&mut r, None);
    let depth = PipelineKey {
        pass: PassKind::Depth,
        ..keys[0]
    };
    let p = &mut r.pipelines;
    p.hold_builds();
    for _ in 0..2 {
        for &key in &keys {
            p.request(&device, key);
        }
        p.request_depth(&device, depth, Default::default());
    }
    assert_eq!(p.building(), keys.len() + 1);
    p.collect(&device);
    assert_eq!(p.building(), keys.len() + 1, "held");
    assert!(
        keys.iter()
            .all(|&key| p.ready(key).is_none() && p.stand_in(key).is_none())
    );
    assert!(p.ready_depth(depth, Default::default()).is_none());

    p.finish(&device);
    assert_eq!(p.building(), 0);
    assert!(keys.iter().all(|&key| p.ready(key).is_some()));
    assert!(p.ready_depth(depth, Default::default()).is_some());
    assert_eq!(p.pipeline_counts(), (keys.len(), 1));

    // Other frame-wide overrides: the pipelines of the old ones stand in, and only for what
    // was drawn before.
    let globals = GLOBAL_SHADING_STANDARD;
    p.hold_builds();
    for &key in &keys {
        p.request(&device, PipelineKey { globals, ..key });
    }
    let other = |key: &PipelineKey| PipelineKey { globals, ..*key };
    assert!(keys.iter().all(|key| p.ready(other(key)).is_none()));
    assert!(keys.iter().all(|key| p.stand_in(other(key)).is_some()));
    let never = PipelineKey {
        class: CLASS_BLEND,
        ..other(&keys[0])
    };
    assert!(p.stand_in(never).is_none());

    // Without waiting they arrive too, whatever their order.
    p.finish(&device);
    let samples = 4;
    for &key in &keys {
        p.request(&device, PipelineKey { samples, ..key });
    }
    for _ in 0..60_000 {
        p.collect(&device);
        if p.building() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(
        keys.iter()
            .all(|&key| p.ready(PipelineKey { samples, ..key }).is_some())
    );
    assert_eq!(r.gpu_error_count(), 0);
}

/// Every pipeline of a custom shader that does not build gets the built-in one of its key, and
/// the reason is reported once for all of them, although they fail on several threads.
#[test]
fn pipelines_of_a_broken_custom_shader_fall_back_together() {
    let Ok(mut r) = pollster::block_on(crate::Renderer::new_headless(4, 4)) else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let device = r.device.clone();
    let mut assets = crate::RenderAssets::default();
    let broken = CustomShader::new(
        "broken",
        "fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> { return nonsense; }",
    );
    let handle = assets.add_shader(broken.clone());
    r.pipelines.sync_custom(handle, 0, &Arc::new(broken));
    let keys = some_keys(&mut r, Some((handle, 0)));
    let p = &mut r.pipelines;
    for &key in &keys {
        p.request(&device, key);
    }
    p.finish(&device);
    assert_eq!(p.building(), 0);
    for &key in &keys {
        let built_in = p.ready(PipelineKey { shader: None, ..key });
        assert!(built_in.is_some() && p.ready(key) == built_in, "{key:?}");
    }
    let error = p.custom_error(handle).expect("reported");
    assert!(error.contains("nonsense"), "{error}");
    assert_eq!(r.gpu_error_count(), 0);
}

/// What a removed or replaced custom shader still had on its way is not waited for.
#[test]
fn pipelines_of_a_removed_custom_shader_are_not_compiled() {
    let Ok(mut r) = pollster::block_on(crate::Renderer::new_headless(4, 4)) else {
        eprintln!("skipping GPU test: no adapter available");
        return;
    };
    let device = r.device.clone();
    let mut assets = crate::RenderAssets::default();
    let source = Arc::new(CustomShader::new("fixture", FIXTURES[0]));
    let handle = assets.add_shader(CustomShader::clone(&source));
    r.pipelines.sync_custom(handle, 0, &source);
    let (own, built_in) = (some_keys(&mut r, Some((handle, 0))), some_keys(&mut r, None));
    let p = &mut r.pipelines;
    p.hold_builds();
    for &key in own.iter().chain(&built_in[..1]) {
        p.request(&device, key);
    }
    assert_eq!(p.building(), own.len() + 1);
    p.sync_custom(handle, 1, &source);
    assert_eq!(p.building(), 1, "the old version is not needed any more");
    p.request(
        &device,
        PipelineKey {
            shader: Some((handle, 1)),
            ..own[0]
        },
    );
    p.retain_custom(|_| false);
    assert_eq!(p.building(), 1, "the shader is gone");
    p.finish(&device);
    assert!(p.ready(built_in[0]).is_some());
    assert_eq!(p.custom_counts(), (0, 0));
    assert_eq!(r.gpu_error_count(), 0);
}

/// Exercise the combined MRT layout even on adapters without ray queries.
#[test]
fn ambient_and_sun_attachments_compile_together() {
    let Ok(mut r) = pollster::block_on(crate::Renderer::new_headless(4, 4)) else {
        return;
    };
    if r.graphics_caps().hdr_format.is_none() {
        return;
    }
    let mut key = some_keys(&mut r, None)[0];
    key.format = crate::post::GBUFFER_FORMAT;
    for pass in [PassKind::GBufferAo, PassKind::GBufferSun, PassKind::GBufferSunAo] {
        key.pass = pass;
        r.pipelines.forward(&r.device, key);
        assert_eq!(r.gpu_error_count(), 0, "{pass:?}");
    }
}
