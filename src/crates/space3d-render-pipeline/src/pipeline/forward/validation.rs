//! Custom shader resource checks and GLSL ES 3.00 portability diagnostics.

use crate::output::OutputEncoding;
use crate::pipeline::{output_constants, parse_and_validate};

/// WGSL built-in functions GLSL ES 3.00 — WebGL2, and GLES 3.0 devices through wgpu's GL
/// backend — lacks: GLSL ES 3.10 brought them. naga's GLSL backend emits them regardless of the
/// version (it polyfills `frexp`, `countLeadingZeros`, `fma` and the fine/coarse derivatives,
/// and refuses `pack4x8snorm`/`pack4x8unorm` itself), so the GL driver fails to compile the
/// shader — only on those devices, and in the browser only once the pipeline is created.
const GLES3_MISSING: [(naga::MathFunction, &str); 12] = {
    use naga::MathFunction as M;
    [
        (M::CountOneBits, "countOneBits"),
        (M::ReverseBits, "reverseBits"),
        (M::ExtractBits, "extractBits"),
        (M::InsertBits, "insertBits"),
        (M::FirstTrailingBit, "firstTrailingBit"),
        (M::FirstLeadingBit, "firstLeadingBit"),
        (M::CountTrailingZeros, "countTrailingZeros"),
        (M::Ldexp, "ldexp"),
        (M::Dot4I8Packed, "dot4I8Packed"),
        (M::Dot4U8Packed, "dot4U8Packed"),
        (M::Unpack4xI8, "unpack4xI8"),
        (M::Unpack4xU8, "unpack4xU8"),
    ]
};

/// The first built-in function of [`GLES3_MISSING`] (or `textureGather*`, also GLSL ES 3.10)
/// any function of `module` calls, used or not.
pub(in crate::pipeline) fn gles3_missing_builtin(module: &naga::Module) -> Option<&'static str> {
    let functions = module
        .functions
        .iter()
        .map(|(_, f)| f)
        .chain(module.entry_points.iter().map(|e| &e.function));
    for f in functions {
        for (_, e) in f.expressions.iter() {
            match *e {
                naga::Expression::Math { fun, .. } => {
                    if let Some((_, name)) = GLES3_MISSING.iter().find(|(m, _)| *m == fun) {
                        return Some(name);
                    }
                }
                naga::Expression::ImageSample { gather: Some(_), .. } => return Some("textureGather"),
                _ => {}
            }
        }
    }
    None
}

/// Translate the forward entry points (`vs_main`, `fs_main`) to GLSL ES 3.00 the way wgpu's GL
/// backend does on WebGL2 (overrides at their defaults); the error, if naga refuses (image
/// queries GLSL ES lacks such as `textureNumLevels`, `pack4x8snorm`, …).
pub fn gles3_translation_error(module: &naga::Module, info: &naga::valid::ModuleInfo) -> Option<String> {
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
    // Every output encoding: the fragment tail differs per `S3D_OUTPUT` value.
    let outputs = [
        OutputEncoding::Linear,
        OutputEncoding::ManualSrgb,
        OutputEncoding::Tonemapped,
    ];
    let stages = outputs.into_iter().flat_map(|output| {
        [
            (naga::ShaderStage::Vertex, "vs_main", output),
            (naga::ShaderStage::Fragment, "fs_main", output),
        ]
    });
    for (stage, entry_point, output) in stages {
        let key_constants = output_constants(output);
        let constants: naga::back::PipelineConstants = key_constants.0[..key_constants.1]
            .iter()
            .map(|(k, v)| (k.to_string(), *v))
            .collect();
        let translated =
            naga::back::pipeline_constants::process_overrides(module, info, Some((stage, entry_point)), &constants)
                .map_err(|e| e.to_string())
                .and_then(|(module, info)| {
                    let pipeline = glsl::PipelineOptions {
                        shader_stage: stage,
                        entry_point: entry_point.to_string(),
                        multiview: None,
                    };
                    let mut out = String::new();
                    let policies = naga::proc::BoundsCheckPolicies::default();
                    glsl::Writer::new(&mut out, &module, &info, &options, &pipeline, policies)
                        .and_then(|mut w| w.write().map(drop))
                        .map_err(|e| e.to_string())
                });
        if let Err(e) = translated {
            return Some(format!("{stage:?} stage ({output:?} output): {e}"));
        }
    }
    None
}

/// Resources the forward template declares, `(group, binding, name)`: the only ones in the
/// forward pipeline layout, so the only ones a custom shader can use.
const TEMPLATE_RESOURCES: [(u32, u32, &str); 18] = [
    (0, 0, "view"),
    (0, 1, "s3d_env_specular"),
    (0, 2, "s3d_env_irradiance"),
    (0, 3, "s3d_brdf_lut"),
    (0, 4, "s3d_env_sampler"),
    (0, 5, "s3d_shadow_map"),
    (0, 6, "s3d_shadow_sampler"),
    (1, 0, "material"),
    (1, 1, "base_tex"),
    (1, 2, "base_sampler"),
    (1, 3, "s3d_normal_tex"),
    (1, 4, "s3d_normal_sampler"),
    (1, 5, "s3d_mr_tex"),
    (1, 6, "s3d_mr_sampler"),
    (1, 7, "s3d_occlusion_tex"),
    (1, 8, "s3d_occlusion_sampler"),
    (1, 9, "s3d_emissive_tex"),
    (1, 10, "s3d_emissive_sampler"),
];

/// naga validation ([`parse_and_validate`]) of a forward shader with a custom shader spliced in,
/// plus what naga accepts but the forward pipeline cannot run the same way on every backend.
///
/// Rejected on every backend (`Err`):
///
/// * resources of its own: the pipeline layout has no bindings for them, so the pipeline
///   fails validation;
/// * workgroup memory (`var<workgroup>`, used or not): WGSL allows it in compute shaders only,
///   naga in any stage, and backends disagree about it in the vertex and fragment stages the
///   hooks run in (Metal accepts it, GL and browsers reject it);
/// * any other address space but `function` and `private` (immediates, mesh and ray-tracing
///   payloads: optional capabilities the forward pipeline does not use);
/// * pipeline constants (`override`) without a default: the forward pipeline sets none, so
///   creating it fails.
///
/// What GLSL ES 3.00 (WebGL2, GLES 3.0) cannot run — the built-in functions of
/// [`GLES3_MISSING`] and `textureGather*`, and anything else naga cannot translate to GLSL
/// ES 3.00 (`textureNumLevels`, `textureNumSamples`, `pack4x8snorm`, `pack4x8unorm`, …) — is
/// rejected only when `glsl_es_300` (the device is such a GL device: the driver would fail to
/// compile it, in the browser only once the pipeline exists). Elsewhere Metal, Vulkan, DX12,
/// WebGPU and GLES 3.1+ run it, so the shader builds and draws exactly as before; the
/// portability problem comes back as `Ok(Some(warning))` (reported through
/// `Renderer::shader_warning`), so it still shows up on the machine the shader is
/// written on.
///
/// Detected here synchronously, because on browser WebGPU the error scope around pipeline
/// creation only answers later (see [`crate::pipeline::Pipelines::poll_pending`]): until then every frame
/// drawing with the invalid pipeline is lost.
pub(in crate::pipeline) fn validate_custom_wgsl(src: &str, glsl_es_300: bool) -> Result<Option<String>, String> {
    use naga::AddressSpace as A;
    let (module, info) = parse_and_validate(src)?;
    for (_, g) in module.global_variables.iter() {
        let name = g.name.as_deref().unwrap_or("<unnamed>");
        match g.space {
            A::Function | A::Private => {}
            A::WorkGroup => {
                return Err(format!(
                    "custom shaders cannot use workgroup memory: `var<workgroup> {name}` exists \
                     only in compute shaders, and the hooks run in the vertex and fragment stages \
                     (use `var<private>` for per-invocation state)"
                ));
            }
            A::Uniform | A::Storage { .. } | A::Handle => {
                let template = g
                    .binding
                    .as_ref()
                    .is_some_and(|b| TEMPLATE_RESOURCES.contains(&(b.group, b.binding, name)));
                if !template {
                    let at = g.binding.as_ref().map_or(String::new(), |b| {
                        format!(" at @group({}) @binding({})", b.group, b.binding)
                    });
                    return Err(format!(
                        "custom shaders cannot declare resources: `{name}` ({:?}){at} is not bound \
                         by the forward pipeline (only `view`, the `s3d_env_*` / `s3d_brdf_lut` / \
                         `s3d_shadow_*` lighting inputs, `material`, `base_tex`, `base_sampler` and the \
                         `s3d_*_tex` / `s3d_*_sampler` material maps are)",
                        g.space
                    ));
                }
            }
            space => {
                return Err(format!(
                    "custom shaders cannot declare `{name}` in the {space:?} address space: \
                     only `var<private>` globals (and the template's resources) are portable to \
                     every backend"
                ));
            }
        }
    }
    for (_, o) in module.overrides.iter() {
        if o.init.is_none() {
            let name = o.name.as_deref().unwrap_or("<unnamed>");
            return Err(format!(
                "custom shaders cannot declare pipeline constants without a default: \
                 `override {name}` needs one (`override {name}: T = value;`), since the forward \
                 pipeline sets no constants"
            ));
        }
    }
    let gles3 = if let Some(name) = gles3_missing_builtin(&module) {
        format!("it uses `{name}`, which GLSL ES 3.00 lacks")
    } else if let Some(e) = gles3_translation_error(&module, &info) {
        format!("it does not translate to GLSL ES 3.00: {e}")
    } else {
        return Ok(None);
    };
    if glsl_es_300 {
        Err(format!(
            "custom shader cannot build on this device, which compiles GLSL ES 3.00 like WebGL2 \
             and GLES 3.0: {gles3}"
        ))
    } else {
        Ok(Some(format!(
            "custom shader builds on this device but not on WebGL2 / GLES 3.0 (GLSL ES 3.00), \
             where its draws use the built-in shader: {gles3}"
        )))
    }
}
