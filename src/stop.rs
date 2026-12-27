//! How a background job stops a read that waits on a database (S-110 §4).
//! The UI thread drops the job's [`StopOnDrop`]; the read, in the job's
//! thread, says how to interrupt it ([`interruptible`]).

use std::cell::RefCell;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Stops the reads of one job when dropped.
pub struct StopOnDrop(Arc<Stop>);

/// What a job and its [`StopOnDrop`] share.
#[derive(Default)]
pub struct Stop(Mutex<State>);

#[derive(Default)]
struct State {
    stopped: bool,
    /// Interrupts the read that runs now.
    interrupt: Option<Box<dyn FnOnce() + Send>>,
}

thread_local! {
    /// The job that runs in this thread.
    static JOB: RefCell<Option<Arc<Stop>>> = const { RefCell::new(None) };
}

impl StopOnDrop {
    pub fn new() -> (Self, Arc<Stop>) {
        let stop = Arc::new(Stop::default());
        (Self(stop.clone()), stop)
    }
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        let interrupt = {
            let mut state = self.0.lock();
            state.stopped = true;
            state.interrupt.take()
        };
        if let Some(interrupt) = interrupt {
            interrupt();
        }
    }
}

impl Stop {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Run a job's `work`: its reads stop with this.
    pub fn run<T>(self: Arc<Self>, work: impl FnOnce() -> T) -> T {
        /// Puts the outer job back, after a panic too: the thread is reused.
        struct Restore(Option<Arc<Stop>>);
        impl Drop for Restore {
            fn drop(&mut self) {
                JOB.set(self.0.take());
            }
        }
        let _restore = Restore(JOB.replace(Some(self)));
        work()
    }
}

/// Run `read`. If its job stops meanwhile, `interrupt` runs once, on the UI
/// thread: it must not wait. With no job (the command line), `read` runs alone.
/// A read that starts after the stop must see [`stopped`]: its `interrupt`
/// never runs. An interrupt between two queries has no effect, so `read` also asks
/// [`stopped`] between its batches.
pub fn interruptible<T>(interrupt: impl FnOnce() + Send + 'static, read: impl FnOnce() -> T) -> T {
    let job = JOB.with_borrow(Clone::clone);
    if let Some(job) = &job {
        job.lock().interrupt = Some(Box::new(interrupt));
    }
    let out = read();
    if let Some(job) = &job {
        job.lock().interrupt = None;
    }
    out
}

/// Whether the job of this thread was cancelled.
pub fn stopped() -> bool {
    JOB.with_borrow(|job| job.as_ref().is_some_and(|job| job.lock().stopped))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn a_drop_interrupts_the_read_that_runs() {
        let calls = Arc::new(AtomicUsize::new(0));
        let call = |c: &Arc<AtomicUsize>| {
            let c = c.clone();
            move || {
                c.fetch_add(1, Ordering::SeqCst);
            }
        };
        let (job, stop) = StopOnDrop::new();
        stop.run(|| {
            interruptible(call(&calls), || assert!(!stopped()));
            interruptible(call(&calls), || {
                drop(job);
                assert!(stopped());
            });
        });
        // only the second read ran when the job stopped
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(!stopped(), "no job runs in this thread now");
    }
}
