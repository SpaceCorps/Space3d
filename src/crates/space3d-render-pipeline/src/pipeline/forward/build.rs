//! Compile forward variants and publish completed worker builds to the render-thread cache.

use super::compose::ext_location;
use super::{SUN_FORMAT, forward_shader, validate_custom_wgsl};
use crate::arena::{EXT_VERTEX_SIZE, VERTEX_ATTRIBUTES, VERTEX_SIZE, ext_attributes};
use crate::instance::InstanceLayout;
use crate::material::BlendMode;
use crate::pipeline::instance::instance_attributes;
use crate::pipeline::{
    CLASS_BLEND, CLASS_DOUBLE_SIDED, DEPTH_FORMAT, KIND_COLOR_LAYERED, KIND_DATA_LAYERED, ModuleKey, PassKind,
    PipelineKey, Pipelines,
};
use crate::shader::CustomShader;
use std::borrow::Cow;
use std::sync::Arc;

impl Pipelines {
    /// Forward and depth pipelines built so far (tests).
    #[cfg(any(test, feature = "test-support"))]
    pub fn pipeline_counts(&self) -> (usize, usize) {
        (self.forward.len(), self.depth.len())
    }
    fn forward_build(&self, key: PipelineKey) -> ForwardBuild {
        let kinds = key.module_key().1;
        ForwardBuild {
            layout: self.layouts[key.layout as usize],
            pipeline_layout: self.layouts_by_texture[(kinds & (KIND_COLOR_LAYERED | KIND_DATA_LAYERED)) as usize]
                .clone(),
            glsl_es_300: self.glsl_es_300,
            module: self.shaders.get(&key.module_key()).cloned(),
            warning: None,
        }
    }

    fn remember_module(&mut self, key: PipelineKey, build: ForwardBuild) {
        if let Some(warning) = build.warning {
            self.custom_warned(key, warning);
        }
        if let Some(module) = build.module {
            self.shaders.entry(key.module_key()).or_insert(module);
        }
    }

    pub(in crate::pipeline) fn build_forward(
        &mut self,
        device: &wgpu::Device,
        key: PipelineKey,
        custom: Option<&Arc<CustomShader>>,
    ) -> BuildResult {
        let mut build = self.forward_build(key);
        let result = build.compile(device, key, custom);
        if result.is_err() {
            self.shaders.remove(&key.module_key());
        }
        self.remember_module(key, build);
        result
    }

    /// Queue a speculative forward pipeline. A draw that wins the race still uses
    /// the ordinary synchronous path. Never wait for a worker or show a substitute.
    pub fn warm_forward(&mut self, device: &wgpu::Device, key: PipelineKey) {
        if self.forward.contains_key(&key) || self.warming.iter().any(|w| w.key == key) {
            return;
        }
        let source = if let Some((handle, version)) = key.shader {
            let Some((_, source)) = self.custom.get(&handle).filter(|(v, _)| *v == version) else {
                return;
            };
            Some(source.clone())
        } else {
            None
        };
        let device = device.clone();
        let mut build = self.forward_build(key);
        let task = space3d_tasks::spawn_compute(move || {
            let result = build.compile(&device, key, source.as_ref());
            (build, result)
        });
        self.warming.push(Warming { key, task });
    }

    pub(in crate::pipeline) fn poll_warming(&mut self) {
        let mut i = 0;
        while i < self.warming.len() {
            let task = &mut self.warming[i].task;
            if task.state() == space3d_tasks::TaskState::Pending {
                i += 1;
                continue;
            }
            let mut work = self.warming.swap_remove(i);
            // Only publish fully validated results. An error is handled by the
            // normal draw path with its diagnostics and fallback on first use.
            if let Some((build, Ok((pipeline, None)))) = work.task.poll()
                && !self.forward.contains_key(&work.key)
                && work.key.shader.is_none_or(|(h, v)| self.custom_version(h) == Some(v))
            {
                self.remember_module(work.key, build);
                self.forward.insert(work.key, pipeline);
            }
        }
    }

    /// Forward pipeline jobs the renderer has yet to collect.
    pub fn warming_count(&self) -> usize {
        self.warming.len()
    }
}

type BuildResult = Result<
    (
        wgpu::RenderPipeline,
        Option<(ModuleKey, space3d_tasks::Task<Option<String>>)>,
    ),
    String,
>;

pub(in crate::pipeline) struct Warming {
    pub(in crate::pipeline) key: PipelineKey,
    task: space3d_tasks::Task<(ForwardBuild, BuildResult)>,
}

// The worker owns just this variant's immutable layout and handles. Only
// the renderer modifies the live pipeline cache.
struct ForwardBuild {
    layout: &'static InstanceLayout,
    pipeline_layout: wgpu::PipelineLayout,
    glsl_es_300: bool,
    module: Option<wgpu::ShaderModule>,
    warning: Option<String>,
}

impl ForwardBuild {
    /// Validate custom WGSL with naga before opening wgpu error scopes.
    /// Browser WebGPU can return a pending validation result.
    fn compile(&mut self, device: &wgpu::Device, key: PipelineKey, custom: Option<&Arc<CustomShader>>) -> BuildResult {
        let layout = self.layout;
        let module_key = key.module_key();
        let cached = self.module.clone();
        let source = match cached {
            Some(_) => None,
            None => {
                let (_, kinds, ext, _, _) = module_key;
                let source = forward_shader(layout, kinds, ext, custom.map(|c| &**c));
                if custom.is_some()
                    && let Some(warning) = validate_custom_wgsl(&source, self.glsl_es_300)?
                {
                    self.warning = Some(warning);
                }
                Some(source)
            }
        };
        // Backend shader translation failures are internal errors, not validation errors.
        // (Pushed after every early return: the scopes must be popped in reverse order.)
        let scopes = custom.map(|_| {
            (
                device.push_error_scope(wgpu::ErrorFilter::Validation),
                device.push_error_scope(wgpu::ErrorFilter::Internal),
            )
        });
        let module = match cached {
            Some(m) => m,
            None => {
                let source = source.expect("generated when not cached");
                let label = custom.map_or(layout.name, |c| c.name.as_str());
                let m = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(label),
                    source: wgpu::ShaderSource::Wgsl(Cow::Owned(source)),
                });
                self.module = Some(m.clone());
                m
            }
        };
        let inst_attrs = instance_attributes(layout);
        let (_, _, ext, _, _) = module_key;
        let ext_attrs = ext_attributes(ext_location(layout));
        let mode = BlendMode::from_class(key.class);
        let sun = key.pass == PassKind::GBufferSun;
        let gbuffer = sun || key.pass == PassKind::GBuffer;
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
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some(layout.name),
            layout: Some(&self.pipeline_layout),
            vertex: wgpu::VertexState {
                module: &module,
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
                depth_compare: Some(if gbuffer {
                    wgpu::CompareFunction::LessEqual
                } else {
                    wgpu::CompareFunction::Less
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
                module: &module,
                entry_point: Some(match (gbuffer, sun) {
                    (_, true) => "fs_gbuffer_sun",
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
                    sun.then_some(wgpu::ColorTargetState {
                        format: SUN_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    }),
                ][..if sun { 2 } else { 1 }],
            }),
            multiview_mask: None,
            cache: None,
        });
        let Some((validation, internal)) = scopes else {
            return Ok((pipeline, None));
        };
        // Scopes pop innermost first.
        let (internal, validation) = (internal.pop(), validation.pop());
        let mut error = Box::pin(async move {
            match internal.await {
                Some(e) => Some(e.to_string()),
                None => validation.await.map(|e| e.to_string()),
            }
        });
        // Native backends resolve the scopes immediately; in the browser the result arrives
        // later: the pipeline is used meanwhile and replaced if it turns out to be invalid.
        match futures::FutureExt::now_or_never(&mut error) {
            Some(Some(e)) => {
                self.module = None;
                Err(e)
            }
            Some(None) => Ok((pipeline, None)),
            None => Ok((pipeline, Some((module_key, space3d_tasks::spawn(error))))),
        }
    }
}
