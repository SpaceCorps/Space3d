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
