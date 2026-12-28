//! The threads that compile pipelines, for all devices of the program together. There are as
//! many as had work at the same time.
//!
//! Once started they stay and wait for more, because on Windows a thread that ends can stop the
//! whole program: it holds the lock of the system's loader while the graphics driver tidies up
//! after it under a lock of its own, and another thread that creates a device holds that one
//! while the driver loads a library. Both wait for ever then (seen with an NVIDIA driver).

use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread;

struct Waiting {
    work: VecDeque<Box<dyn FnOnce() + Send>>,
    /// Threads that wait for work.
    idle: usize,
}

static WAITING: Mutex<Waiting> = Mutex::new(Waiting {
    work: VecDeque::new(),
    idle: 0,
});
static MORE: Condvar = Condvar::new();

/// Nothing panics while it holds one of the locks here.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Do `work` on one of the threads.
pub fn spawn<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Handle<T> {
    let shared = Arc::new((Mutex::new(None), Condvar::new()));
    let there = shared.clone();
    let work = Box::new(move || {
        // Whatever `work` owns is gone when others see its end.
        let end = catch_unwind(AssertUnwindSafe(work));
        *lock(&there.0) = Some(end);
        there.1.notify_all();
    });
    let mut waiting = lock(&WAITING);
    waiting.work.push_back(work);
    if waiting.work.len() <= waiting.idle {
        MORE.notify_one();
    } else {
        thread::Builder::new()
            .name("space3d-pipeline".into())
            // Shader translation recurses deeply in debug builds.
            .stack_size(8 << 20)
            .spawn(serve)
            .expect("a thread for a pipeline");
    }
    Handle(shared)
}

fn serve() {
    let mut waiting = lock(&WAITING);
    loop {
        if let Some(work) = waiting.work.pop_front() {
            drop(waiting);
            work();
            waiting = lock(&WAITING);
        } else {
            waiting.idle += 1;
            waiting = MORE.wait(waiting).unwrap_or_else(PoisonError::into_inner);
            waiting.idle -= 1;
        }
    }
}

/// Work on one of the threads: what a [`thread::JoinHandle`] is for a thread.
pub struct Handle<T>(Arc<(Mutex<Option<thread::Result<T>>>, Condvar)>);

impl<T> Handle<T> {
    pub fn is_finished(&self) -> bool {
        lock(&self.0.0).is_some()
    }

    /// What the work returned, or its panic. Waits for it.
    pub fn join(self) -> thread::Result<T> {
        let (end, ended) = &*self.0;
        let mut end = ended
            .wait_while(lock(end), |end| end.is_none())
            .unwrap_or_else(PoisonError::into_inner);
        end.take().expect("it was waited for")
    }
}

#[cfg(test)]
mod tests {
    use super::spawn;
    use std::collections::HashSet;
    use std::sync::{Arc, Barrier};

    #[test]
    fn work_is_done_at_the_same_time_and_by_threads_that_stay() {
        let mut threads = HashSet::new();
        for _ in 0..100 {
            // Each of the two waits for the other one.
            let both = Arc::new(Barrier::new(2));
            let meet = |both: Arc<Barrier>| {
                spawn(move || {
                    both.wait();
                    std::thread::current().id()
                })
            };
            let (a, b) = (meet(both.clone()), meet(both));
            threads.extend([a.join().unwrap(), b.join().unwrap()]);
        }
        // (Pipelines of other tests may take some meanwhile.)
        assert!(threads.len() < 100, "{} threads", threads.len());
    }

    #[test]
    fn a_panic_belongs_to_the_one_who_asks() {
        let work = spawn(|| -> u32 { std::panic::resume_unwind(Box::new("no such shader")) });
        let panic = work.join().unwrap_err();
        assert_eq!(panic.downcast_ref(), Some(&"no such shader"));
        let work = spawn(|| 7);
        while !work.is_finished() {
            std::thread::yield_now();
        }
        assert_eq!(work.join().unwrap(), 7);
    }
}
