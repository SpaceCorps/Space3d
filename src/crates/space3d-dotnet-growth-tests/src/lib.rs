//! An allocator that counts, for the tests in `tests/`: each of them is a program of its own.
//!
//! With `GROWTH=1` and `-- --nocapture` it prints who asks for a bigger block after the first round.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::sync::{Mutex, MutexGuard, PoisonError};

struct Counting;

static BYTES: AtomicIsize = AtomicIsize::new(0);
static BLOCKS: AtomicIsize = AtomicIsize::new(0);
static TELL: AtomicBool = AtomicBool::new(false);
const BIG: usize = 32 * 1024;

thread_local!(static INSIDE: Cell<bool> = const { Cell::new(false) });

fn tell(old: usize, new: usize) {
    if TELL.load(Relaxed) && new >= BIG && new > old && !INSIDE.replace(true) {
        let trace = std::backtrace::Backtrace::force_capture().to_string();
        let names: Vec<&str> = trace
            .lines()
            .filter(|line| !line.trim_start().starts_with("at "))
            .map(|line| line.trim_start_matches(|c: char| c.is_whitespace() || c.is_ascii_digit() || c == ':'))
            .filter(|name| {
                !["std::", "core::", "alloc::", "__rust", "churn::tell", "backtrace"]
                    .iter()
                    .any(|s| name.starts_with(s))
            })
            .take(9)
            .collect();
        println!("  {old} -> {new} bytes: {}", names.join(" < "));
        INSIDE.set(false);
    }
}

// SAFETY: everything is passed on to the system's allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        BYTES.fetch_add(layout.size() as isize, Relaxed);
        BLOCKS.fetch_add(1, Relaxed);
        tell(0, layout.size());
        // SAFETY: as the caller promises.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        BYTES.fetch_sub(layout.size() as isize, Relaxed);
        BLOCKS.fetch_sub(1, Relaxed);
        // SAFETY: as the caller promises.
        unsafe { System.dealloc(block, layout) }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        BYTES.fetch_add(size as isize - layout.size() as isize, Relaxed);
        tell(layout.size(), size);
        // SAFETY: as the caller promises.
        unsafe { System.realloc(block, layout, size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// Hold this in every test, from before it makes anything: bytes are counted for the whole program, and `cargo test`
/// runs the tests of one program at the same time.
pub fn alone() -> MutexGuard<'static, ()> {
    static ONE: Mutex<()> = Mutex::new(());
    ONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Do one round to get warm, then more of them. Gives the bytes that came with each one after the first.
pub fn rounds(name: &str, mut round: impl FnMut()) -> Vec<isize> {
    round();
    TELL.store(std::env::var_os("GROWTH").is_some(), Relaxed);
    let mut grown = Vec::new();
    for _ in 0..4 {
        let before = BYTES.load(Relaxed);
        round();
        grown.push(BYTES.load(Relaxed) - before);
    }
    TELL.store(false, Relaxed);
    println!(
        "{name}: {grown:?} bytes more after each round, {} in {} blocks now",
        BYTES.load(Relaxed),
        BLOCKS.load(Relaxed)
    );
    grown
}
