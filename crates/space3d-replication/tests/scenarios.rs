//! Harness scenarios beyond the basics in `harness.rs`: session lifecycle (resume expiry,
//! supersede), prediction snaps, spatial interest hysteresis, bandwidth budget and starvation
//! (2000 entities),
//! flow control on a slow stream, render-timed components and messages, server-side bots,
//! time sync, and a property test replaying random world edits through the whole pipeline.

mod common;

use common::*;
use proptest::prelude::*;
use serde::{Deserialize, Serialize};
use space3d_core::prelude::*;
use space3d_net::ReconnectPolicy;
use space3d_replication::bots::{install_bot, scripted};
use space3d_replication::client::{ConnectionState, FailReason, Mispredicted, RemoteDespawned};
use space3d_replication::harness::{ClientHandle, ClientSpec, HarnessConfig, NetHarness};
use space3d_replication::mapping::{DecodeCtx, EncodeCtx};
use space3d_replication::prelude::*;
use space3d_replication::protocol::handshake::DisconnectCode;
use space3d_replication::server::inputs::brain;
use space3d_replication::server::{InterestPolicy, SlotState, Visibility};
use space3d_replication::transport::conditioner::{LinkConditions, LinkProfile, Semantics};
use space3d_replication::{InterestSource, Owner};
use std::time::Duration;

/// Counts heap allocations per thread (the harness runs server and clients on the test
/// thread), for the allocation assertions of the CI smoke load.
struct CountingAlloc;

thread_local! {
    static ALLOCS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn count_alloc() {
    let _ = ALLOCS.try_with(|c| c.set(c.get() + 1));
}

fn allocations() -> u64 {
    ALLOCS.with(|c| c.get())
}

// SAFETY: forwards to the system allocator; the counter is a plain thread-local cell.
unsafe impl std::alloc::GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        count_alloc();
        // SAFETY: same contract as the caller's.
        unsafe { std::alloc::System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: same contract as the caller's.
        unsafe { std::alloc::System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, new_size: usize) -> *mut u8 {
        count_alloc();
        // SAFETY: same contract as the caller's.
        unsafe { std::alloc::System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

fn with_rules(config: HarnessConfig) -> NetHarness {
    NetHarness::new(config, |app| {
        app.add_plugin(TestProtocol).add_plugin(TestRules);
    })
}

fn link(latency_ms: u64) -> LinkProfile {
    LinkProfile::symmetric(LinkConditions {
        latency: Duration::from_millis(latency_ms),
        ..LinkConditions::perfect()
    })
}

fn walker(h: &mut NetHarness, name: &str, script: fn(Tick) -> Move) -> ClientHandle {
    h.add_client(ClientSpec::named(name), move |app| {
        app.add_plugin(TestProtocol);
        install_bot(app, scripted(script));
    })
}

fn observer(h: &mut NetHarness, name: &str) -> ClientHandle {
    h.add_client(ClientSpec::named(name), |app| {
        app.add_plugin(TestProtocol);
    })
}

fn connect(h: &mut NetHarness, c: ClientHandle) {
    assert!(
        h.run_until(600, |h| h.client_net(c).is_connected()
            && controlled(h.client(c)).is_some()),
        "state {:?}",
        h.client_net(c).state()
    );
}

fn read<E: Clone + Send + Sync + 'static>(app: &App, reader: &mut EventReader) -> Vec<E> {
    reader.read(app.resources.expect::<Events<E>>()).cloned().collect()
}

fn converged(h: &mut NetHarness, c: ClientHandle, ticks: u64) {
    assert!(
        h.run_until(ticks, |h| h.assert_converged(c).is_ok()),
        "{:?}",
        h.assert_converged(c)
    );
}

#[path = "scenarios/bots.rs"]
mod bots;
#[path = "scenarios/delivery.rs"]
mod delivery;
#[path = "scenarios/prediction.rs"]
mod prediction;
#[path = "scenarios/rendering.rs"]
mod rendering;
#[path = "scenarios/sessions.rs"]
mod sessions;

// --- Property test: random world edits replicate exactly ----------------------------------

#[derive(Clone, Debug)]
enum Op {
    Spawn { x: i8, hp: u16, owned: bool },
    SetHealth { which: u8, hp: u16 },
    Move { which: u8, dx: i8 },
    InsertName { which: u8 },
    RemoveName { which: u8 },
    SetParent { which: u8, parent: u8 },
    ClearParent { which: u8 },
    Despawn { which: u8 },
    Wait { ticks: u8 },
}

fn op_strategy() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (any::<i8>(), any::<u16>(), any::<bool>()).prop_map(|(x, hp, owned)| Op::Spawn { x, hp, owned }),
        3 => (any::<u8>(), any::<u16>()).prop_map(|(which, hp)| Op::SetHealth { which, hp }),
        2 => (any::<u8>(), any::<i8>()).prop_map(|(which, dx)| Op::Move { which, dx }),
        1 => any::<u8>().prop_map(|which| Op::InsertName { which }),
        1 => any::<u8>().prop_map(|which| Op::RemoveName { which }),
        1 => (any::<u8>(), any::<u8>()).prop_map(|(which, parent)| Op::SetParent { which, parent }),
        1 => any::<u8>().prop_map(|which| Op::ClearParent { which }),
        2 => any::<u8>().prop_map(|which| Op::Despawn { which }),
        2 => (1u8..8).prop_map(|ticks| Op::Wait { ticks }),
    ]
}

fn apply_op(h: &mut NetHarness, op: &Op, other: PlayerId) {
    let mut crates: Vec<Entity> = h
        .server()
        .world
        .query::<(Entity, &Health)>()
        .without::<&space3d_replication::ControlledBy>()
        .iter()
        .map(|(e, _)| e)
        .collect();
    crates.sort();
    let pick = |i: u8| (!crates.is_empty()).then(|| crates[usize::from(i) % crates.len()]);
    let world = &mut h.server_mut().world;
    match *op {
        Op::Spawn { x, hp, owned } => {
            let e = world.spawn((Replicated, Transform::from_xyz(f32::from(x), 0.0, 0.0), Health(hp)));
            if owned {
                // Owner-only state of another player must never reach this client.
                world.insert(e, (Owner(other), Ammo(hp))).unwrap();
            }
        }
        Op::SetHealth { which, hp } => {
            if let Some(e) = pick(which) {
                world.get::<&mut Health>(e).unwrap().0 = hp;
            }
        }
        Op::Move { which, dx } => {
            if let Some(e) = pick(which) {
                world.get::<&mut Transform>(e).unwrap().translation.x += f32::from(dx) * 0.37;
            }
        }
        Op::InsertName { which } => {
            if let Some(e) = pick(which) {
                let _ = world.insert_one(e, Name(format!("crate-{which}")));
            }
        }
        Op::RemoveName { which } => {
            if let Some(e) = pick(which) {
                let _ = world.remove_one::<Name>(e);
            }
        }
        Op::SetParent { which, parent } => {
            if let (Some(e), Some(p)) = (pick(which), pick(parent))
                && e != p
            {
                let _ = world.insert_one(e, Parent(p));
            }
        }
        Op::ClearParent { which } => {
            if let Some(e) = pick(which) {
                let _ = world.remove_one::<Parent>(e);
            }
        }
        Op::Despawn { which } => {
            if let Some(e) = pick(which) {
                // Children lose their parent first (no dangling references on the server).
                let children: Vec<Entity> = world
                    .query::<(Entity, &Parent)>()
                    .iter()
                    .filter(|(_, p)| p.0 == e)
                    .map(|(c, _)| c)
                    .collect();
                for c in children {
                    let _ = world.remove_one::<Parent>(c);
                }
                let _ = world.despawn(e);
            }
        }
        Op::Wait { .. } => {}
    }
    let ticks = match op {
        Op::Wait { ticks } => u64::from(*ticks),
        _ => 1,
    };
    h.step_ticks(ticks);
}

fn replay_ops(ops: &[Op], semantics: Semantics, lossy: bool, seed: u64) -> Result<(), String> {
    let conditions = if lossy {
        LinkConditions::bad_wifi()
    } else {
        LinkConditions::lan()
    };
    let mut h = NetHarness::new(
        HarnessConfig {
            seed,
            semantics,
            link: LinkProfile::symmetric(conditions),
            ..Default::default()
        },
        |app| {
            app.add_plugin(TestProtocol).add_plugin(TestRules);
        },
    );
    let a = observer(&mut h, "alice");
    if !h.run_until(900, |h| h.client_net(a).is_connected()) {
        return Err(format!("never connected: {:?}", h.client_net(a).state()));
    }
    let other = PlayerIdentity::dev("mallory").player;
    for op in ops {
        apply_op(&mut h, op, other);
    }
    if h.run_until(1200, |h| h.assert_converged(a).is_ok()) {
        Ok(())
    } else {
        Err(format!("{:?}", h.assert_converged(a)))
    }
}

/// 24 cases per run by default; `PROPTEST_CASES` raises it for soak runs.
fn prop_cases() -> u32 {
    std::env::var("PROPTEST_CASES")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(24)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: prop_cases(), ..ProptestConfig::default() })]

    /// Any sequence of spawns, inserts, removes, reparenting, value changes and despawns ends
    /// with the client holding exactly the server's replicated state (byte-identical encodings,
    /// owner-only components never leaked), over streams and datagrams, with or without loss.
    #[test]
    fn prop_random_world_edits_replicate_exactly(
        ops in proptest::collection::vec(op_strategy(), 1..48),
        datagram in any::<bool>(),
        lossy in any::<bool>(),
        seed in 0u64..1000,
    ) {
        let semantics = if datagram { Semantics::Datagram } else { Semantics::Stream };
        let result = replay_ops(&ops, semantics, lossy, seed);
        prop_assert!(result.is_ok(), "{:?} ({semantics:?}, lossy {lossy})", result);
    }
}

// --- Property test: entity references follow their targets through scope changes ------------

/// A reference to another entity (`ComponentRule::mapped`; `core.parent` is one too).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Aim(Entity);

struct RefProtocol;

impl Plugin for RefProtocol {
    fn build(&self, app: &mut App) {
        app.add_plugin(TestProtocol).replicate_with::<Aim>(
            "test.aim",
            ComponentRule::mapped(
                |a: &Aim, ctx: &EncodeCtx<'_>| ctx.net_id(a.0).map_or(0, |n| n.0),
                |id: u32, ctx: &mut DecodeCtx<'_>| ctx.entity(NetId(id)).map(Aim),
            ),
        );
    }
}

#[derive(Clone, Debug)]
enum RefOp {
    Spawn {
        x: i8,
    },
    SetAim {
        which: u8,
        target: u8,
    },
    ClearAim {
        which: u8,
    },
    SetParent {
        which: u8,
        parent: u8,
    },
    ClearParent {
        which: u8,
    },
    /// Hide an entity from the client (it leaves the client's scope).
    Hide {
        which: u8,
    },
    /// Clear the override (it comes back; hidden hierarchy roots take their children along).
    Show {
        which: u8,
    },
    Despawn {
        which: u8,
    },
    Wait {
        ticks: u8,
    },
}

fn ref_op_strategy() -> impl Strategy<Value = RefOp> {
    prop_oneof![
        3 => any::<i8>().prop_map(|x| RefOp::Spawn { x }),
        4 => (any::<u8>(), any::<u8>()).prop_map(|(which, target)| RefOp::SetAim { which, target }),
        1 => any::<u8>().prop_map(|which| RefOp::ClearAim { which }),
        1 => (any::<u8>(), any::<u8>()).prop_map(|(which, parent)| RefOp::SetParent { which, parent }),
        1 => any::<u8>().prop_map(|which| RefOp::ClearParent { which }),
        4 => any::<u8>().prop_map(|which| RefOp::Hide { which }),
        4 => any::<u8>().prop_map(|which| RefOp::Show { which }),
        1 => any::<u8>().prop_map(|which| RefOp::Despawn { which }),
        3 => (1u8..40).prop_map(|ticks| RefOp::Wait { ticks }),
    ]
}

fn apply_ref_op(h: &mut NetHarness, op: &RefOp, player: PlayerId) {
    let mut things: Vec<Entity> = h
        .server()
        .world
        .query::<(Entity, &Health)>()
        .without::<&space3d_replication::ControlledBy>()
        .iter()
        .map(|(e, _)| e)
        .collect();
    things.sort();
    let pick = |i: u8| (!things.is_empty()).then(|| things[usize::from(i) % things.len()]);
    match *op {
        RefOp::Spawn { x } => {
            h.server_mut()
                .world
                .spawn((Replicated, Transform::from_xyz(f32::from(x), 0.0, 0.0), Health(1)));
        }
        RefOp::SetAim { which, target } => {
            if let (Some(e), Some(t)) = (pick(which), pick(target)) {
                let _ = h.server_mut().world.insert_one(e, Aim(t));
            }
        }
        RefOp::ClearAim { which } => {
            if let Some(e) = pick(which) {
                let _ = h.server_mut().world.remove_one::<Aim>(e);
            }
        }
        RefOp::SetParent { which, parent } => {
            if let (Some(e), Some(p)) = (pick(which), pick(parent))
                && e != p
                // No cycles: the server's hierarchy is a forest.
                && !ancestors(&h.server().world, p).contains(&e)
            {
                let _ = h.server_mut().world.insert_one(e, Parent(p));
            }
        }
        RefOp::ClearParent { which } => {
            if let Some(e) = pick(which) {
                let _ = h.server_mut().world.remove_one::<Parent>(e);
            }
        }
        RefOp::Hide { which } | RefOp::Show { which } => {
            if let Some(e) = pick(which) {
                let v = if matches!(op, RefOp::Hide { .. }) {
                    Visibility::Hidden
                } else {
                    Visibility::Default
                };
                h.server_mut()
                    .resources
                    .expect_mut::<NetServer>()
                    .set_visibility(player, e, v);
            }
        }
        RefOp::Despawn { which } => {
            if let Some(e) = pick(which) {
                // Nothing keeps a reference to it on the server.
                let world = &mut h.server_mut().world;
                let holders: Vec<Entity> = world
                    .query::<(Entity, &Aim)>()
                    .iter()
                    .filter(|(_, a)| a.0 == e)
                    .map(|(c, _)| c)
                    .collect();
                for c in holders {
                    let _ = world.remove_one::<Aim>(c);
                }
                let children: Vec<Entity> = world
                    .query::<(Entity, &Parent)>()
                    .iter()
                    .filter(|(_, p)| p.0 == e)
                    .map(|(c, _)| c)
                    .collect();
                for c in children {
                    let _ = world.remove_one::<Parent>(c);
                }
                let _ = world.despawn(e);
            }
        }
        RefOp::Wait { .. } => {}
    }
    let ticks = match op {
        RefOp::Wait { ticks } => u64::from(*ticks),
        _ => 1,
    };
    h.step_ticks(ticks);
}

fn ancestors(world: &World, mut e: Entity) -> Vec<Entity> {
    let mut out = vec![e];
    while let Ok(p) = world.get::<&Parent>(e) {
        e = p.0;
        if out.contains(&e) {
            break;
        }
        out.push(e);
    }
    out
}

fn replay_ref_ops(ops: &[RefOp], semantics: Semantics, lossy: bool, seed: u64) -> Result<(), String> {
    let conditions = if lossy {
        LinkConditions::bad_wifi()
    } else {
        LinkConditions::lan()
    };
    let mut h = NetHarness::new(
        HarnessConfig {
            seed,
            semantics,
            link: LinkProfile::symmetric(conditions),
            ..Default::default()
        },
        |app| {
            app.add_plugin(RefProtocol).add_plugin(TestRules);
        },
    );
    let a = h.add_client(ClientSpec::named("alice"), |app| {
        app.add_plugin(RefProtocol);
    });
    if !h.run_until(900, |h| h.client_net(a).is_connected()) {
        return Err(format!("never connected: {:?}", h.client_net(a).state()));
    }
    let player = h.player(a);
    for op in ops {
        apply_ref_op(&mut h, op, player);
    }
    // Everything hidden comes back: whatever the client kept for references must resolve.
    let all: Vec<Entity> = h
        .server()
        .world
        .query::<(Entity, &Health)>()
        .iter()
        .map(|(e, _)| e)
        .collect();
    for e in all {
        h.server_mut()
            .resources
            .expect_mut::<NetServer>()
            .set_visibility(player, e, Visibility::Default);
    }
    if h.run_until(1800, |h| {
        h.assert_converged(a).is_ok() && h.client_net(a).reference_stats().parked == 0
    }) {
        Ok(())
    } else {
        Err(format!(
            "{:?}, {:?}",
            h.assert_converged(a),
            h.client_net(a).reference_stats()
        ))
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: prop_cases(), ..ProptestConfig::default() })]

    /// Random spawns, references (`Aim` and `core.parent`), visibility flips, despawns: once
    /// everything is visible again the client holds every reference resolved to the entity it
    /// has for the target now (byte-identical encodings, nothing left waiting), over streams
    /// and datagrams, with or without loss. A reference whose target left the client's scope
    /// and came back used to keep pointing at the despawned local entity.
    #[test]
    fn prop_references_follow_their_targets_through_scope_changes(
        ops in proptest::collection::vec(ref_op_strategy(), 1..64),
        datagram in any::<bool>(),
        lossy in any::<bool>(),
        seed in 0u64..1000,
    ) {
        let semantics = if datagram { Semantics::Datagram } else { Semantics::Stream };
        let result = replay_ref_ops(&ops, semantics, lossy, seed);
        prop_assert!(result.is_ok(), "{:?} ({semantics:?}, lossy {lossy})", result);
    }
}
