//! Render node scheduling, pipeline prewarming and recording draws into target passes.

use crate::pass::ViewTargets;
use space3d_render_resources::node::{
    DrawContext, FrameInfo, MAX_SLOTS, PassTarget, PhaseSlot, RenderNodes, RenderPhase, SceneDepthRef, SceneReads,
    SharedNode, ViewInfo, lock_node,
};
use std::sync::Arc;

/// The scheduling list a slot belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotList {
    Opaque = 0,
    Skybox = 1,
    /// `Transparent` slots that do not read scene depth (inside the scene pass).
    Transparent = 2,
    /// `Transparent` slots reading [`SceneReads::DEPTH`] (the SceneRead pass, or in-pass).
    Reading = 3,
    Distortion = 4,
}

const LISTS: usize = 5;

/// Which orders of a list to draw: built-in work sits at order 0 and draws before nodes of the
/// same order, so negative orders draw before it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orders {
    BeforeBuiltins,
    AfterBuiltins,
    All,
}

impl Orders {
    fn contains(self, order: i32) -> bool {
        match self {
            Self::BeforeBuiltins => order < 0,
            Self::AfterBuiltins => order >= 0,
            Self::All => true,
        }
    }
}

/// A scheduled slot: node (index in [`NodeCache::nodes`]), slot index and order.
#[derive(Clone, Copy, Debug)]
struct SlotRef {
    pub node: u32,
    pub slot: u32,
    pub order: i32,
}

/// A registered node as the renderer sees it: its slots as of the last snapshot.
pub struct CachedNode {
    pub node: SharedNode,
    pub slots: Vec<PhaseSlot>,
    /// `(slot, target)` pairs `prewarm` was called with.
    prewarmed: Vec<(usize, PassTarget)>,
    /// Slot bits per [`SlotList`].
    bits: [u32; LISTS],
    /// Bits of the slots with a negative order.
    negative: u32,
}

/// The renderer's snapshot of [`RenderNodes`] (re-read only when its generation changes, like
/// the overlay snapshot), kept for capture replays, and the per-phase schedule: slots sorted by
/// `(order, registration, slot index)`.
#[derive(Default)]
pub struct NodeCache {
    generation: u64,
    nodes: Vec<CachedNode>,
    lists: [Vec<SlotRef>; LISTS],
}

/// Work bits of a view (`ViewData::work`): which node lists have a slot with work.
pub mod work {
    /// Opaque slots with a negative order.
    pub const OPAQUE_PRE: u8 = 1;
    /// Opaque slots at order ≥ 0.
    pub const OPAQUE_POST: u8 = 2;
    pub const SKYBOX: u8 = 4;
    /// Non-reading Transparent slots with a negative order.
    pub const TRANSPARENT_PRE: u8 = 8;
    /// Non-reading Transparent slots at order ≥ 0.
    pub const TRANSPARENT_POST: u8 = 16;
    /// Depth-reading Transparent slots.
    pub const READING: u8 = 32;
    /// Distortion slots (only in a post group's settings camera with distortion enabled).
    pub const DISTORTION: u8 = 64;
    /// The city effects of the view's post group need its single-sample scene depth (set by
    /// the frame, not by nodes).
    pub const SCREEN_FX: u8 = 128;
    /// Node work between the built-in opaque and blended batches.
    pub const BETWEEN: u8 = OPAQUE_POST | SKYBOX | TRANSPARENT_PRE;
}

impl NodeCache {
    /// Re-read the registered nodes and their slots if `nodes` changed since the last call.
    /// Nodes still registered with the same slots keep their prewarm records.
    pub fn sync(&mut self, nodes: Option<&RenderNodes>) {
        let generation = nodes.map_or(0, RenderNodes::generation);
        if generation == self.generation {
            return;
        }
        self.generation = generation;
        let old = std::mem::take(&mut self.nodes);
        for list in &mut self.lists {
            list.clear();
        }
        let Some(nodes) = nodes else { return };
        for (n, shared) in nodes.nodes().enumerate() {
            let slots: Vec<PhaseSlot> = lock_node(shared).slots().iter().take(MAX_SLOTS).copied().collect();
            let prewarmed = old
                .iter()
                .find(|o| Arc::ptr_eq(&o.node, shared) && o.slots == slots)
                .map(|o| o.prewarmed.clone())
                .unwrap_or_default();
            let (mut bits, mut negative) = ([0u32; LISTS], 0u32);
            for (s, slot) in slots.iter().enumerate() {
                let list = match slot.phase {
                    RenderPhase::Opaque => SlotList::Opaque,
                    RenderPhase::Skybox => SlotList::Skybox,
                    RenderPhase::Transparent if slot.reads.contains(SceneReads::DEPTH) => SlotList::Reading,
                    RenderPhase::Transparent => SlotList::Transparent,
                    RenderPhase::Distortion => SlotList::Distortion,
                    // A future phase has no pass in this frame driver yet.
                    _ => continue,
                };
                bits[list as usize] |= 1 << s;
                negative |= u32::from(slot.order < 0) << s;
                self.lists[list as usize].push(SlotRef {
                    node: n as u32,
                    slot: s as u32,
                    order: slot.order,
                });
            }
            self.nodes.push(CachedNode {
                node: shared.clone(),
                slots,
                prewarmed,
                bits,
                negative,
            });
        }
        for list in &mut self.lists {
            list.sort_unstable_by_key(|r| (r.order, r.node, r.slot));
        }
    }

    /// The frame reads this in registration order. Only sync may change the schedule.
    pub fn entries(&self) -> &[CachedNode] {
        &self.nodes
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Work bits ([`work`]) of a view whose nodes reported `masks` (one per node).
    pub fn work(&self, masks: &[u32]) -> u8 {
        let mut w = 0u8;
        for (n, &mask) in self.nodes.iter().zip(masks) {
            let any = |list: SlotList| mask & n.bits[list as usize];
            let (neg, pos) = (mask & n.negative, mask & !n.negative);
            let opaque = any(SlotList::Opaque);
            let transparent = any(SlotList::Transparent);
            if opaque & neg != 0 {
                w |= work::OPAQUE_PRE;
            }
            if opaque & pos != 0 {
                w |= work::OPAQUE_POST;
            }
            if any(SlotList::Skybox) != 0 {
                w |= work::SKYBOX;
            }
            if transparent & neg != 0 {
                w |= work::TRANSPARENT_PRE;
            }
            if transparent & pos != 0 {
                w |= work::TRANSPARENT_POST;
            }
            if any(SlotList::Reading) != 0 {
                w |= work::READING;
            }
            if any(SlotList::Distortion) != 0 {
                w |= work::DISTORTION;
            }
        }
        w
    }

    /// Call `prewarm` for the slots of `mask` whose target in `targets` (index = slot) is new.
    pub fn prewarm(&mut self, device: &wgpu::Device, node: usize, mask: u32, targets: &[PassTarget]) {
        let CachedNode {
            node: shared,
            prewarmed,
            ..
        } = &mut self.nodes[node];
        for (slot, target) in targets.iter().enumerate() {
            if mask >> slot & 1 == 1 && !prewarmed.contains(&(slot, *target)) {
                lock_node(shared).prewarm(device, &[(slot, *target)]);
                prewarmed.push((slot, *target));
            }
        }
    }

    /// Record the slots of `list` (orders `orders`) with work in `pass.masks` into `rpass`, in
    /// schedule order. Viewport and scissor are set before every draw. Returns the draws.
    pub fn draw(
        &mut self,
        rpass: &mut wgpu::RenderPass<'static>,
        list: SlotList,
        orders: Orders,
        pass: &NodePass<'_>,
    ) -> u32 {
        let mut draws = 0;
        for k in 0..self.lists[list as usize].len() {
            let r = self.lists[list as usize][k];
            if !orders.contains(r.order) || pass.masks.get(r.node as usize).is_none_or(|m| m >> r.slot & 1 == 0) {
                continue;
            }
            let slot = r.slot as usize;
            let CachedNode {
                node: shared,
                slots,
                prewarmed,
                ..
            } = &mut self.nodes[r.node as usize];
            let mut node = lock_node(shared);
            // Pipelines are built before the first draw with a new pass signature (normally in
            // `prepare_view`; capture replays may draw into another format).
            if !prewarmed.contains(&(slot, pass.target)) {
                node.prewarm(pass.device, &[(slot, pass.target)]);
                prewarmed.push((slot, pass.target));
            }
            let [x, y, w, h] = pass.viewport;
            rpass.set_viewport(x, y, w, h, 0.0, 1.0);
            let [x, y, w, h] = pass.scissor;
            rpass.set_scissor_rect(x, y, w, h);
            let ctx = DrawContext::from(space3d_render_resources::node::DrawContextInit {
                device: pass.device,
                slot,
                phase: slots[slot].phase,
                view: pass.view,
                target: pass.target,
                target_size: pass.target_size,
                view_bind_group: pass.view_bind_group,
                scene_bind_group: pass.scene_bind_group,
                scene_depth: pass.scene_depth,
                frame: pass.frame,
            });
            node.draw(rpass, &ctx);
            draws += 1;
        }
        draws
    }
}

/// What node draws of one view in one pass need.
pub struct NodePass<'a> {
    pub device: &'a wgpu::Device,
    pub view: &'a ViewInfo,
    /// The view's slot masks (one per node).
    pub masks: &'a [u32],
    pub target: PassTarget,
    pub target_size: (u32, u32),
    pub view_bind_group: &'a wgpu::BindGroup,
    pub scene_bind_group: &'a wgpu::BindGroup,
    pub scene_depth: Option<SceneDepthRef<'a>>,
    pub frame: FrameInfo,
    /// Set before every draw.
    pub viewport: [f32; 4],
    pub scissor: [u32; 4],
}

impl CachedNode {
    /// The slots of this node that can draw in this view (Distortion slots only in a settings
    /// camera with distortion enabled).
    pub fn valid_mask(&self, targets: &ViewTargets) -> u32 {
        let all = if self.slots.len() >= 32 {
            u32::MAX
        } else {
            (1u32 << self.slots.len()) - 1
        };
        if targets.distortion_group.is_some() {
            all
        } else {
            all & !self.bits[SlotList::Distortion as usize]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pass::scene_target;
    use space3d_render_pipeline::pipeline::DEPTH_FORMAT;
    use space3d_render_resources::node::{RenderNode, SlotMask};
    use space3d_render_resources::output::OutputEncoding;

    struct Slots(Vec<PhaseSlot>);
    impl RenderNode for Slots {
        fn slots(&self) -> &[PhaseSlot] {
            &self.0
        }
        fn draw(&mut self, _: &mut wgpu::RenderPass<'static>, _: &DrawContext<'_>) {}
    }

    #[test]
    fn schedule_classifies_and_sorts_slots() {
        let mut nodes = RenderNodes::default();
        nodes.insert(
            "a",
            Slots(vec![
                PhaseSlot::new(RenderPhase::Transparent, 5).reading(SceneReads::DEPTH),
                PhaseSlot::new(RenderPhase::Opaque, -1),
                PhaseSlot::new(RenderPhase::Transparent, -2),
            ]),
        );
        nodes.insert(
            "b",
            Slots(vec![
                PhaseSlot::new(RenderPhase::Opaque, -1),
                PhaseSlot::new(RenderPhase::Distortion, 0),
                PhaseSlot::new(RenderPhase::Skybox, 0),
            ]),
        );
        let mut cache = NodeCache::default();
        cache.sync(Some(&nodes));
        assert_eq!(cache.len(), 2);
        assert_eq!(cache.entries()[0].slots.len(), 3);
        let order = |l: SlotList| {
            cache.lists[l as usize]
                .iter()
                .map(|r| (r.node, r.slot))
                .collect::<Vec<_>>()
        };
        assert_eq!(order(SlotList::Opaque), [(0, 1), (1, 0)], "registration breaks ties");
        assert_eq!(order(SlotList::Reading), [(0, 0)]);
        assert_eq!(order(SlotList::Transparent), [(0, 2)]);
        assert_eq!(order(SlotList::Distortion), [(1, 1)]);
        assert_eq!(order(SlotList::Skybox), [(1, 2)]);
        assert_eq!(cache.work(&[0, 0]), 0);
        assert_eq!(
            cache.work(&[SlotMask::ALL.0, 0]),
            work::OPAQUE_PRE | work::TRANSPARENT_PRE | work::READING
        );
        assert_eq!(cache.work(&[0, SlotMask::only(2).0]), work::SKYBOX);
        assert_eq!(cache.work(&[0, SlotMask::only(1).0]), work::DISTORTION);
        // Unchanged generation: nothing re-read; a new one re-reads and keeps prewarm records.
        cache.nodes[0]
            .prewarmed
            .push((1, scene_target(DEPTH_FORMAT, 1, OutputEncoding::Linear)));
        cache.sync(Some(&nodes));
        nodes.invalidate();
        cache.sync(Some(&nodes));
        assert_eq!(cache.nodes[0].prewarmed.len(), 1);
        cache.sync(None);
        assert!(cache.is_empty());
        assert!(cache.entries().is_empty());
    }
}
