//! Things of the bridge come and go, 25,000 in a round, and the bytes that Rust holds are counted.

use space3d::prelude::*;
use space3d_dotnet_growth_tests::{alone, rounds};
use space3d_dotnet_host::{Bridge, BridgePlugin, Rules};
use space3d_dotnet_wire as wire;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

const LIVING: u32 = 200;
const A_TICK: u32 = 16;

/// What `Way = "churn"` of `dotnet/samples/bench` does, without C#: every tick 16 of 200 cubes go and 16 come.
struct Churn {
    /// Address of the shared memory; the bridge is there only after its plugin.
    region: Arc<AtomicUsize>,
    touching: bool,
    next: u32,
    random: u32,
    generations: Vec<u32>,
}

impl Churn {
    fn commands(&self, words: &[u32]) {
        let region = self.region.load(Relaxed) as *mut u8;
        // SAFETY: the region lives as long as the app, and the engine waits while the rules run.
        unsafe {
            let out = &mut *region.add(wire::OUT_AT as usize).cast::<wire::Out>();
            let end = region
                .add((wire::COMMANDS_AT + out.commands_used) as usize)
                .cast::<u32>();
            std::ptr::copy_nonoverlapping(words.as_ptr(), end, words.len());
            out.commands_used += words.len() as u32 * 4;
        }
    }

    fn spawn(&mut self, slot: u32) {
        let mut words = vec![0, 8];
        words.extend(
            b"cube.ron"
                .as_chunks::<4>()
                .0
                .iter()
                .map(|four| u32::from_le_bytes(*four)),
        );
        // Anywhere in a square, as in the bench: many are made inside another, and contacts begin and end.
        let mut any = || {
            self.random = self.random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (self.random >> 8) as f32 / 16_777_216.0 * 18.0 - 9.0
        };
        let at = if self.touching {
            [any(), 3.0, any()]
        } else {
            [(slot % 14) as f32 * 2.0, 3.0, (slot / 14) as f32 * 2.0]
        };
        self.generations[slot as usize] += 1;
        words.push(1);
        words.extend(at.map(f32::to_bits));
        words.extend([1, slot, self.generations[slot as usize]]);
        words[0] = wire::SPAWN | (words.len() as u32 - 1) << 16;
        self.commands(&words);
    }
}

impl Rules for Churn {
    fn start(&mut self) -> i32 {
        (0..LIVING).for_each(|slot| self.spawn(slot));
        0
    }

    fn tick(&mut self) -> i32 {
        for _ in 0..A_TICK {
            let slot = self.next;
            self.commands(&[wire::DESPAWN | 2 << 16, slot, self.generations[slot as usize]]);
            self.spawn(slot);
            self.next = (slot + 1) % LIVING;
        }
        0
    }
}

fn scene(body: &str) -> String {
    r#"(entities: [(id: "00000000-0000-0000-0000-000000000001", components: {
        "Name": "cube", BODY "MeshSource": {"Cube": {"size": 0.6}},
        "Transform": {"translation": [0.0, 0.0, 0.0], "rotation": [0.0, 0.0, 0.0, 1.0], "scale": [1.0, 1.0, 1.0]},
    })])"#
        .replace("BODY", body)
}

fn churn(name: &str, body: &str, touching: bool, drawn: bool) -> Vec<isize> {
    let mut plugins = DefaultPlugins::headless(64, 64);
    if !drawn {
        plugins.headless = None;
        plugins.ui = None;
    }
    plugins.assets = None;
    let mut app = App::new();
    app.add_plugin(plugins);
    let region = Arc::new(AtomicUsize::new(0));
    app.add_plugin(BridgePlugin::new(Churn {
        region: region.clone(),
        touching,
        next: 0,
        random: 1,
        generations: vec![0; LIVING as usize],
    }));
    let bridge = app.resources.expect_mut::<Bridge>();
    region.store(bridge.region.address() as usize, Relaxed);
    bridge.file("cube.ron", scene(body).into_bytes());
    bridge.begin();
    rounds(name, || app.step_ticks(25_000 / u64::from(A_TICK)))
}

const BODY: &str = r#""Body": {"kind": "dynamic"},"#;

#[test]
fn things_that_come_and_go_leave_nothing() {
    let _alone = alone();
    for (name, body) in [("without a body", ""), ("with a body", BODY)] {
        let grown = churn(name, body, false, false);
        assert!(grown.iter().all(|bytes| *bytes < 1024), "{name}: {grown:?}");
    }
}

/// These two only print. Bodies that touch grow by what `rapier.rs` shows, and drawing adds nothing.
#[test]
#[ignore = "for looking; the second one needs a graphics card"]
fn things_that_touch() {
    let _alone = alone();
    churn("touching", BODY, true, false);
    churn("touching and drawn", BODY, true, true);
}
