//! Compiling mesh pipelines (forward, G-buffer and depth) off the frame's thread.
//!
//! A pipeline costs the driver 50 ms to several seconds of one processor. A [`Job`] owns
//! everything that one takes, so a worker thread can compile it, and all the pipelines a frame
//! misses compile at the same time. Where threads cannot help, a job runs where it is added
//! instead (see [`threads`]).

use super::PipelineKey;
use crate::instance::InstanceLayout;
use crate::shader::CustomShader;
use std::collections::VecDeque;
use std::sync::{Arc, OnceLock};

/// Threads compiling at the same time, at most: on large machines the memory that each
/// compiler takes sets the limit, not the processors.
#[cfg(not(target_arch = "wasm32"))]
const MAX_THREADS: usize = 12;

/// How many threads may compile pipelines of `device` at the same time: as many as there are
/// processors besides the caller's. 0: a job runs where it is added.
///
/// That is so in the browser, which has no threads to use here and hands pipelines to its own
/// compiler, and on GL, where everything needs the one context: while a thread compiles in it,
/// another one that wants to draw waits, and wgpu takes a wait of a second for a deadlock.
fn threads(device: &wgpu::Device) -> usize {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = device;
        0
    }
    #[cfg(not(target_arch = "wasm32"))]
    match device.adapter_info().backend {
        wgpu::Backend::Gl => 0,
        _ => std::thread::available_parallelism().map_or(1, |n| (n.get() - 1).clamp(1, MAX_THREADS)),
    }
}

/// A shader module shared by the pipelines of one [`super::ModuleKey`]: the first job that needs
/// it makes it, the others wait for that.
pub(super) type SharedModule = Arc<OnceLock<Result<wgpu::ShaderModule, String>>>;

/// Which pipeline of the cache a job compiles.
#[derive(Clone, Copy, Debug)]
pub(super) enum Target {
    /// [`super::Pipelines::forward`].
    Forward(PipelineKey),
    /// [`super::Pipelines::depth`] (with the key and bias it is cached by).
    Depth(PipelineKey, wgpu::DepthBiasState),
}

/// Everything it takes to compile one pipeline.
pub(super) struct Job {
    pub target: Target,
    pub device: wgpu::Device,
    pub layout: &'static InstanceLayout,
    pub pipeline_layout: wgpu::PipelineLayout,
    pub module: SharedModule,
    pub custom: Option<Arc<CustomShader>>,
    pub glsl_es_300: bool,
}

/// A compiled pipeline.
pub(super) struct Built {
    pub pipeline: wgpu::RenderPipeline,
    /// Portability warning of its custom shader ([`super::forward::validate_custom_wgsl`]).
    pub warning: Option<String>,
    /// What its error scopes say, where they answer later (the browser).
    pub error: Option<space3d_tasks::Task<Option<String>>>,
}

pub(super) type Outcome = Result<Built, String>;

impl Job {
    fn compile(&self) -> Outcome {
        match self.target {
            Target::Forward(key) => self.compile_forward(key),
            Target::Depth(key, bias) => Ok(self.compile_depth(key, bias)),
        }
    }
}

/// A job that has started.
enum Running {
    #[cfg(not(target_arch = "wasm32"))]
    Thread(super::workers::Handle<Outcome>),
    Done(Box<Outcome>),
}

impl Running {
    fn start(job: Job, threads: usize) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        if threads > 0 {
            return Self::Thread(super::workers::spawn(move || job.compile()));
        }
        let _ = threads;
        Self::Done(Box::new(job.compile()))
    }

    fn is_done(&self) -> bool {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Self::Thread(thread) => thread.is_finished(),
            Self::Done(_) => true,
        }
    }

    /// The outcome, waiting for it if need be.
    fn outcome(self) -> Outcome {
        match self {
            // A panic in there (a wgpu error of a built-in shader in a debug build) belongs to
            // the caller, as if it had compiled the pipeline itself.
            #[cfg(not(target_arch = "wasm32"))]
            Self::Thread(thread) => thread.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            Self::Done(outcome) => *outcome,
        }
    }
}

/// The pipelines on their way, in the order they were asked for.
pub(super) struct Builds {
    threads: usize,
    /// Waiting for a thread.
    queued: VecDeque<Job>,
    running: Vec<(Target, Running)>,
    /// Start nothing (tests: a build that is on its way for as long as the test wants).
    #[cfg(any(test, feature = "test-support"))]
    pub held: bool,
}

impl Builds {
    pub fn new(device: &wgpu::Device) -> Self {
        Self {
            threads: threads(device),
            queued: VecDeque::new(),
            running: Vec::new(),
            #[cfg(any(test, feature = "test-support"))]
            held: false,
        }
    }

    pub fn add(&mut self, job: Job) {
        self.queued.push_back(job);
        self.start();
    }

    pub fn len(&self) -> usize {
        self.queued.len() + self.running.len()
    }

    /// Forget the jobs that have not started and that nobody wants any more. (Those that have
    /// started end by themselves; [`super::Pipelines`] drops what they bring.)
    pub fn retain(&mut self, wanted: impl Fn(&Target) -> bool) {
        self.queued.retain(|job| wanted(&job.target));
    }

    /// The next pipeline that is done. With `wait`, waits for one as long as any is on its way.
    pub fn next(&mut self, wait: bool) -> Option<(Target, Outcome)> {
        #[cfg(any(test, feature = "test-support"))]
        if wait {
            self.held = false;
        }
        self.start();
        let done = self.running.iter().position(|(_, job)| job.is_done());
        let i = done.or((wait && !self.running.is_empty()).then_some(0))?;
        let (target, job) = self.running.remove(i);
        let outcome = job.outcome();
        // Its thread is free for another one.
        self.start();
        Some((target, outcome))
    }

    /// Start waiting jobs, as many as may run at the same time.
    fn start(&mut self) {
        #[cfg(any(test, feature = "test-support"))]
        if self.held {
            return;
        }
        while (self.threads == 0 || self.running.len() < self.threads)
            && let Some(job) = self.queued.pop_front()
        {
            self.running.push((job.target, Running::start(job, self.threads)));
        }
    }
}

impl Drop for Builds {
    /// Wait for what has started: a program that ends while its driver compiles may crash in it.
    fn drop(&mut self) {
        self.queued.clear();
        #[cfg(not(target_arch = "wasm32"))]
        for (_, job) in self.running.drain(..) {
            if let Running::Thread(thread) = job {
                let _ = thread.join();
            }
        }
    }
}
