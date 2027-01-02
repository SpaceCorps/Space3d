//! Compile forward variants and publish completed worker builds to the render-thread cache.

use super::compose::ext_location;
use super::{SUN_FORMAT, forward_shader, validate_custom_wgsl};
use crate::arena::{EXT_VERTEX_SIZE, VERTEX_ATTRIBUTES, VERTEX_SIZE, ext_attributes};
use crate::material::BlendMode;
use crate::pipeline::instance::instance_attributes;
use crate::pipeline::{CLASS_BLEND, CLASS_DOUBLE_SIDED, DEPTH_FORMAT, PassKind, PipelineKey, Pipelines};
use std::borrow::Cow;

use crate::pipeline::build::{Built, Job, Outcome};
impl Pipelines {
    /// Active forward variants, excluding superseded shader generations
    /// that a worker may still be finishing.
    pub fn warming_count(&self) -> usize {
        self.forward
            .values()
            .filter(|v| matches!(v, crate::pipeline::Forward::Building))
            .count()
    }

    /// Forward and depth pipelines built so far (tests).
    #[cfg(any(test, feature = "test-support"))]
    pub fn pipeline_counts(&self) -> (usize, usize) {
        (
            self.forward
                .values()
                .filter(|v| !matches!(v, crate::pipeline::Forward::Building))
                .count(),
            self.depth.len(),
        )
    }
}

/// What error scopes will say, where they do not answer at once.
#[cfg(not(target_arch = "wasm32"))]
type Later = futures::future::BoxFuture<'static, Option<String>>;
#[cfg(target_arch = "wasm32")]
type Later = futures::future::LocalBoxFuture<'static, Option<String>>;

/// Run `make`; with `catch`, inside validation and internal error scopes (a backend's shader
/// translation failure is an internal error), so that its errors come back from here and never
/// reach the uncaptured-error handler. Native backends answer at once, the browser later: then
/// what was made comes with the answer to wait for.
fn caught<T>(device: &wgpu::Device, catch: bool, make: impl FnOnce() -> T) -> Result<(T, Option<Later>), String> {
    let scopes = catch.then(|| {
        (
            device.push_error_scope(wgpu::ErrorFilter::Validation),
            device.push_error_scope(wgpu::ErrorFilter::Internal),
        )
    });
    let made = make();
    let Some((validation, internal)) = scopes else {
        return Ok((made, None));
    };
    // Scopes pop innermost first.
    let (internal, validation) = (internal.pop(), validation.pop());
    let mut error: Later = Box::pin(async move {
        match internal.await {
            Some(e) => Some(e.to_string()),
            None => validation.await.map(|e| e.to_string()),
        }
    });
    match futures::FutureExt::now_or_never(&mut error) {
        Some(Some(e)) => Err(e),
        Some(None) => Ok((made, None)),
        None => Ok((made, Some(error))),
    }
}

impl Job {
    /// Compile the forward (or G-buffer) pipeline `key`. Custom shaders are validated with naga
    /// first (including that they declare no resources the layout lacks; see
    /// [`validate_custom_wgsl`] for what is rejected and what only warned about) and built
    /// inside error scopes. Where those do not answer immediately (browser WebGPU), the pipeline
    /// comes with its pending result (for [`Pipelines::poll_pending`]).
    pub(in crate::pipeline) fn compile_forward(&self, key: PipelineKey) -> Outcome {
        let (device, layout) = (&self.device, self.layout);
        let custom = self.custom.as_deref();
        let (_, kinds, ext, _, _) = key.module_key();
        let mut warning = None;
        let mut module_error = None;
        let module = self.module.get_or_init(|| {
            let source = forward_shader(layout, kinds, ext, custom);
            if custom.is_some() {
                warning = validate_custom_wgsl(&source, self.glsl_es_300)?;
            }
            let (module, error) = caught(device, custom.is_some(), || {
                device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(custom.map_or(layout.name, |c| c.name.as_str())),
                    source: wgpu::ShaderSource::Wgsl(Cow::Owned(source)),
                })
            })?;
            module_error = error;
            Ok(module)
        });
        let module = module.as_ref().map_err(String::clone)?;
        let inst_attrs = instance_attributes(layout);
        let ext_attrs = ext_attributes(ext_location(layout));
        let mode = BlendMode::from_class(key.class);
        let sun = matches!(key.pass, PassKind::GBufferSun | PassKind::GBufferSunAo);
        let indirect = matches!(key.pass, PassKind::GBufferAo | PassKind::GBufferSunAo);
        let gbuffer = sun || indirect || key.pass == PassKind::GBuffer;
        // (Transparent classes without mode bits are the legacy alpha-blended class.)
        let blend = if key.class & CLASS_BLEND != 0 {
            mode.blend_state().or(Some(wgpu::BlendState::ALPHA_BLENDING))
        } else {
            None
        };
        let (constants, n) = key.constants();
        let vertex_buffers = [
            Some(wgpu::VertexBufferLayout {
                array_stride: VERTEX_SIZE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &VERTEX_ATTRIBUTES,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: layout.stride as u64,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &inst_attrs,
            }),
            Some(wgpu::VertexBufferLayout {
                array_stride: EXT_VERTEX_SIZE,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &ext_attrs,
            }),
        ];
        let cache = space3d_pipeline_cache::of(device);
        let descriptor = wgpu::RenderPipelineDescriptor {
            label: Some(layout.name),
            layout: Some(&self.pipeline_layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &vertex_buffers[..if ext { 3 } else { 2 }],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: if key.class & CLASS_DOUBLE_SIDED != 0 {
                    None
                } else {
                    Some(wgpu::Face::Back)
                },
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(blend.is_none() && !gbuffer),
                // The depth of a camera is reversed: nearer is more.
                depth_compare: Some(if gbuffer {
                    wgpu::CompareFunction::GreaterEqual
                } else {
                    wgpu::CompareFunction::Greater
                }),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: key.samples,
                alpha_to_coverage_enabled: mode == BlendMode::AlphaMask && key.samples > 1,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(match (gbuffer, sun) {
                    (_, true) if indirect => "fs_gbuffer_sun_ao",
                    (_, true) => "fs_gbuffer_sun",
                    (true, false) if indirect => "fs_gbuffer_ao",
                    (true, false) => "fs_gbuffer",
                    _ => "fs_main",
                }),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants[..n],
                    ..Default::default()
                },
                targets: &[
                    Some(wgpu::ColorTargetState {
                        format: key.format,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    (sun || indirect).then_some(wgpu::ColorTargetState {
                        format: SUN_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                    (sun || indirect).then_some(wgpu::ColorTargetState {
                        format: SUN_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ][..1 + usize::from(sun) + usize::from(indirect)],
            }),
            multiview_mask: None,
            cache: cache.as_ref(),
        };
        let (pipeline, pipeline_error) =
            caught(device, custom.is_some(), || device.create_render_pipeline(&descriptor))?;
        let error = (module_error.is_some() || pipeline_error.is_some()).then(|| {
            space3d_tasks::spawn(async move {
                for error in [module_error, pipeline_error].into_iter().flatten() {
                    if let Some(e) = error.await {
                        return Some(e);
                    }
                }
                None
            })
        });
        Ok(Built {
            pipeline,
            warning,
            error,
        })
    }
}
