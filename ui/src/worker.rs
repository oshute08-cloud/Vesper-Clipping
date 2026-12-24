//! Long-lived threads for work which repeats while a page is open.
//!
//! The graphics driver keeps memory for every thread a process ever started,
//! so one thread per thumbnail or folder check grows without limit.
use std::{
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};

/// A task running for longer than this no longer holds up the next one.
const STUCK: Duration = Duration::from_secs(1);

type Task = Box<dyn FnOnce() + Send>;
#[derive(Default)]
pub struct Worker {
    queue: Option<mpsc::Sender<Task>>,
    started: Arc<Mutex<Option<Instant>>>,
}
impl Worker {
    /// Run a task on the kept thread. If that is stuck, for example with a
    /// drive that stopped responding, the task gets a thread of its own.
    pub fn run(&mut self, task: impl FnOnce() + Send + 'static) {
        let started = *self.started.lock().unwrap();
        if started.is_some_and(|at| at.elapsed() > STUCK) {
            std::thread::spawn(task);
            return;
        }
        let queue = self.queue.get_or_insert_with(|| {
            let (tx, rx) = mpsc::channel::<Task>();
            let started = self.started.clone();
            // Ends when the owner drops its sender.
            std::thread::spawn(move || {
                for task in rx {
                    *started.lock().unwrap() = Some(Instant::now());
                    task();
                    *started.lock().unwrap() = None;
                }
            });
            tx
        });
        if let Err(mpsc::SendError(task)) = queue.send(Box::new(task)) {
            std::thread::spawn(task);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_share_a_thread_and_pass_a_stuck_one() {
        let mut worker = Worker::default();
        let (tx, rx) = mpsc::channel();
        let wait = Duration::from_secs(5);
        let mut ids = Vec::new();
        // Ask again as soon as a result arrives, as the Library does.
        for _ in 0..500 {
            let tx = tx.clone();
            worker.run(move || tx.send(std::thread::current().id()).unwrap());
            ids.push(rx.recv_timeout(wait).unwrap());
        }
        assert!(ids.iter().all(|id| *id == ids[0]));
        let (release, stuck) = mpsc::channel::<()>();
        worker.run(move || {
            let _ = stuck.recv();
        });
        std::thread::sleep(STUCK + Duration::from_millis(100));
        worker.run(move || tx.send(std::thread::current().id()).unwrap());
        assert_ne!(rx.recv_timeout(wait).unwrap(), ids[0]);
        release.send(()).unwrap();
    }
}
