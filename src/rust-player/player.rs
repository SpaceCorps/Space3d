//! Small Rust frontend for the native Space3d player. Built once per SDK version.
use std::{ffi::c_void, ptr};
#[allow(dead_code)]
#[cfg_attr(not(unified_runtime), path = "out/wire.rs")]
#[cfg_attr(unified_runtime, path = "../crates/space3d-dotnet-wire/src/lib.rs")]
mod wire;

type Callback = unsafe extern "C" fn(*mut c_void) -> i32;
type FrameCallback = unsafe extern "C" fn(*mut c_void, *mut c_void) -> u32;
#[cfg_attr(not(unified_runtime), link(name = "space3d_dotnet_native", kind = "raw-dylib"))]
#[cfg_attr(all(unified_runtime, windows), link(name = "space3d", kind = "raw-dylib"))]
#[cfg_attr(all(unified_runtime, not(windows)), link(name = "space3d"))]
unsafe extern "C" {
    #[cfg(unified_runtime)]
    fn s3d_abi_version() -> u32;
    fn s3d_hash() -> u64;
    fn s3d_new(start: Callback, tick: Callback, who: *mut c_void) -> *mut c_void;
    fn s3d_window(
        start: Callback,
        tick: Callback,
        who: *mut c_void,
        title: *const u8,
        len: u32,
        net: *const c_void,
        buf: *mut u8,
        cap: u32,
        used: *mut u32,
    ) -> *mut c_void;
    fn s3d_run(app: *mut c_void, frame: FrameCallback, who: *mut c_void, buf: *mut u8, cap: u32) -> u32;
    fn s3d_mail_problem(mail: *mut c_void, buf: *mut u8, cap: u32) -> u32;
    fn s3d_file(app: *mut c_void, path: *const u8, path_len: u32, data: *const u8, len: u32);
    fn s3d_region(app: *mut c_void) -> *mut u8;
    fn s3d_begin(app: *mut c_void);
    fn s3d_key(app: *mut c_void, key: *const u8, len: u32, down: u32) -> u32;
    fn s3d_step(app: *mut c_void, ticks: u32) -> u32;
    fn s3d_problem(app: *mut c_void, buf: *mut u8, cap: u32) -> u32;
    fn s3d_free(app: *mut c_void);
}

pub struct Frame<'a> {
    pub dt: f32,
    pub arrows: [f32; 2],
    rows: &'a mut [wire::Row],
}

impl Frame<'_> {
    pub fn position(&self, slot: usize) -> Option<[f32; 3]> {
        self.rows
            .get(slot)
            .filter(|r| r.flags & wire::ALIVE != 0)
            .map(|r| r.position)
    }
    pub fn set_position(&mut self, slot: usize, position: [f32; 3]) {
        if let Some(row) = self.rows.get_mut(slot).filter(|r| r.flags & wire::ALIVE != 0) {
            row.position = position;
            row.changed |= wire::CHANGED_POSITION;
        }
    }
}

pub trait Game {
    fn tick(&mut self, frame: &mut Frame<'_>);
}

struct Player<'a> {
    game: &'a mut dyn Game,
    region: *mut u8,
    commands: Vec<u32>,
    error: Option<String>,
}

const PATH: &str = "assets/scene.ron";

fn text(out: &mut Vec<u32>, s: &str) {
    out.push(s.len() as u32);
    for chunk in s.as_bytes().chunks(4) {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        out.push(u32::from_le_bytes(word));
    }
}

fn command(out: &mut Vec<u32>, op: u32, args: impl FnOnce(&mut Vec<u32>)) {
    let at = out.len();
    out.push(0);
    args(out);
    let len = out.len() - at - 1;
    assert!(len <= u16::MAX as usize);
    out[at] = op | ((len as u32) << 16);
}

fn setup(count: u32) -> Vec<u32> {
    assert!((1..=wire::MAX_ROWS).contains(&count));
    let mut out = Vec::new();
    command(&mut out, wire::SPAWN, |words| {
        text(words, PATH);
        words.extend([0, 0, 0, 0, count]);
        for slot in 0..count {
            words.extend([slot, 1]);
        }
    });
    for (part, key) in [
        (wire::PART_LEFT, "ArrowLeft"),
        (wire::PART_RIGHT, "ArrowRight"),
        (wire::PART_UP, "ArrowUp"),
        (wire::PART_DOWN, "ArrowDown"),
    ] {
        command(&mut out, wire::BIND, |words| {
            words.extend([0, part]);
            text(words, key);
        });
    }
    assert!(out.len() * 4 <= wire::COMMAND_BYTES as usize);
    out
}

// SAFETY for callbacks: the player owns the region for the whole run, with exclusive
// access during each callback. s3d_hash is checked before registration. All blocks
// are 16-byte aligned, disjoint, and the engine holds no references during a tick.
unsafe extern "C" fn start(who: *mut c_void) -> i32 {
    // SAFETY: context lives on the calling thread until the last callback returns.
    unsafe {
        let ctx = &mut *who.cast::<Player>();
        let dest = ctx.region.add(wire::COMMANDS_AT as usize).cast::<u32>();
        ptr::copy_nonoverlapping(ctx.commands.as_ptr(), dest, ctx.commands.len());
        ctx.region
            .add(wire::OUT_AT as usize)
            .cast::<wire::Out>()
            .write(wire::Out {
                commands_used: (ctx.commands.len() * 4) as u32,
                ..Default::default()
            });
    }
    0
}

unsafe extern "C" fn tick(who: *mut c_void) -> i32 {
    // SAFETY: see start. The Frame cannot escape the callback.
    unsafe {
        let ctx = &mut *who.cast::<Player>();
        let base = ctx.region;
        let header = base.cast::<wire::Header>().read();
        if header.app_state != wire::APP_RUNS {
            return 0;
        }
        if header.rows_used > wire::MAX_ROWS {
            ctx.error = Some("Invalid row count".into());
            return 1;
        }
        let input = base.add(wire::ACTIONS_AT as usize).cast::<wire::Action>().read();
        let rows = std::slice::from_raw_parts_mut(
            base.add(wire::ROWS_AT as usize).cast::<wire::Row>(),
            header.rows_used as usize,
        );
        ctx.game.tick(&mut Frame {
            dt: header.step,
            arrows: [input.x, input.y],
            rows,
        });
        base.add(wire::OUT_AT as usize).cast::<wire::Out>().write(wire::Out {
            rows_used: header.rows_used,
            rows_changed: u32::from(rows.iter().any(|r| r.changed != 0)),
            ..Default::default()
        });
    }
    0
}

fn message(buf: &[u8], n: u32) -> String {
    String::from_utf8_lossy(&buf[..n as usize]).into_owned()
}

unsafe extern "C" fn frame(who: *mut c_void, mail: *mut c_void) -> u32 {
    let mut buf = [0; 1024];
    // SAFETY: mail is live for this callback and buf has the advertised size.
    unsafe {
        let n = s3d_mail_problem(mail, buf.as_mut_ptr(), buf.len() as u32);
        if n > 0 {
            (*who.cast::<Player>()).error = Some(message(&buf, n));
            return 0;
        }
    }
    1
}

/// Either play on desktop or run a fixed number of ticks with one key held.
pub enum Mode<'a> {
    Desktop,
    Test { key: &'a str, ticks: u32 },
}

/// Scene entities occupy consecutive slots in file order. Call from main.
pub fn run(title: &str, scene: &str, count: u32, game: &mut dyn Game, mode: Mode<'_>) -> Result<(), String> {
    let mut ctx = Player {
        game,
        region: ptr::null_mut(),
        commands: setup(count),
        error: None,
    };
    let who = ptr::from_mut(&mut ctx).cast::<c_void>();
    let mut buf = [0; 1024];
    let cap = buf.len() as u32;
    let mut used = 0;
    // SAFETY: calls use a single app and thread. s3d_file copies its inputs.
    // The test branch frees the app, while s3d_run consumes the desktop app.
    unsafe {
        #[cfg(unified_runtime)]
        if s3d_abi_version() >> 16 != 1 {
            return Err("Incompatible engine ABI".into());
        }
        if s3d_hash() != wire::layout_hash() {
            return Err("Incompatible engine and SDK".into());
        }
        let app = match mode {
            Mode::Desktop => s3d_window(
                start,
                tick,
                who,
                title.as_ptr(),
                title.len() as u32,
                ptr::null(),
                buf.as_mut_ptr(),
                cap,
                &mut used,
            ),
            Mode::Test { .. } => s3d_new(start, tick, who),
        };
        if app.is_null() {
            return Err(message(&buf, used));
        }
        (*who.cast::<Player>()).region = s3d_region(app);
        s3d_file(
            app,
            PATH.as_ptr(),
            PATH.len() as u32,
            scene.as_ptr(),
            scene.len() as u32,
        );
        s3d_begin(app);
        match mode {
            Mode::Desktop => {
                used = s3d_run(app, frame, who, buf.as_mut_ptr(), cap);
            }
            Mode::Test { key, ticks } => {
                let started = s3d_step(app, 1) != 0;
                let bound = s3d_key(app, key.as_ptr(), key.len() as u32, 1) != 0;
                let ok = started && bound && s3d_step(app, ticks) != 0;
                used = s3d_problem(app, buf.as_mut_ptr(), cap);
                s3d_free(app);
                if !ok && used == 0 {
                    return Err("Simulation failed or unknown key".into());
                }
            }
        }
    }
    if used != 0 {
        return Err(message(&buf, used));
    }
    if let Some(reason) = ctx.error {
        return Err(reason);
    }
    Ok(())
}
