#![cfg(not(target_arch = "wasm32"))]

use space3d_tasks::{JoinOnDrop, spawn_compute};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[test]
fn dropping_waits_for_the_work_to_finish() {
    let finished = Arc::new(AtomicBool::new(false));
    let flag = finished.clone();
    let task = JoinOnDrop::new(spawn_compute(move || {
        std::thread::sleep(Duration::from_millis(200));
        flag.store(true, Ordering::SeqCst);
    }));
    drop(task);
    assert!(
        finished.load(Ordering::SeqCst),
        "the work was still running after the drop"
    );
}

#[test]
fn a_value_already_taken_is_not_waited_for() {
    let mut task = JoinOnDrop::new(spawn_compute(|| 7));
    let value = loop {
        if let Some(value) = task.poll() {
            break value;
        }
        std::thread::yield_now();
    };
    assert_eq!(value, 7);
    drop(task); // returns at once: the work is done
}
