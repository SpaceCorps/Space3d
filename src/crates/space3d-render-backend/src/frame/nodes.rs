//! Frame-specific node preparation and target selection.
use crate::node::{FrameLayouts, lock_node};
pub(crate) use space3d_render_targets::nodes::{NodeCache, NodePass, Orders, SlotList, work};
use space3d_render_targets::pass::ReadMode;
pub(crate) use space3d_render_targets::scene_inputs::SceneInputs;

/// Everything the node steps of `prepare` (graphics spec §1.4 steps 7–8) borrow from the
/// renderer.
pub(crate) struct NodePrepare<'a> {
    pub device: &'a wgpu::Device,
    pub queue: &'a wgpu::Queue,
    pub encoder: &'a mut wgpu::CommandEncoder,
    pub world: &'a space3d_core::World,
    pub resources: &'a mut space3d_core::Resources,
    pub assets: &'a crate::assets::RenderAssets,
    pub caps: &'a crate::renderer::RenderCapabilities,
    pub graphics: &'a crate::caps::GraphicsCaps,
    pub layouts: &'a FrameLayouts,
    pub uploader: &'a mut crate::gpu::Uploader,
    pub stats: &'a mut crate::stats::RenderStats,
    pub nodes: &'a mut NodeCache,
    /// Some HdrScene overlay reads scene depth.
    pub overlay_depth: bool,
    pub frame_index: u64,
    pub timing: &'a crate::timing::GpuTimer,
}

impl super::FrameState {
    /// Steps 7–8 (graphics spec §1.4) for render nodes: every node's `prepare` once, then per
    /// camera view every node's `prepare_view` with the targets its slots draw with there (and
    /// `prewarm` for new ones); the views' work bits, the post groups' Distortion triggers,
    /// the last primary scene view and the resolved depths this frame needs.
    pub(super) fn prepare_nodes(&mut self, cx: NodePrepare<'_>) {
        let f = self;
        let NodePrepare {
            device,
            queue,
            encoder,
            world,
            resources,
            assets,
            caps,
            graphics,
            layouts,
            uploader,
            stats,
            nodes,
            overlay_depth,
            frame_index,
            timing,
        } = cx;
        let n = nodes.len();
        f.node_masks.clear();
        f.node_masks.resize(f.views.len() * n, 0);
        for pg in &mut f.plan.post_groups {
            let camera = pg.camera;
            pg.view = f.views.iter().position(|v| v.camera == camera);
            pg.distortion = false;
        }
        // The HdrScene overlays' view: the last primary scene view.
        f.hdr_scene_view = f.views.iter().rposition(|v| {
            matches!(v.target, super::views::ViewTarget::Primary) && v.role == crate::node::ViewRole::Scene
        });
        let info = f.info;
        if n > 0 {
            for c in nodes.entries() {
                lock_node(&c.node).prepare(&mut crate::node::PrepareContext::from(
                    crate::node::PrepareContextInit {
                        device,
                        queue,
                        encoder,
                        world,
                        resources,
                        assets,
                        frame: info,
                        views: &f.view_infos,
                        caps,
                        graphics,
                        layouts,
                        uploader,
                        stats,
                        timing,
                    },
                ));
            }
        }
        let resolve = graphics.msaa_depth_resolve;
        for v in 0..f.views.len() {
            let t = f
                .plan
                .view_targets(v, f.views[v].group, &f.view_infos[v], graphics, None);
            let (mode, distortion_group, samples) = (t.mode, t.distortion_group, t.scene.samples);
            for i in 0..n {
                let c = &nodes.entries()[i];
                f.slot_targets.clear();
                f.slot_targets.extend(c.slots.iter().map(|slot| t.slot(slot)));
                let valid = c.valid_mask(&t);
                let mask = lock_node(&c.node).prepare_view(&mut crate::node::ViewPrepareContext::from(
                    crate::node::ViewPrepareContextInit {
                        device,
                        queue,
                        encoder,
                        world,
                        view: &f.view_infos[v],
                        frame: info,
                        targets: &f.slot_targets,
                        graphics,
                        uploader,
                        timing,
                    },
                ));
                let mask = mask.0 & valid;
                f.node_masks[v * n + i] = mask;
                if mask != 0 {
                    nodes.prewarm(device, i, mask, &f.slot_targets);
                }
            }
            let work = nodes.work(&f.node_masks[v * n..(v + 1) * n]);
            let fx = f.plan.post_groups.iter().any(|p| p.view == Some(v) && p.fx.any());
            let work = if fx { work | work::SCREEN_FX } else { work };
            f.views[v].work = work;
            if let Some(p) = distortion_group
                && work & work::DISTORTION != 0
            {
                f.plan.post_groups[p].distortion = true;
            }
            // Resolved depth: for a SceneRead pass after a multisampled one, and for the
            // Distortion writers and HdrScene overlays reading this view's depth.
            let wants_1x = (mode == ReadMode::Resolved && work & work::READING != 0)
                || work & (work::DISTORTION | work::SCREEN_FX) != 0
                || (overlay_depth && f.hdr_scene_view == Some(v));
            if samples > 1 && resolve && wants_1x {
                let target = group_target(&f.views[v].target);
                let size = f.views[v].size;
                f.targets
                    .ensure_resolved_depth(device, target, size, frame_index, stats);
            }
        }
        f.targets.evict_resolved_depth(frame_index);
    }
}

/// The target group key of a view's target.
pub(super) fn group_target(target: &super::views::ViewTarget) -> super::plan::GroupTarget {
    match target {
        super::views::ViewTarget::Primary => super::plan::GroupTarget::Primary,
        super::views::ViewTarget::Texture { handle, .. } => super::plan::GroupTarget::Texture(*handle),
    }
}
