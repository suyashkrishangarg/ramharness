//! A dedicated blocking pool for the synchronous MXC SDK.
//!
//! The MXC SDK blocks: `run` waits for the container to exit, and even `spawn`
//! can wait on backend setup. Calling it from an async runtime worker would
//! stall unrelated tasks, so every SDK call goes through this pool.
//!
//! The pool is deliberately small and bounded. Containers are expensive and a
//! large queue would only hide a scheduler bug; backpressure is the honest
//! behaviour. Work submitted from a pool worker runs inline, so a backend that
//! already holds a worker can call another pool-backed helper without
//! deadlocking.

use std::any::Any;
use std::cell::Cell;
use std::panic::AssertUnwindSafe;
use std::sync::OnceLock;
use std::sync::mpsc;
use std::thread;

/// Why a pool job did not produce a value.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PoolError {
    #[error("the blocking pool rejected the job: {0}")]
    Closed(String),
    #[error("a blocking pool job panicked: {0}")]
    Panicked(String),
    #[error("the blocking pool worker disappeared before returning a result")]
    WorkerGone,
}

thread_local! {
    static ON_POOL: Cell<bool> = const { Cell::new(false) };
}

type Job = Box<dyn FnOnce() + Send + 'static>;

/// A fixed set of worker threads that run blocking jobs.
#[derive(Debug)]
pub struct BlockingPool {
    sender: mpsc::SyncSender<Job>,
    workers: usize,
}

static GLOBAL: OnceLock<BlockingPool> = OnceLock::new();

impl BlockingPool {
    /// Starts `workers` threads with a bounded queue of `queue` jobs.
    ///
    /// A zero worker count is treated as one; the pool always has a thread to
    /// run the job it accepts.
    pub fn new(workers: usize, queue: usize) -> Self {
        let workers = workers.max(1);
        let (sender, receiver) = mpsc::sync_channel::<Job>(queue.max(1));
        let receiver = std::sync::Arc::new(std::sync::Mutex::new(receiver));
        for index in 0..workers {
            let receiver = std::sync::Arc::clone(&receiver);
            let _ = thread::Builder::new()
                .name(format!("ramharness-blocking-{index}"))
                .stack_size(8 * 1024 * 1024)
                .spawn(move || {
                    loop {
                        let job = {
                            let guard = match receiver.lock() {
                                Ok(guard) => guard,
                                Err(poisoned) => poisoned.into_inner(),
                            };
                            guard.recv()
                        };
                        let Ok(job) = job else {
                            return;
                        };
                        ON_POOL.with(|flag| flag.set(true));
                        job();
                        ON_POOL.with(|flag| flag.set(false));
                    }
                });
        }
        Self { sender, workers }
    }

    /// The process-wide pool used by the MXC backend.
    pub fn global() -> &'static Self {
        GLOBAL.get_or_init(|| {
            let workers = thread::available_parallelism()
                .map(std::num::NonZeroUsize::get)
                .unwrap_or(4)
                .clamp(2, 8);
            Self::new(workers, 256)
        })
    }

    /// Number of worker threads.
    pub fn workers(&self) -> usize {
        self.workers
    }

    /// Runs `job` on a worker and waits for its result.
    ///
    /// Called from a worker, the job runs inline: nesting is common in the
    /// backend (a lifecycle wait inside an execution job) and must not consume
    /// a second worker or deadlock a one-worker pool.
    pub fn run<F, T>(&self, job: F) -> Result<T, PoolError>
    where
        F: FnOnce() -> T + Send + 'static,
        T: Send + 'static,
    {
        if ON_POOL.with(Cell::get) {
            return Ok(job());
        }

        let (sender, receiver) = mpsc::sync_channel(1);
        let wrapped = move || {
            let outcome = std::panic::catch_unwind(AssertUnwindSafe(job));
            let _ = sender.send(outcome);
        };
        self.sender
            .send(Box::new(wrapped))
            .map_err(|error| PoolError::Closed(error.to_string()))?;

        match receiver.recv() {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(payload)) => Err(PoolError::Panicked(panic_message(payload))),
            Err(error) => Err(PoolError::Closed(error.to_string())),
        }
    }
}

fn panic_message(payload: Box<dyn Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        return (*message).to_string();
    }
    if let Some(message) = payload.downcast_ref::<String>() {
        return message.clone();
    }
    "non-string panic payload".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    #[test]
    fn a_job_runs_off_the_calling_thread() {
        let pool = BlockingPool::new(1, 4);
        let caller = thread::current().id();
        let worker = pool
            .run(move || thread::current().id())
            .expect("job result");
        assert_ne!(caller, worker);
    }

    #[test]
    fn nested_jobs_run_inline_without_deadlocking_a_single_worker() {
        let pool = Arc::new(BlockingPool::new(1, 4));
        let inner = Arc::clone(&pool);
        let value = pool
            .run(move || inner.run(|| 7).expect("inner"))
            .expect("outer");
        assert_eq!(value, 7);
    }

    #[test]
    fn work_is_distributed_across_workers() {
        let pool = Arc::new(BlockingPool::new(2, 8));
        let seen = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..4 {
            let pool = Arc::clone(&pool);
            let seen = Arc::clone(&seen);
            handles.push(thread::spawn(move || {
                pool.run(move || {
                    thread::sleep(Duration::from_millis(10));
                    seen.fetch_add(1, Ordering::SeqCst);
                })
                .expect("job");
            }));
        }
        for handle in handles {
            handle.join().expect("join");
        }
        assert_eq!(seen.load(Ordering::SeqCst), 4);
    }

    #[test]
    fn a_panicking_job_is_reported_not_propagated() {
        let pool = BlockingPool::new(1, 4);
        let error = pool
            .run(|| panic!("boom"))
            .expect_err("panic must be reported");
        assert!(matches!(error, PoolError::Panicked(message) if message.contains("boom")));
    }
}
