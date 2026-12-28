//! Node pass targets, depth read modes and fragment encoding.
use crate::plan::FramePlan;
use space3d_render_pipeline::pipeline::DEPTH_FORMAT;
use space3d_render_post::api::DISTORTION_FORMAT;
use space3d_render_resources::{
    caps::GraphicsCaps,
    node::{DepthAccess, PassTarget, PassTargetInit, PhaseSlot, RenderPhase, SceneReads, ViewInfo, ViewRole},
    output::OutputEncoding,
};

/// The encoding a view's pipelines use in a pass: its own, except that only manual-sRGB
/// attachments get manual sRGB (a capture replay of a manual-sRGB window draws into the sRGB
/// offscreen target).
pub fn pass_output(view: OutputEncoding, manual_srgb: bool) -> OutputEncoding {
    match view {
        OutputEncoding::ManualSrgb | OutputEncoding::Linear if manual_srgb => OutputEncoding::ManualSrgb,
        OutputEncoding::ManualSrgb => OutputEncoding::Linear,
        other => other,
    }
}

/// Signature of a view's scene pass (depth attached and writable; nothing bound in group 1).
pub fn scene_target(color: wgpu::TextureFormat, samples: u32, output: OutputEncoding) -> PassTarget {
    PassTarget::from(PassTargetInit {
        color,
        samples,
        depth: Some(DEPTH_FORMAT),
        depth_read_only: false,
        depth_access: DepthAccess::None,
        output,
    })
}

/// Signature of a single-sample SceneRead pass: depth attached read-only, or not attached.
pub fn read_target(color: wgpu::TextureFormat, output: OutputEncoding, attached: bool) -> PassTarget {
    PassTarget::from(PassTargetInit {
        color,
        samples: 1,
        depth: attached.then_some(DEPTH_FORMAT),
        depth_read_only: attached,
        depth_access: if attached {
            DepthAccess::ReadOnlyAttached
        } else {
            DepthAccess::SampledOnly
        },
        output,
    })
}

/// Signature of a Distortion pass (into the post group's distortion buffer; scene depth
/// sampled when there is a single-sample one).
pub fn distortion_target(depth: bool) -> PassTarget {
    PassTarget::from(PassTargetInit {
        color: DISTORTION_FORMAT,
        samples: 1,
        depth: None,
        depth_read_only: false,
        depth_access: if depth {
            DepthAccess::SampledOnly
        } else {
            DepthAccess::None
        },
        output: OutputEncoding::Linear,
    })
}

/// How a view's depth-reading Transparent slots get scene depth (graphics spec §1.6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadMode {
    /// A single-sample SceneRead pass with the view's depth attached read-only and sampled.
    Attached,
    /// A single-sample SceneRead pass without a depth attachment (GL): depth sampled only.
    Sampled,
    /// Resolve the multisampled depth (the nearest of the samples) into a single-sample depth,
    /// then [`Self::Attached`] on the resolved color.
    Resolved,
    /// Inside the multisampled scene pass, far dummy bound: no soft fade.
    InPass,
}

/// The read mode of a view drawn with `samples` samples. `rods`: read-only depth attachments;
/// `resolve`: multisampled depth can be resolved (and a resolve target exists); `single`: no
/// other view of the frame draws into the same multisampled attachments (a later view would
/// load multisampled content without the single-sample pass's draws).
pub fn read_mode(samples: u32, rods: bool, resolve: bool, single: bool) -> ReadMode {
    match samples {
        0 | 1 if rods => ReadMode::Attached,
        0 | 1 => ReadMode::Sampled,
        _ if rods && resolve && single => ReadMode::Resolved,
        _ => ReadMode::InPass,
    }
}

/// The pass targets a view's node slots draw with (graphics spec §1.6, §1.8).
#[derive(Clone, Copy, Debug)]
pub struct ViewTargets {
    pub scene: PassTarget,
    /// Depth-reading Transparent slots: the SceneRead pass, or the scene pass (in-pass).
    pub read: PassTarget,
    pub mode: ReadMode,
    /// Distortion slots (a `DepthAccess::None` target where they cannot draw).
    pub distortion: PassTarget,
    /// The post group whose settings camera this view is, when its Distortion phase may run.
    pub distortion_group: Option<usize>,
}

impl ViewTargets {
    /// The target of `slot`.
    pub fn slot(&self, slot: &PhaseSlot) -> PassTarget {
        match slot.phase {
            RenderPhase::Transparent if slot.reads.contains(SceneReads::DEPTH) => self.read,
            RenderPhase::Distortion => self.distortion,
            _ => self.scene,
        }
    }
}

impl FramePlan {
    /// The targets of view `v`'s node slots this frame (its scene pass in `format` when given:
    /// a capture's format).
    pub fn view_targets(
        &self,
        v: usize,
        group: usize,
        info: &ViewInfo,
        graphics: &GraphicsCaps,
        format: Option<wgpu::TextureFormat>,
    ) -> ViewTargets {
        let group = &self.groups[group];
        let manual = !(group.intermediate() && info.role == ViewRole::Scene) && group.manual_srgb;
        let output = pass_output(info.output, manual);
        let format = format.unwrap_or(info.color_format);
        let samples = info.samples;
        let single = group.scene_views <= 1 || info.role == ViewRole::Display;
        let (rods, resolve) = (graphics.read_only_depth, graphics.msaa_depth_resolve);
        let mode = read_mode(samples, rods, resolve, single);
        let scene = scene_target(format, samples, output);
        let read = match mode {
            ReadMode::Attached | ReadMode::Resolved => read_target(format, output, graphics.sample_attached_depth),
            ReadMode::Sampled => read_target(format, output, false),
            ReadMode::InPass => scene,
        };
        // Distortion slots draw only in the settings camera of a post group with distortion
        // enabled (never in passthrough groups), with depth when a single-sample one exists.
        let distortion_group = self.post_groups.iter().position(|pg| {
            pg.view == Some(v) && !pg.passthrough && pg.settings.enabled && pg.settings.distortion.enabled
        });
        let depth_1x = samples <= 1 || resolve;
        ViewTargets {
            scene,
            read,
            mode,
            distortion: distortion_target(distortion_group.is_some() && depth_1x),
            distortion_group,
        }
    }
}
