use crate::queue::Stop;
use crate::{Instance, Progress};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};

pub trait Games: Send + Sync {
    /// Returns when the game closes.
    fn play(&self, item: &Instance, session: &Session) -> Result<(), Stop>;
}

/// Decides once whether a Play was canceled or launched.
#[derive(Default)]
pub(crate) struct Gate {
    canceled: AtomicBool,
    launched: Mutex<bool>,
}

impl Gate {
    pub fn cancel(&self) -> bool {
        let launched = self.launched.lock().unwrap();
        if !*launched {
            self.canceled.store(true, Ordering::Relaxed);
        }
        !*launched
    }

    pub fn launch(&self) -> bool {
        let mut launched = self.launched.lock().unwrap();
        *launched = !self.canceled.load(Ordering::Relaxed);
        *launched
    }
}

/// One slot of the shared limit, returned on drop.
pub struct Permit(Option<Box<dyn FnOnce() + Send>>);

impl Permit {
    pub fn new(release: impl FnOnce() + Send + 'static) -> Self {
        Self(Some(Box::new(release)))
    }
}

impl Drop for Permit {
    fn drop(&mut self) {
        if let Some(release) = self.0.take() {
            release();
        }
    }
}

type Enter = Box<dyn Fn(&AtomicBool) -> Option<Permit> + Send + Sync>;

pub struct Session {
    gate: Arc<Gate>,
    workers: usize,
    enter: Enter,
    report: Box<dyn Fn(Progress) + Send + Sync>,
}

impl Session {
    pub(crate) fn new(
        gate: Arc<Gate>,
        workers: usize,
        enter: Enter,
        report: Box<dyn Fn(Progress) + Send + Sync>,
    ) -> Self {
        Self {
            gate,
            workers,
            enter,
            report,
        }
    }

    pub fn canceled(&self) -> &AtomicBool {
        &self.gate.canceled
    }

    pub fn workers(&self) -> usize {
        self.workers
    }

    /// Waits for a slot. `None` means the Play was canceled.
    pub fn enter(&self) -> Option<Permit> {
        (self.enter)(&self.gate.canceled)
    }

    /// Call right before creating the game process, and create it only if this returns true.
    pub fn launch(&self) -> bool {
        self.gate.launch()
    }

    pub fn report(&self, progress: Progress) {
        (self.report)(progress);
    }
}
