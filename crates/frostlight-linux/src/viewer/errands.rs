//! What a mirror still has to do for other programs when its window is gone.
use std::{
    sync::Mutex,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

/// Whoever takes longer has a problem of their own.
const PATIENCE: Duration = Duration::from_secs(60);

/// What the Mac sent goes where it belongs.
pub static ARRIVALS: Errands = Errands::new();
/// Other apps read what they paste.
pub static PASTES: Errands = Errands::new();

pub struct Errands(Mutex<Vec<JoinHandle<()>>>);
impl Errands {
    const fn new() -> Self {
        Self(Mutex::new(vec![]))
    }
    /// Nobody waits for it until the process ends.
    pub fn run(&self, errand: impl FnOnce() + Send + 'static) {
        let mut running = self.0.lock().unwrap();
        running.retain(|errand| !errand.is_finished());
        running.push(thread::spawn(errand));
    }
    /// Right before the process ends.
    pub fn finish(&self) {
        let end = Instant::now() + PATIENCE;
        let busy = || self.0.lock().unwrap().iter().any(|e| !e.is_finished());
        while busy() && Instant::now() < end {
            thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn nothing_is_left_undone() {
    let errands = Errands::new();
    let done = std::sync::Arc::new(Mutex::new(0));
    for wait in [30, 0, 60] {
        let done = done.clone();
        errands.run(move || {
            thread::sleep(Duration::from_millis(wait));
            *done.lock().unwrap() += 1;
        });
    }
    errands.finish();
    assert_eq!(*done.lock().unwrap(), 3);
    errands.run(|| {});
    assert_eq!(errands.0.lock().unwrap().len(), 1);
}
