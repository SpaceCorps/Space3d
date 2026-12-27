use super::forward::*;
use super::instance::*;
use super::*;
use crate::instance::*;
use wgpu::VertexFormat as F;

fn validate(src: &str) {
    validate_wgsl(src).unwrap_or_else(|e| panic!("{e}\n{src}"));
}

use super::fixtures::*;
#[test]
fn generated_shaders_validate() {
    let custom = CustomShader::new(
        "tint",
        "fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {\n\
             \x20   var o = out;\n    o.custom = instance_custom0(inst) + instance_custom3(inst);\n    return o;\n}\n\
             fn fragment_hook(in: VsOut, color: vec4<f32>) -> vec4<f32> {\n    return in.custom * color;\n}\n",
    );
    let only_fragment = CustomShader::new(
        "f",
        "fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> { return c.bgra; }",
    );
    for l in [
        InstanceTransform::LAYOUT,
        InstanceTransformColor::LAYOUT,
        InstanceCompact::LAYOUT,
        InstancePacked::LAYOUT,
        InstanceHalf::LAYOUT,
        ATLAS,
        HALF_SPLIT,
    ] {
        l.validate().unwrap();
        for kinds in 0..4 {
            for c in [None, Some(&custom), Some(&only_fragment)] {
                validate(&forward_shader(l, kinds, false, c));
            }
        }
    }
    validate(CULL_SHADER);
    validate(COMPACT_SHADER);
    validate(&blit_shader(false));
    validate(&blit_shader(true));
    validate(CLEAR_SHADER);
    // A broken custom shader is rejected with a message, not a panic.
    let broken = CustomShader::new(
        "broken",
        "fn fragment_hook(in: VsOut) -> f32 { return undefined_thing; }",
    );
    let e = validate_wgsl(&forward_shader(ATLAS, 0, false, Some(&broken))).unwrap_err();
    assert!(e.contains("undefined_thing") || e.contains("fragment_hook"), "{e}");
}

/// Regression: naga accepts a custom shader that declares its own resources, but the
/// forward pipeline layout lacks them, so the pipeline is invalid. Native backends report
/// that through the error scope at once; browser WebGPU only later, and meanwhile every
/// frame drawing with it was lost. Such shaders are now rejected before any GPU work.
#[test]
fn custom_shaders_cannot_declare_resources() {
    let hook = "fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> { return c * extra; }";
    for decl in [
        "@group(2) @binding(0) var<uniform> extra: vec4<f32>;",
        "@group(1) @binding(11) var<uniform> extra: vec4<f32>;",
        "@group(0) @binding(1) var<storage, read> extra_buf: array<vec4<f32>>;
             fn extra_at() -> vec4<f32> { return extra_buf[0]; }
             const extra = vec4<f32>(1.0);",
    ] {
        let custom = CustomShader::new(
            "own",
            format!(
                "{decl}
{hook}"
            ),
        );
        let src = forward_shader(InstanceTransform::LAYOUT, 0, false, Some(&custom));
        validate(&src); // naga alone accepts it
        for glsl_es_300 in [false, true] {
            let e = validate_custom_wgsl(&src, glsl_es_300).unwrap_err();
            assert!(e.contains("extra") && e.contains("cannot declare resources"), "{e}");
        }
    }
    // Private variables and the template's own resources are fine.
    let ok = CustomShader::new(
        "ok",
        "var<private> k: vec4<f32> = vec4<f32>(0.5);
             fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> {
                 return c * k * material.base_color * sample_base(in.uv, 0) + view.ambient;
}
",
    );
    for layered in [false, true] {
        let src = forward_shader(InstanceTransform::LAYOUT, u8::from(layered), false, Some(&ok));
        for glsl_es_300 in [false, true] {
            assert_eq!(validate_custom_wgsl(&src, glsl_es_300), Ok(None));
        }
    }
}

/// Regression: `var<workgroup>` passed validation. WGSL allows workgroup memory in compute
/// shaders only, but naga accepts it in any stage, and the hooks run in the vertex and
/// fragment stages, where backends disagree: Metal ran such a shader, wgpu's GL backend
/// failed to translate it ("doesn't support COMPUTE_SHADER" on ANGLE / GLES 3.0), browsers
/// reject it (asynchronously: frames drawn with it are lost until then). It is now
/// rejected up front on every backend, used or not. So are pipeline constants (`override`)
/// without a default: the forward pipeline sets none, so creating it would fail.
#[test]
fn custom_shaders_cannot_use_workgroup_memory_or_unset_overrides() {
    let fragment = |body: &str| format!("fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> {{ {body} }}");
    for (wgsl, expected) in [
        (
            format!(
                "var<workgroup> tile: array<vec4<f32>, 4>;\n{}",
                fragment("tile[0] = c; return tile[0];")
            ),
            "`var<workgroup> tile`",
        ),
        (
            "var<workgroup> clip: vec4<f32>;\n\
                 fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {\n\
                 \x20   var o = out;\n    clip = o.clip;\n    o.clip = clip * 0.5;\n    return o;\n}\n"
                .to_string(),
            "`var<workgroup> clip`",
        ),
        (
            format!("var<workgroup> unused: u32;\n{}", fragment("return c;")),
            "`var<workgroup> unused`",
        ),
        (
            format!("override strength: f32;\n{}", fragment("return c * strength;")),
            "`override strength`",
        ),
    ] {
        let custom = CustomShader::new("portability", wgsl);
        for layered in [false, true] {
            let src = forward_shader(InstanceTransform::LAYOUT, u8::from(layered), false, Some(&custom));
            validate(&src); // naga alone accepts it
            for glsl_es_300 in [false, true] {
                let e = validate_custom_wgsl(&src, glsl_es_300).unwrap_err();
                assert!(e.contains(expected), "{e}");
            }
        }
    }
    // Private variables and overrides with a default are portable.
    let ok = CustomShader::new(
        "ok",
        format!(
            "override strength: f32 = 0.5;\nvar<private> k: vec4<f32>;\n{}",
            fragment("k = c; return k * strength;")
        ),
    );
    let src = forward_shader(InstanceTransform::LAYOUT, 0, false, Some(&ok));
    for glsl_es_300 in [false, true] {
        assert_eq!(validate_custom_wgsl(&src, glsl_es_300), Ok(None));
    }
}

/// Custom shaders calling WGSL built-ins GLSL ES 3.00 lacks (or anything naga cannot
/// translate to it) do not compile on WebGL2 / GLES 3.0 devices: there they are rejected up
/// front — used or not — with a message naming the construct. Everywhere else they run as
/// they did before the graphics upgrade (rejecting them there changed the pixels of shaders
/// that worked), and the same finding comes back as a portability warning. The built-ins naga polyfills for
/// GLSL ES 3.00 raise neither.
#[test]
fn custom_shaders_using_what_webgl2_lacks_are_rejected_there_and_warned_elsewhere() {
    let fragment = |body: &str| format!("fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> {{ {body} }}");
    let cases = [
        (
            fragment("return c * f32(countOneBits(u32(c.r * 255.0)));"),
            "`countOneBits`",
        ),
        (fragment("return c * f32(reverseBits(u32(c.g)));"), "`reverseBits`"),
        (
            fragment("return c * f32(extractBits(u32(c.g), 1u, 2u));"),
            "`extractBits`",
        ),
        (
            fragment("return c * f32(insertBits(u32(c.g), 1u, 1u, 2u));"),
            "`insertBits`",
        ),
        (
            fragment("return c * f32(firstLeadingBit(u32(c.g)));"),
            "`firstLeadingBit`",
        ),
        (
            fragment("return c * f32(firstTrailingBit(u32(c.g)));"),
            "`firstTrailingBit`",
        ),
        (
            fragment("return c * f32(countTrailingZeros(u32(c.g)));"),
            "`countTrailingZeros`",
        ),
        (fragment("return c * ldexp(c.r, i32(c.g));"), "`ldexp`"),
        (fragment("return c * vec4<f32>(unpack4xU8(u32(c.g)));"), "`unpack4xU8`"),
        (
            fragment("return c * textureGather(0, base_tex, base_sampler, in.uv);"),
            "`textureGather`",
        ),
        (
            format!(
                "fn my_unused(x: u32) -> u32 {{ return countOneBits(x); }}\n{}",
                fragment("return c;")
            ),
            "`countOneBits`",
        ),
        (fragment("return c * f32(textureNumLevels(base_tex));"), "GLSL ES 3.00"),
        (fragment("return unpack4x8unorm(pack4x8unorm(c));"), "GLSL ES 3.00"),
    ];
    for (wgsl, expected) in cases {
        let custom = CustomShader::new("gles3", wgsl);
        let src = forward_shader(InstanceTransform::LAYOUT, 0, false, Some(&custom));
        validate(&src); // naga alone accepts it
        let e = validate_custom_wgsl(&src, true).expect_err(expected);
        assert!(e.contains(expected) && e.contains("GLES 3.0"), "{expected}: {e}");
        let w = validate_custom_wgsl(&src, false)
            .unwrap_or_else(|e| panic!("{expected}: rejected off GLSL ES 3.00: {e}"))
            .unwrap_or_else(|| panic!("{expected}: no warning"));
        assert!(
            w.contains(expected) && w.contains("WebGL2") && w.contains("builds on this device"),
            "{expected}: {w}"
        );
    }
    // Calls on constants are folded to literals by naga: nothing left for GLSL to lack.
    let folded = CustomShader::new(
        "folded",
        fragment("return c * f32(reverseBits(1u) + countOneBits(7u));"),
    );
    let src = forward_shader(InstanceTransform::LAYOUT, 0, false, Some(&folded));
    for glsl_es_300 in [false, true] {
        assert_eq!(validate_custom_wgsl(&src, glsl_es_300), Ok(None));
    }
    // Built-ins naga polyfills for GLSL ES 3.00 (or that GLSL ES 3.00 has) are fine.
    let portable = CustomShader::new(
        "portable",
        fragment(
            "let f = frexp(c.r); let m = modf(c.g);\n\
                 let bits = f32(countLeadingZeros(4u)) + unpack4x8unorm(7u).x + unpack4x8snorm(9u).y;\n\
                 let h = unpack2x16unorm(pack2x16unorm(c.xy)) + unpack2x16snorm(pack2x16snorm(c.zw));\n\
                 let d = dpdxFine(in.uv.x) + fwidthCoarse(in.uv.y) + dpdy(in.uv.x);\n\
                 return vec4<f32>(fma(c.r, 2.0, 1.0), f.fract + m.fract, bits + d, h.x) + \
                 textureSampleLevel(base_tex, base_sampler, in.uv, 0.0) * f32(textureDimensions(base_tex).x);",
        ),
    );
    for layered in [false, true] {
        let custom = if layered {
            CustomShader::new("portable", portable.wgsl.replace("in.uv, 0.0)", "in.uv, 0, 0.0)"))
        } else {
            portable.clone()
        };
        let src = forward_shader(InstanceTransform::LAYOUT, u8::from(layered), false, Some(&custom));
        for glsl_es_300 in [false, true] {
            assert_eq!(validate_custom_wgsl(&src, glsl_es_300), Ok(None), "layered {layered}");
        }
    }
    // The built-in shader itself, for every layout and texture kind.
    for l in [InstanceTransform::LAYOUT, InstanceHalf::LAYOUT, ATLAS] {
        for layered in [false, true] {
            let (module, info) = parse_and_validate(&forward_shader(l, u8::from(layered), false, None)).unwrap();
            assert_eq!(gles3_translation_error(&module, &info), None, "{}", l.name);
            assert_eq!(gles3_missing_builtin(&module), None);
        }
    }
}

/// The generated accessors read the attributes the layout declares.
#[test]
fn generated_accessors_use_the_declared_attributes() {
    let src = instance_wgsl(ATLAS);
    for line in [
        "@location(4) a0: vec3<f32>",
        "@location(5) a1: f32",
        "@location(6) a2: vec4<f32>",
        "@location(7) custom0: vec4<f32>",
        "@location(8) a4: u32",
        "@location(9) custom7: vec2<u32>",
        "@location(10) a6: vec2<f32>",
        "return inst.a2;",
        "return i32(inst.a4);",
        "fn instance_custom0(inst: InstanceInput) -> vec4<f32> {\n    return inst.custom0;",
        "return vec4<f32>(vec2<f32>(inst.custom7), 0.0, 0.0);",
        "fn instance_custom3(inst: InstanceInput) -> vec4<f32> {\n    return vec4<f32>(0.0);",
        "trs(inst.a0, mat3x3<f32>",
        "vec3<f32>(inst.a6, 0.0))",
    ] {
        assert!(src.contains(line), "missing `{line}` in\n{src}");
    }
    let half = instance_wgsl(InstanceHalf::LAYOUT);
    assert!(
        half.contains("return trs(inst.a0.xyz, quat_to_mat3(inst.a1), vec3<f32>(inst.a0.w));"),
        "{half}"
    );
}

#[test]
fn uniform_sizes_match_wgsl() {
    assert_eq!(
        std::mem::size_of::<GpuView>(),
        64 + 16 * 3 + 32 * (MAX_DIR_LIGHTS + MAX_POINT_LIGHTS) + 576 + 64 + 16
    );
    assert_eq!(std::mem::size_of::<GpuView>(), 1408);
    assert_eq!(std::mem::size_of::<GpuMaterial>(), 112);
    assert_eq!(std::mem::size_of::<GpuCullParams>(), 32);
    assert_eq!(std::mem::size_of::<GpuFrustum>(), 112);
    // Dynamic offsets of the `frusta` window must be aligned (256 at most in WebGPU).
    assert!((CULL_VIEWS * std::mem::size_of::<GpuFrustum>()).is_multiple_of(256));
    assert_eq!(std::mem::size_of::<GpuCompactParams>(), 16);
    assert_eq!(std::mem::size_of::<GpuCullJob>(), 64);
}

/// Every member of the forward template's `View` sits where `GpuView` writes it (graphics
/// spec §3.3): the template is parsed with naga and each member's offset compared with the
/// Rust field's, by name.
#[test]
fn gpu_view_matches_wgsl() {
    use std::mem::offset_of;
    let src = forward_shader(InstanceTransform::LAYOUT, 0, false, None);
    let module = naga::front::wgsl::parse_str(&src).unwrap();
    let (_, view) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("View"))
        .expect("View struct");
    let naga::TypeInner::Struct { members, span } = &view.inner else {
        panic!("View is a struct")
    };
    assert_eq!(*span as usize, std::mem::size_of::<GpuView>());
    let rust = [
        ("view_proj", offset_of!(GpuView, view_proj)),
        ("camera_pos", offset_of!(GpuView, camera_pos)),
        ("ambient", offset_of!(GpuView, ambient)),
        ("counts", offset_of!(GpuView, counts)),
        ("dir_lights", offset_of!(GpuView, dir_lights)),
        ("point_lights", offset_of!(GpuView, point_lights)),
        ("view", offset_of!(GpuView, view)),
        ("proj", offset_of!(GpuView, proj)),
        ("inv_view_proj", offset_of!(GpuView, inv_view_proj)),
        ("inv_proj", offset_of!(GpuView, inv_proj)),
        ("viewport", offset_of!(GpuView, viewport)),
        ("target_size", offset_of!(GpuView, target_size)),
        ("depth", offset_of!(GpuView, depth)),
        ("output", offset_of!(GpuView, output)),
        ("exposure", offset_of!(GpuView, exposure)),
        ("shadow_view_proj", offset_of!(GpuView, shadow_view_proj)),
        ("shadow_params", offset_of!(GpuView, shadow_params)),
        ("shadow_info", offset_of!(GpuView, shadow_info)),
        ("env_params", offset_of!(GpuView, env_params)),
        ("env_rotation", offset_of!(GpuView, env_rotation)),
        ("sky_rotation", offset_of!(GpuView, sky_rotation)),
        ("sky_params", offset_of!(GpuView, sky_params)),
        ("inv_proj_rot", offset_of!(GpuView, inv_proj_rot)),
        ("sky_ground", offset_of!(GpuView, sky_ground)),
        ("globals", offset_of!(GpuView, globals)),
    ];
    assert_eq!(members.len(), rust.len(), "every WGSL member has a Rust field");
    for (member, (name, offset)) in members.iter().zip(rust) {
        assert_eq!(member.name.as_deref(), Some(name), "member order");
        assert_eq!(member.offset as usize, offset, "offset of `{name}`");
    }
    // The lights too.
    for (name, fields) in [
        (
            "DirLight",
            [offset_of!(GpuDirLight, direction), offset_of!(GpuDirLight, color)],
        ),
        (
            "PointLight",
            [
                offset_of!(GpuPointLight, position_range),
                offset_of!(GpuPointLight, color),
            ],
        ),
    ] {
        let (_, t) = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some(name))
            .unwrap();
        let naga::TypeInner::Struct { members, span } = &t.inner else {
            panic!()
        };
        assert_eq!(*span, 32);
        let offsets: Vec<usize> = members.iter().map(|m| m.offset as usize).collect();
        assert_eq!(offsets, fields, "{name}");
    }
    // `VIEW_WGSL` (render nodes, overlays) declares the same struct.
    assert!(crate::VIEW_WGSL.starts_with(VIEW_STRUCTS));
}

/// Regression: `Unorm8x4Bgra` reached wgpu's GL backend, which cannot express it (WebGL2 /
/// GLES: INVALID_VALUE and garbage colors; ANGLE: a crash). It is now fetched as `Unorm8x4`
/// and swizzled in the generated shader — for `Custom(n)` attributes too (their
/// `instance_customN` accessor used to return the fetched BGRA bytes with red and blue
/// swapped).
#[test]
fn bgra_instance_colors_are_emulated() {
    const LAYOUT: &InstanceLayout = &InstanceLayout {
        name: "Bgra",
        stride: 20,
        attributes: &[
            InstanceAttribute::new(InstanceSemantic::Translation, F::Float32x3, 0),
            InstanceAttribute::new(InstanceSemantic::Color, F::Unorm8x4Bgra, 12),
            InstanceAttribute::new(InstanceSemantic::Custom(1), F::Unorm8x4Bgra, 16),
        ],
    };
    LAYOUT.validate().expect("valid layout");
    let attrs = instance_attributes(LAYOUT);
    assert!(attrs.iter().all(|a| a.format != F::Unorm8x4Bgra));
    assert_eq!(attrs[1].format, F::Unorm8x4);
    assert_eq!(attrs[2].format, F::Unorm8x4);
    let src = instance_wgsl(LAYOUT);
    assert!(src.contains("return inst.a1.zyxw;"), "{src}");
    assert!(src.contains("@location(6) custom1: vec4<f32>"), "{src}");
    assert!(
        src.contains("fn instance_custom1(inst: InstanceInput) -> vec4<f32> {\n    return inst.custom1.zyxw;"),
        "{src}"
    );
    let custom = CustomShader::new(
        "c1",
        "fn fragment_hook(in: VsOut, c: vec4<f32>) -> vec4<f32> { return c; }\n\
             fn vertex_hook(v: VertexInput, inst: InstanceInput, out: VsOut) -> VsOut {\n\
             \x20   var o = out;\n    o.custom = instance_custom1(inst) + inst.custom1;\n    return o;\n}\n",
    );
    validate(&forward_shader(LAYOUT, 0, false, None));
    validate(&forward_shader(LAYOUT, 0, false, Some(&custom)));
}

/// Exact `(format, offset, location)` of every built-in layout: a wrong offset or format
/// (e.g. a tint read from the matrix) would still validate and render something.
#[test]
fn instance_attributes_match_the_structs() {
    let tuples = |l: &InstanceLayout| {
        instance_attributes(l)
            .iter()
            .map(|a| (a.format, a.offset, a.shader_location))
            .collect::<Vec<_>>()
    };
    let matrix = |extra: &[(F, u64, u32)]| {
        let mut v: Vec<_> = (0..4).map(|c| (F::Float32x4, c * 16, 4 + c as u32)).collect();
        v.extend_from_slice(extra);
        v
    };
    assert_eq!(tuples(InstanceTransform::LAYOUT), matrix(&[]));
    assert_eq!(tuples(InstanceTransformColor::LAYOUT), matrix(&[(F::Float32x4, 64, 8)]));
    assert_eq!(
        tuples(InstanceCompact::LAYOUT),
        [(F::Float32x3, 0, 4), (F::Float32, 12, 5), (F::Float32x4, 16, 6)]
    );
    assert_eq!(
        tuples(InstancePacked::LAYOUT),
        [
            (F::Float32x3, 0, 4),
            (F::Float32, 12, 5),
            (F::Snorm16x4, 16, 6),
            (F::Unorm8x4, 24, 7),
            (F::Uint32, 28, 8)
        ]
    );
    assert_eq!(
        tuples(InstanceHalf::LAYOUT),
        [(F::Float16x4, 0, 4), (F::Snorm16x4, 8, 5)]
    );
    // Custom attributes get locations too (custom shaders read them).
    assert_eq!(tuples(ATLAS)[3], (F::Float32x4, 32, 7));
    assert_eq!(tuples(ATLAS).len(), 7);
    // Byte offsets inside the Rust structs.
    assert_eq!(std::mem::offset_of!(InstanceTransformColor, color), 64);
    assert_eq!(std::mem::offset_of!(InstanceCompact, rotation), 16);
    assert_eq!(std::mem::offset_of!(InstancePacked, rotation), 16);
    assert_eq!(std::mem::offset_of!(InstancePacked, color), 24);
    assert_eq!(std::mem::offset_of!(InstancePacked, layer), 28);
    assert_eq!(std::mem::offset_of!(InstanceHalf, rotation), 8);
}
