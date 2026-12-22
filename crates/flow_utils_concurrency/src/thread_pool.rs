/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Utilities for creating the initial thread pool.

#[cfg(not(target_arch = "wasm32"))]
use std::env;
use std::num::NonZeroUsize;
use std::str::FromStr;
use std::sync::LazyLock;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::OnceLock;

#[cfg(not(target_arch = "wasm32"))]
use human_bytes::human_bytes;
#[cfg(not(target_arch = "wasm32"))]
use tracing::debug;
#[cfg(not(target_arch = "wasm32"))]
use tracing::info;

#[cfg(not(target_arch = "wasm32"))]
use crate::display::number_thousands;
use crate::lock::Mutex;

/// The stack size for all created threads.
///
/// Can be overridden by setting the `FLOW_STACK_SIZE` environment variable (in bytes).
/// The Flow type checker uses deep recursion (e.g., dispatch::__flow), so we need a
/// large stack.
#[cfg(not(target_arch = "wasm32"))]
pub const DEFAULT_STACK_SIZE: usize = {
    if cfg!(debug_assertions) {
        256 * 1024 * 1024
    } else if cfg!(windows) {
        64 * 1024 * 1024
    } else {
        32 * 1024 * 1024
    }
};

#[derive(Default, Debug, Copy, Clone, PartialEq, Eq)]
pub enum ThreadCount {
    #[default]
    AllThreads,
    NumThreads(NonZeroUsize),
}

impl FromStr for ThreadCount {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.parse::<usize>() {
            Ok(n) => match NonZeroUsize::new(n) {
                None => Ok(ThreadCount::AllThreads),
                Some(n) => Ok(ThreadCount::NumThreads(n)),
            },
            Err(e) => Err(format!(
                "Failed to parse thread count, expected number, failed due to {e}"
            )),
        }
    }
}

static THREADS: LazyLock<Mutex<ThreadCount>> = LazyLock::new(|| Mutex::new(ThreadCount::default()));

#[cfg(not(target_arch = "wasm32"))]
static RAYON_GLOBAL_THREAD_POOL: OnceLock<()> = OnceLock::new();

/// Set up the global thread pool.
pub fn init_thread_pool(threads: ThreadCount) {
    *THREADS.lock() = threads;
}

/// Initializes Rayon's global pool with the requested worker count.
///
/// Call this before using Rayon's global APIs. The global pool can only be initialized once per
/// process.
#[cfg(not(target_arch = "wasm32"))]
pub fn init_rayon_global_thread_pool(threads: NonZeroUsize) {
    RAYON_GLOBAL_THREAD_POOL.get_or_init(|| {
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads.get())
            .build_global()
            .expect("global Rayon thread pool should not already be initialized");
    });
}

fn logical_parallelism() -> NonZeroUsize {
    #[cfg(target_arch = "wasm32")]
    {
        NonZeroUsize::new(1).expect("1 should be non-zero")
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::available_parallelism()
            .unwrap_or_else(|_| NonZeroUsize::new(1).expect("1 should be non-zero"))
    }
}

/// Return the physical core count for sizing CPU worker pools.
pub fn physical_parallelism() -> NonZeroUsize {
    #[cfg(target_arch = "wasm32")]
    {
        logical_parallelism()
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        NonZeroUsize::new(num_cpus::get_physical()).unwrap_or_else(logical_parallelism)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub struct ThreadPool(Option<rayon::ThreadPool>);

#[cfg(target_arch = "wasm32")]
pub struct ThreadPool;

impl ThreadPool {
    #[cfg(not(target_arch = "wasm32"))]
    fn stack_size() -> usize {
        match env::var("FLOW_STACK_SIZE") {
            Ok(s) => {
                let res = s
                    .parse::<usize>()
                    .unwrap_or_else(|_| panic!("$FLOW_STACK_SIZE must be a number, got {s}"));
                info!(
                    "Using stack size of {} bytes (due to `$FLOW_STACK_SIZE`)",
                    number_thousands(res)
                );
                res
            }
            Err(_) => DEFAULT_STACK_SIZE,
        }
    }

    pub fn with_thread_count(count: ThreadCount) -> Self {
        #[cfg(target_arch = "wasm32")]
        {
            let _ = count;
            return Self;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let stack_size = Self::stack_size();
            let threads = match count {
                ThreadCount::AllThreads => physical_parallelism(),
                ThreadCount::NumThreads(threads) => threads,
            };
            let builder = rayon::ThreadPoolBuilder::new()
                .stack_size(stack_size)
                .num_threads(threads.get());
            let pool = builder.build().expect("To be able to build a thread pool");
            // Only print the message once
            debug!(
                "Running with {} threads ({} stack size)",
                pool.current_num_threads(),
                human_bytes(stack_size as f64)
            );
            Self(Some(pool))
        }
    }

    pub fn new() -> Self {
        Self::with_thread_count(*THREADS.lock())
    }

    pub fn spawn_many(&self, f: impl Fn() + Sync) {
        #[cfg(target_arch = "wasm32")]
        {
            f();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            match &self.0 {
                None => f(),
                Some(pool) => {
                    pool.scope(|s| {
                        for _ in 0..pool.current_num_threads() {
                            // Only run work on Rayon threads, as we increased their stack limit
                            s.spawn(|_| f());
                        }
                    })
                }
            }
        }
    }

    pub fn async_spawn(&self, f: impl FnOnce() + Send + 'static) {
        #[cfg(target_arch = "wasm32")]
        {
            f();
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            match &self.0 {
                None => f(),
                Some(pool) => {
                    pool.spawn(f);
                }
            }
        }
    }

    /// Run a closure on every thread in the pool exactly once.
    /// Unlike `spawn_many`, this guarantees every thread executes (no work-stealing skips).
    pub fn broadcast<F: Fn(usize) + Sync>(&self, f: F) {
        #[cfg(target_arch = "wasm32")]
        {
            f(0);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            match &self.0 {
                None => f(0),
                Some(pool) => {
                    pool.broadcast(|ctx| f(ctx.index()));
                }
            }
        }
    }

    // See rayon::ThreadPool::install
    pub fn install<OP, R>(&self, op: OP) -> R
    where
        OP: FnOnce() -> R + Send,
        R: Send,
    {
        #[cfg(target_arch = "wasm32")]
        {
            op()
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            match &self.0 {
                None => op(),
                Some(pool) => pool.install(op),
            }
        }
    }

    // See rayon::ThreadPool::join
    pub fn join<A, B, RA, RB>(&self, oper_a: A, oper_b: B) -> (RA, RB)
    where
        A: FnOnce() -> RA + Send,
        B: FnOnce() -> RB + Send,
        RA: Send,
        RB: Send,
    {
        #[cfg(target_arch = "wasm32")]
        {
            (oper_a(), oper_b())
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            match &self.0 {
                None => (oper_a(), oper_b()),
                Some(pool) => pool.join(oper_a, oper_b),
            }
        }
    }

    /// Get the number of worker threads in the pool.
    ///
    /// Returns the number of threads for calculating optimal batch sizes.
    /// Returns 1 if running on WASM (no thread pool).
    pub fn num_workers(&self) -> usize {
        #[cfg(target_arch = "wasm32")]
        {
            1
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            match &self.0 {
                None => 1,
                Some(pool) => pool.current_num_threads(),
            }
        }
    }
}
