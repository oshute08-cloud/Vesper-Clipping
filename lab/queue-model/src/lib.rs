//! Standalone model of the native two-slot transfer protocol.
//!
//! The notification channel represents semaphore permits. Each payload is
//! separately protected by the publication and completion counters. The
//! model checks the native protocol, not NVENC or the Windows scheduler.

#[cfg(test)]
mod tests {
    use loom::cell::UnsafeCell;
    use loom::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
    use loom::sync::{Arc, mpsc};
    use loom::thread;

    struct Queue {
        jobs: [UnsafeCell<Option<usize>>; 2],
        submitted: AtomicUsize,
        completed: AtomicUsize,
        failed: AtomicBool,
    }

    fn run(fail_first: bool) {
        let mut model = loom::model::Builder::new();
        model.preemption_bound = Some(3);
        model.check(move || {
            let q = Arc::new(Queue {
                jobs: [UnsafeCell::new(None), UnsafeCell::new(None)],
                submitted: AtomicUsize::new(0),
                completed: AtomicUsize::new(0),
                failed: AtomicBool::new(false),
            });
            let worker = q.clone();
            let (signal, wake) = mpsc::channel();
            let writer = thread::spawn(move || {
                let mut released = 0;
                loop {
                    wake.recv().unwrap();
                    let i = worker.completed.load(SeqCst);
                    if i == worker.submitted.load(SeqCst) {
                        break;
                    }
                    let lease =
                        worker.jobs[i % 2].with_mut(|ptr| unsafe { (*ptr).take().unwrap() });
                    assert_eq!(lease, released);
                    if fail_first && i == 0 {
                        worker.failed.store(true, SeqCst);
                    }
                    // Cancellation still relinquishes the active job and drains
                    // any lease the producer admitted before observing failure.
                    released += 1;
                    worker.completed.fetch_add(1, SeqCst);
                }
                released
            });
            let mut accepted = 0;
            for _ in 0..3 {
                let i = q.submitted.load(SeqCst);
                if q.failed.load(SeqCst) || i - q.completed.load(SeqCst) >= 2 {
                    continue;
                }
                q.jobs[i % 2].with_mut(|ptr| unsafe {
                    assert!((*ptr).replace(accepted).is_none());
                });
                accepted += 1;
                q.submitted.fetch_add(1, SeqCst);
                signal.send(()).unwrap();
            }
            signal.send(()).unwrap();
            assert_eq!(writer.join().unwrap(), accepted);
            assert_eq!(q.completed.load(SeqCst), accepted);
            for cell in &q.jobs {
                cell.with(|ptr| unsafe { assert!((*ptr).is_none()) });
            }
        });
    }

    #[test]
    fn publishes_once_and_joins_after_wrap() {
        run(false);
    }

    #[test]
    fn writer_failure_drops_all_accepted_leases() {
        run(true);
    }
}
