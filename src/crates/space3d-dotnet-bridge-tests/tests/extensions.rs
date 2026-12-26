//! Several extensions on one bridge. C# is played by Rust: it writes its commands into the bridge's memory and makes
//! its direct calls while the game starts.

use space3d::core::SystemCtx;
use space3d::prelude::*;
use space3d_dotnet_host::{Bridge, BridgePlugin, Extension, Reader, Rules, Writer, call, extend};
use space3d_dotnet_wire as wire;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// A command of the first extension, one of the second, and one that both know.
const FIRST: u32 = 40;
const SECOND: u32 = 41;
const BOTH: u32 = 42;
/// A call that the second knows, one that both know, and one that nobody knows.
const ASK_SECOND: u32 = 90;
const ASK_BOTH: u32 = 91;
const ASK_NOBODY: u32 = 92;

type Log = Arc<Mutex<Vec<String>>>;
/// Each call's answer, or its error.
type Answers = Arc<Mutex<Vec<Result<Vec<u8>, String>>>>;

struct Heard {
    name: &'static str,
    commands: &'static [u32],
    calls: &'static [u32],
    log: Log,
}

impl Extension for Heard {
    fn begin(&mut self, _ctx: &mut SystemCtx) {
        self.log.lock().unwrap().push(format!("{}: begin", self.name));
    }

    fn command(&mut self, _ctx: &mut SystemCtx, op: u32, mut arguments: Reader) -> Option<()> {
        // Read first: each extension has to get the arguments whole, whatever the ones before it read.
        let number = arguments.u32()?;
        self.commands.contains(&op).then(|| {
            self.log.lock().unwrap().push(format!("{}: {op} {number}", self.name));
        })
    }

    fn call(
        &mut self,
        _ctx: &mut SystemCtx,
        op: u32,
        mut request: Reader,
        reply: &mut Writer,
    ) -> Option<Result<(), String>> {
        // Written first: what one writes before it says no is not part of the answer.
        reply.text(self.name);
        let number = request.u32()?;
        self.calls.contains(&op).then(|| {
            reply.u32(number);
            Ok(())
        })
    }
}

struct Csharp {
    /// The bridge's memory, there once its plugin is.
    region: Arc<AtomicUsize>,
    answers: Answers,
}

impl Rules for Csharp {
    fn start(&mut self) -> i32 {
        let region = self.region.load(Relaxed) as *mut u8;
        // SAFETY: the region lives as long as the app, and the engine waits while the rules run. A few short
        // commands and calls are far from the room there is.
        unsafe {
            let out = &mut *region.add(wire::OUT_AT as usize).cast::<wire::Out>();
            for (op, number) in [(FIRST, 1_u32), (SECOND, 2), (BOTH, 3)] {
                let command = [(op | 1 << 16).to_le_bytes(), number.to_le_bytes()].concat();
                let at = region.add((wire::COMMANDS_AT + out.commands_used) as usize);
                std::ptr::copy_nonoverlapping(command.as_ptr(), at, command.len());
                out.commands_used += command.len() as u32;
            }
            let buffer = region.add(wire::CALL_AT as usize);
            for op in [ASK_SECOND, ASK_BOTH, ASK_NOBODY] {
                std::ptr::copy_nonoverlapping(7_u32.to_le_bytes().as_ptr(), buffer, 4);
                let length = call(op, 4);
                let answer = std::slice::from_raw_parts(buffer, length.unsigned_abs() as usize).to_vec();
                self.answers.lock().unwrap().push(if length < 0 {
                    Err(String::from_utf8(answer).expect("a text"))
                } else {
                    Ok(answer)
                });
            }
        }
        0
    }

    fn tick(&mut self) -> i32 {
        0
    }
}

#[test]
fn each_extension_is_asked_in_turn() {
    let (log, answers) = (Log::default(), Answers::default());
    let mut plugins = DefaultPlugins::headless(1, 1);
    plugins.headless = None;
    plugins.ui = None;
    plugins.assets = None;
    let mut app = App::new();
    app.add_plugin(plugins);
    let region = Arc::new(AtomicUsize::new(0));
    app.add_plugin(BridgePlugin::new(Csharp {
        region: region.clone(),
        answers: answers.clone(),
    }));
    let extensions: [(&str, &[u32], &[u32]); 2] = [
        ("first", &[FIRST, BOTH], &[ASK_BOTH]),
        ("second", &[SECOND, BOTH], &[ASK_SECOND, ASK_BOTH]),
    ];
    for (name, commands, calls) in extensions {
        let log = log.clone();
        extend(
            &mut app,
            Heard {
                name,
                commands,
                calls,
                log,
            },
        );
    }
    let bridge = app.resources.expect_mut::<Bridge>();
    region.store(bridge.region.address() as usize, Relaxed);
    bridge.begin();
    app.step_ticks(2);

    assert_eq!(
        *log.lock().unwrap(),
        [
            "first: begin",
            "second: begin",
            "first: 40 1",
            "second: 41 2",
            "first: 42 3",
        ]
    );
    let answer = |name: &str| {
        let mut words = Writer::default();
        words.text(name);
        words.u32(7);
        Ok(words.0)
    };
    assert_eq!(
        *answers.lock().unwrap(),
        [
            answer("second"),
            answer("first"),
            Err(format!("there is no call {ASK_NOBODY}")),
        ]
    );
}
