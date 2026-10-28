//! Runs the simulator on its own thread, like Digital Logic Sim does.
//!
//! The UI and the simulation thread share the simulator behind a mutex. The
//! thread steps in short batches and releases the lock in between, so the UI
//! can apply edits and read pin states every frame. Instead of spinning, it
//! keeps a step "debt" from elapsed time and sleeps between batches.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use dtl_core::Simulator;

/// Longest the thread holds the lock in one batch.
const MAX_BATCH: Duration = Duration::from_millis(4);

/// State shared by the UI and the simulation thread.
pub struct Shared {
    /// The simulation.
    pub sim: Simulator,
    /// Paused by the player.
    pub paused: bool,
    /// Run a single step while paused.
    pub step_once: bool,
    /// Requested steps per second.
    pub target_sps: u32,
    /// Measured steps per second.
    pub measured_sps: f64,
}

/// Owner of the simulation thread.
pub struct SimRunner {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl SimRunner {
    /// Starts a thread running `sim`.
    pub fn start(sim: Simulator, target_sps: u32, paused: bool) -> SimRunner {
        let shared = Arc::new(Mutex::new(Shared {
            sim,
            paused,
            step_once: false,
            target_sps,
            measured_sps: 0.0,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let shared = Arc::clone(&shared);
            let stop = Arc::clone(&stop);
            std::thread::Builder::new()
                .name("dtl-sim".into())
                .spawn(move || run(&shared, &stop))
                .ok()
        };
        SimRunner { shared, stop, handle }
    }

    /// Locks the shared state. A poisoned lock (a panic on the other thread)
    /// is recovered rather than propagated.
    pub fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Drop for SimRunner {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(shared: &Mutex<Shared>, stop: &AtomicBool) {
    let mut last = Instant::now();
    let mut debt = 0.0f64;
    let mut window_start = Instant::now();
    let mut window_steps = 0u64;
    while !stop.load(Ordering::Relaxed) {
        {
            let mut s = shared.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            if s.paused {
                if s.step_once {
                    s.sim.step();
                    s.step_once = false;
                }
                s.measured_sps = 0.0;
                debt = 0.0;
                last = now;
            } else {
                let target = f64::from(s.target_sps.max(1));
                debt = (debt + (now - last).as_secs_f64() * target).min(target * 0.1);
                last = now;
                let start = Instant::now();
                while debt >= 1.0 {
                    s.sim.step();
                    debt -= 1.0;
                    window_steps += 1;
                    if start.elapsed() >= MAX_BATCH {
                        // Running behind: forget most of the backlog.
                        debt = debt.min(target * 0.01);
                        break;
                    }
                }
                let elapsed = window_start.elapsed().as_secs_f64();
                if elapsed >= 0.5 {
                    s.measured_sps = window_steps as f64 / elapsed;
                    window_steps = 0;
                    window_start = Instant::now();
                }
            }
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}
