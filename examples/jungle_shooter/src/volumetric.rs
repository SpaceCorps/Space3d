//! Shafts of sunlight through the canopy: a render node that marches every pixel's ray through
//! the humid air and, at each step, asks the sun's shadow map whether the light gets there.
//! Beyond the shadow map a procedural canopy takes over.
//!
//! `view.globals`: x seconds, y wind, z strength of the shafts, w steps per ray.

use space3d::render::{
    DrawContext, FULLSCREEN_WGSL, OUTPUT_WGSL, PassTarget, PhaseSlot, PrepareContext, RenderNode, RenderPhase,
    SceneReads, VIEW_WGSL, scene_wgsl,
};

const MARCH: &str = r#"
@group(0) @binding(5) var my_shadow: texture_depth_2d;
@group(0) @binding(6) var my_shadow_compare: sampler_comparison;

const MY_REACH: f32 = 90.0;

fn my_hash(p: vec3<f32>) -> f32 {
    var q = fract(p * vec3<f32>(0.1031, 0.11369, 0.13787));
    q += dot(q, q.yzx + vec3<f32>(19.19));
    return fract((q.x + q.y) * q.z);
}

fn my_noise(p: vec3<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (vec3<f32>(3.0) - 2.0 * f);
    let a = mix(my_hash(i), my_hash(i + vec3<f32>(1.0, 0.0, 0.0)), u.x);
    let b = mix(my_hash(i + vec3<f32>(0.0, 1.0, 0.0)), my_hash(i + vec3<f32>(1.0, 1.0, 0.0)), u.x);
    let c = mix(my_hash(i + vec3<f32>(0.0, 0.0, 1.0)), my_hash(i + vec3<f32>(1.0, 0.0, 1.0)), u.x);
    let d = mix(my_hash(i + vec3<f32>(0.0, 1.0, 1.0)), my_hash(i + vec3<f32>(1.0, 1.0, 1.0)), u.x);
    return mix(mix(a, b, u.y), mix(c, d, u.y), u.z);
}

// The gaps of a canopy 32 m up, seen along the sun ray from `p`.
fn my_canopy(p: vec3<f32>, l: vec3<f32>) -> f32 {
    let t = max(32.0 - p.y, 0.0) / max(l.y, 0.2);
    let q = vec3<f32>(p.x + l.x * t, 0.0, p.z + l.z * t);
    let n = my_noise(q * 0.17) * 0.65 + my_noise(q * 0.43) * 0.35;
    return smoothstep(0.54, 0.68, n);
}

fn my_light(p: vec3<f32>, l: vec3<f32>) -> f32 {
    if (view.shadow_info.x == 0u) {
        return my_canopy(p, l);
    }
    let lp = view.shadow_view_proj * vec4<f32>(p, 1.0);
    let ndc = lp.xyz / lp.w;
    let edge = max(abs(ndc.x), abs(ndc.y));
    if (edge >= 1.0 || ndc.z >= 1.0) {
        return my_canopy(p, l);
    }
    let uv = ndc.xy * vec2<f32>(0.5, -0.5) + vec2<f32>(0.5);
    let near = textureSampleCompareLevel(my_shadow, my_shadow_compare, uv, clamp(ndc.z - view.shadow_params.x, 0.0, 1.0));
    if (edge < 0.8) {
        return near;
    }
    return mix(near, my_canopy(p, l), (edge - 0.8) * 5.0);
}

// The light of one pixel's ray, linear; `fs_main` (added per pass) encodes it.
fn my_march(in: FullscreenOut) -> vec4<f32> {
    let steps = u32(view.globals.w);
    if (steps == 0u || view.counts.x == 0u) {
        return vec4<f32>(0.0);
    }
    let px = vec2<i32>(in.pos.xy);
    let uv = s3d_scene_uv(in.pos.xy);
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let far = view.inv_proj_rot * vec4<f32>(ndc, 1.0, 1.0);
    let near = view.inv_proj_rot * vec4<f32>(ndc, 0.0, 1.0);
    let dir = normalize(far.xyz / far.w - near.xyz / near.w);
    let forward = -vec3<f32>(view.view[0][2], view.view[1][2], view.view[2][2]);
    let along = max(dot(dir, forward), 0.05);
    let reach = min(s3d_view_depth_at(px) / along, MY_REACH);

    let sun = view.dir_lights[0];
    let l = -sun.direction.xyz;
    let c = dot(dir, l);
    // Forward scattering: bright toward the sun, still visible from the side.
    let g = 0.62;
    let hg = (1.0 - g * g) / pow(1.0 + g * g - 2.0 * g * c, 1.5);
    let phase = 0.095 + 0.245 * hg;

    let dt = reach / f32(steps);
    let jitter = fract(52.9829189 * fract(dot(in.pos.xy, vec2<f32>(0.06711056, 0.00583715))));
    let drift = vec3<f32>(view.globals.x * 0.35, -view.globals.x * 0.12, view.globals.x * 0.2);
    var t = dt * jitter;
    var through = 1.0;
    var sum = 0.0;
    for (var i = 0u; i < steps; i++) {
        let p = view.camera_pos.xyz + dir * t;
        // Thickest near the ground, in slow drifting wisps.
        let height = exp(-max(p.y - 1.0, 0.0) * 0.045);
        let wisp = 0.15 + 1.7 * my_noise((p + drift) * vec3<f32>(0.11, 0.2, 0.11));
        let density = 0.017 * height * wisp;
        sum += through * density * my_light(p, l) * dt;
        through *= exp(-density * dt);
        t += dt;
    }
    return vec4<f32>(sun.color.rgb * sum * phase * view.globals.z * 0.15, 0.0);
}
"#;

static SLOTS: [PhaseSlot; 1] = [PhaseSlot::new(RenderPhase::Transparent, 50).reading(SceneReads::DEPTH)];

#[derive(Default)]
pub struct Shafts {
    /// The renderer the pipelines were built for, and its shared layouts.
    renderer: u64,
    layouts: Option<(wgpu::BindGroupLayout, wgpu::BindGroupLayout)>,
    pipelines: Vec<(PassTarget, wgpu::RenderPipeline)>,
}

impl Shafts {
    fn pipeline(&mut self, device: &wgpu::Device, target: PassTarget) -> Option<&wgpu::RenderPipeline> {
        let (view, scene) = self.layouts.as_ref()?;
        if !self.pipelines.iter().any(|(t, _)| *t == target) {
            let src = format!(
                "{VIEW_WGSL}\n{}\n{OUTPUT_WGSL}\n{FULLSCREEN_WGSL}\n{MARCH}
                @fragment fn fs_main(in: FullscreenOut) -> @location(0) vec4<f32> {{
                    return s3d_output(my_march(in), {}u, view.exposure.x, view.output.y);
                }}",
                scene_wgsl(&target),
                target.output.id()
            );
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("jungle light shafts"),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("jungle light shafts"),
                bind_group_layouts: &[Some(view), Some(scene)],
                immediate_size: 0,
            });
            let add = wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
            };
            let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("jungle light shafts"),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("vs_fullscreen"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: target.depth_stencil(wgpu::CompareFunction::Always, false),
                multisample: target.multisample(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(target.color_target(Some(add)))],
                }),
                multiview_mask: None,
                cache: None,
            });
            self.pipelines.push((target, pipeline));
        }
        self.pipelines.iter().find(|(t, _)| *t == target).map(|(_, p)| p)
    }
}

impl RenderNode for Shafts {
    fn slots(&self) -> &[PhaseSlot] {
        &SLOTS
    }

    fn prepare(&mut self, ctx: &mut PrepareContext<'_>) {
        if ctx.frame.renderer != self.renderer {
            self.renderer = ctx.frame.renderer;
            self.layouts = Some((ctx.layouts.view.clone(), ctx.layouts.scene.clone()));
            self.pipelines.clear();
        }
    }

    fn prewarm(&mut self, device: &wgpu::Device, targets: &[(usize, PassTarget)]) {
        for &(_, target) in targets {
            self.pipeline(device, target);
        }
    }

    fn draw(&mut self, pass: &mut wgpu::RenderPass<'static>, ctx: &DrawContext<'_>) {
        let Some(pipeline) = self.pipeline(ctx.device, ctx.target) else {
            return;
        };
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, ctx.view_bind_group, &[ctx.view.view_offset]);
        pass.set_bind_group(1, ctx.scene_bind_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
