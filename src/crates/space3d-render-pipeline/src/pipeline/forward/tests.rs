use super::super::fixtures::*;
use super::compose::{FORWARD_TEMPLATE, ext_location};
use super::*;
use crate::instance::{
    InstanceData, InstanceHalf, InstanceLayout, InstancePacked, InstanceTransform, InstanceTransformColor,
};
use crate::material::{CLASS_MODE_MASK, ShadowMode};
use crate::output::OutputEncoding;
use crate::pipeline::{CLASS_BLEND, parse_and_validate};
use crate::shader::CustomShader;

fn layouts() -> [&'static InstanceLayout; 5] {
    [
        InstanceTransform::LAYOUT,
        InstanceTransformColor::LAYOUT,
        InstancePacked::LAYOUT,
        InstanceHalf::LAYOUT,
        WIDE,
    ]
}

/// Every override combination of the forward shader: output encoding × alpha mask ×
/// alpha to coverage × shading model × normal maps.
fn override_sets() -> Vec<naga::back::PipelineConstants> {
    let mut out = Vec::new();
    for output in 0..3u32 {
        for bits in 0..16u32 {
            let mut c = naga::back::PipelineConstants::default();
            // Every shadow filter (and none) with several of the other combinations.
            let taps = [0u32, 1, 4, 9, 16][((bits + output) % 5) as usize];
            c.insert("S3D_SHADOW_TAPS".into(), taps as f64);
            c.insert("S3D_OUTPUT".into(), output as f64);
            c.insert("MANUAL_SRGB".into(), (output == 1) as u32 as f64);
            c.insert("S3D_ALPHA_MASK".into(), (bits & 1) as f64);
            c.insert("S3D_ALPHA_TO_COVERAGE".into(), (bits >> 1 & 1) as f64);
            c.insert("S3D_SHADING_STANDARD".into(), (bits >> 2 & 1) as f64);
            c.insert("S3D_NORMAL_MAPS".into(), (bits >> 3 & 1) as f64);
            out.push(c);
        }
    }
    out
}

/// GLSL ES 3.00 (WebGL2) translation of both entry points with `constants`.
fn glsl_es_300(module: &naga::Module, info: &naga::valid::ModuleInfo, constants: &naga::back::PipelineConstants) {
    use naga::back::glsl;
    let options = glsl::Options {
        version: glsl::Version::Embedded {
            version: 300,
            is_webgl: true,
        },
        writer_flags: glsl::WriterFlags::ADJUST_COORDINATE_SPACE | glsl::WriterFlags::FORCE_POINT_SIZE,
        binding_map: Default::default(),
        zero_initialize_workgroup_memory: true,
    };
    for (stage, entry) in [
        (naga::ShaderStage::Vertex, "vs_main"),
        (naga::ShaderStage::Fragment, "fs_main"),
    ] {
        let (module, info) =
            naga::back::pipeline_constants::process_overrides(module, info, Some((stage, entry)), constants)
                .unwrap_or_else(|e| panic!("{stage:?} with {constants:?}: {e}"));
        let pipeline = glsl::PipelineOptions {
            shader_stage: stage,
            entry_point: entry.to_string(),
            multiview: None,
        };
        let mut out = String::new();
        glsl::Writer::new(
            &mut out,
            &module,
            &info,
            &options,
            &pipeline,
            naga::proc::BoundsCheckPolicies::default(),
        )
        .and_then(|mut w| w.write().map(drop))
        .unwrap_or_else(|e| panic!("{stage:?} with {constants:?}: {e}"));
    }
}

/// Every forward permutation of the materials area — instance layouts × texture kinds ×
/// extension stream × custom shaders — validates with naga (uniformity included: maps are
/// sampled behind uniform flags) and translates to GLSL ES 3.00 with every override value.
#[test]
fn material_permutations_validate_and_translate_to_glsl_es_300() {
    let customs: Vec<Option<CustomShader>> = std::iter::once(None)
        .chain(FIXTURES.iter().map(|w| Some(CustomShader::new("fixture", *w))))
        .collect();
    let overrides = override_sets();
    let mut modules = 0;
    for layout in layouts() {
        for kinds in 0..4u8 {
            for ext in [false, true] {
                if ext && !super::super::ext_fits(layout) {
                    continue;
                }
                for custom in &customs {
                    let src = forward_shader(layout, kinds, ext, custom.as_ref());
                    let (module, info) =
                        parse_and_validate(&src).unwrap_or_else(|e| panic!("{} {kinds} {ext}: {e}", layout.name));
                    if let Some(c) = custom {
                        assert_eq!(validate_custom_wgsl(&src, true), Ok(None), "{}", c.name);
                    }
                    // Every override combination on the built-in shader; the defaults with
                    // custom shaders.
                    let sets = if custom.is_some() {
                        &overrides[..1]
                    } else {
                        &overrides[..]
                    };
                    for constants in sets {
                        glsl_es_300(&module, &info, constants);
                    }
                    assert_eq!(gles3_missing_builtin(&module), None);
                    modules += 1;
                }
            }
        }
    }
    assert_eq!(modules, (4 * 2 * 4 + 4) * 3, "WIDE has no ext variant");
    // The extension attributes follow the instance attributes.
    let src = forward_shader(InstanceTransform::LAYOUT, 0, true, None);
    assert!(src.contains("@location(8) s3d_tangent: vec4<f32>"), "{src}");
    assert!(src.contains("@location(9) s3d_uv1: vec2<f32>"));
    assert!(src.contains("@location(6) s3d_tangent: vec4<f32>"), "VsOut");
    assert!(!forward_shader(InstanceTransform::LAYOUT, 0, false, None).contains("s3d_tangent:"));
    assert_eq!(ext_location(InstancePacked::LAYOUT), 9);
    assert!(!super::super::ext_fits(WIDE) && super::super::ext_fits(InstanceTransformColor::LAYOUT));
}

/// `GpuMaterial` sits where `MaterialParams` of the template reads it.
#[test]
fn gpu_material_matches_wgsl() {
    use std::mem::offset_of;
    let module = naga::front::wgsl::parse_str(&forward_shader(InstanceTransform::LAYOUT, 0, false, None)).unwrap();
    let (_, t) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("MaterialParams"))
        .unwrap();
    let naga::TypeInner::Struct { members, span } = &t.inner else {
        panic!()
    };
    assert_eq!(*span as usize, std::mem::size_of::<GpuMaterial>());
    let rust = [
        ("base_color", offset_of!(GpuMaterial, base_color)),
        ("emissive", offset_of!(GpuMaterial, emissive)),
        ("params", offset_of!(GpuMaterial, params)),
        ("maps", offset_of!(GpuMaterial, maps)),
        ("flags", offset_of!(GpuMaterial, flags)),
        ("uv_row0", offset_of!(GpuMaterial, uv_row0)),
        ("uv_row1", offset_of!(GpuMaterial, uv_row1)),
    ];
    assert_eq!(members.len(), rust.len());
    for (m, (name, offset)) in members.iter().zip(rust) {
        assert_eq!((m.name.as_deref(), m.offset as usize), (Some(name), offset));
    }
    // The flag constants of the template mirror `material.rs`.
    let src = FORWARD_TEMPLATE;
    for (name, value) in [
        ("S3D_MAP_NORMAL", crate::material::FLAG_NORMAL),
        ("S3D_MAP_MR", crate::material::FLAG_METALLIC_ROUGHNESS),
        ("S3D_MAP_OCCLUSION", crate::material::FLAG_OCCLUSION),
        ("S3D_MAP_EMISSIVE", crate::material::FLAG_EMISSIVE),
        ("S3D_ORM_PACKED", crate::material::FLAG_ORM_PACKED),
        ("S3D_UV_TRANSFORM", crate::material::FLAG_UV_TRANSFORM),
        ("S3D_FIXUP_NORMAL", 1 << (crate::material::FLAG_FIXUP_SHIFT + 1)),
        ("S3D_FIXUP_MR", 1 << (crate::material::FLAG_FIXUP_SHIFT + 2)),
        ("S3D_FIXUP_OCCLUSION", 1 << (crate::material::FLAG_FIXUP_SHIFT + 3)),
        ("S3D_NO_SHADOW", crate::material::FLAG_NO_SHADOW),
    ] {
        assert!(src.contains(&format!("const {name}: u32 = {value}u;")), "{name}");
    }
}

/// Blend-mode class bits round-trip, and the overrides follow the class and the globals.
#[test]
fn class_bits_and_overrides() {
    use crate::material::BlendMode as B;
    for b in [B::Opaque, B::AlphaMask, B::AlphaBlend, B::Premultiplied, B::Additive] {
        assert_eq!(B::from_class(b.class_bits()), b);
        assert_eq!(b.class_bits() & !CLASS_MODE_MASK, 0);
    }
    assert_eq!(B::from_class(CLASS_BLEND), B::AlphaBlend, "legacy transparent class");
    let key = |class: u8, samples: u32, globals: u8| PipelineKey {
        layout: 0,
        class,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        samples,
        output: OutputEncoding::ManualSrgb,
        kinds: 0,
        shader: None,
        pass: super::super::PassKind::Forward,
        globals,
    };
    let names = |k: PipelineKey| {
        let (c, n) = k.constants();
        c[..n].iter().map(|(name, v)| format!("{name}={v}")).collect::<Vec<_>>()
    };
    assert_eq!(names(key(0, 1, 0)), ["S3D_OUTPUT=1", "MANUAL_SRGB=1"]);
    assert_eq!(
        names(key(B::AlphaMask.class_bits(), 4, 3)),
        [
            "S3D_OUTPUT=1",
            "MANUAL_SRGB=1",
            "S3D_ALPHA_MASK=1",
            "S3D_ALPHA_TO_COVERAGE=1",
            "S3D_SHADING_STANDARD=1",
            "S3D_NORMAL_MAPS=0"
        ]
    );
    assert!(
        !names(key(B::AlphaMask.class_bits(), 1, 0))
            .iter()
            .any(|n| n.contains("COVERAGE"))
    );
    assert!(key(CLASS_EXT, 1, 0).module_key().2 && !key(0, 1, 0).module_key().2);
    // The casting light's filter: `S3D_SHADOW_TAPS`, nothing without a casting light.
    use space3d_render_data::lighting::{LightingSettings, ShadowFilter};
    let settings = LightingSettings::default();
    assert_eq!(lighting_globals(&settings, None), 0);
    for (filter, taps) in [
        (ShadowFilter::Hard, 1),
        (ShadowFilter::Pcf4, 4),
        (ShadowFilter::Pcf9, 9),
        (ShadowFilter::Pcf16, 16),
    ] {
        let globals = lighting_globals(&settings, Some(filter));
        assert_eq!(shadow_taps(globals), taps);
        assert_eq!(names(key(0, 1, globals))[2..], [format!("S3D_SHADOW_TAPS={taps}")]);
        assert_eq!(key(0, 1, globals).module_key(), key(0, 1, 0).module_key());
    }
    let _ = ShadowMode::Auto;
}
