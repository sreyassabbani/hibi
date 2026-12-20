//! One background thread that writes app data in order, so typing never waits for the disk.

use std::io;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use rune::Waker;

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
pub struct Writer {
    thread: Option<(Sender<Job>, JoinHandle<()>)>,
    /// The first failure nobody has been told about.
    error: Arc<Mutex<Option<String>>>,
    pub waker: Option<Waker>,
}

impl Writer {
    /// Runs `job` after the ones before it. A failure is reported as `what`.
    pub fn run(&mut self, what: String, job: impl FnOnce() -> io::Result<()> + Send + 'static) {
        let error = self.error.clone();
        let waker = self.waker.clone();
        let job: Job = Box::new(move || {
            if let Err(err) = job() {
                error
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get_or_insert(format!("{what} {err}"));
                if let Some(waker) = waker {
                    waker();
                }
            }
        });
        let (sender, _) = self.thread.get_or_insert_with(|| {
            let (sender, receiver) = channel::<Job>();
            let thread = std::thread::spawn(move || receiver.into_iter().for_each(|job| job()));
            (sender, thread)
        });
        // The thread ends only when its sender drops; a panic in a job loses that job alone.
        if let Err(job) = sender.send(job) {
            self.thread = None;
            (job.0)();
        }
    }

    /// Waits for every write asked for so far.
    pub fn flush(&self) {
        if let Some((sender, _)) = &self.thread {
            let (done, wait) = channel();
            if sender
                .send(Box::new(move || {
                    let _ = done.send(());
                }))
                .is_ok()
            {
                let _ = wait.recv();
            }
        }
    }

    pub fn take_error(&self) -> Option<String> {
        self.error.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        if let Some((sender, thread)) = self.thread.take() {
            drop(sender);
            let _ = thread.join();
        }
    }
}
