use crate::i18n;
use crate::jvm::JvmSettings;
use crate::queue::{Cancel, Stop};
use crate::tasks::State;
use crate::{Instance, Progress};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub trait Games: Send + Sync {
    /// `jvm` has the values from when Play was accepted. Returns when the game closes.
    fn play(&self, item: &Instance, jvm: &JvmSettings, session: &Session) -> Result<(), Stop>;

    /// The memory of this PC. `None` if it is not known.
    fn memory_mib(&self) -> Option<u32> {
        None
    }

    /// The date of this PC, in seconds since 1970.
    fn date(&self) -> i64 {
        crate::runs::now()
    }

    /// Only the difference between two calls means something. It should not follow the date, nor
    /// count the time that the PC sleeps.
    fn awake(&self) -> Duration {
        static FIRST: OnceLock<Instant> = OnceLock::new();
        FIRST.get_or_init(Instant::now).elapsed()
    }
}

/// How much of a whole preparation is done. It follows the count of files, not the time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share {
    pub thousandths: u16,
    /// Whether the mods of a pack come last.
    pub mods: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Phase {
    Java,
    Minecraft,
    Mods,
}

impl Share {
    pub fn new(mods: bool) -> Self {
        Self {
            thousandths: 0,
            mods,
        }
    }

    pub fn phase(self) -> Phase {
        match self.thousandths {
            ..250 => Phase::Java,
            750.. if self.mods => Phase::Mods,
            _ => Phase::Minecraft,
        }
    }

    /// After `done` of `total` files of `step`. It never goes back, so a step that repeats
    /// changes nothing.
    pub fn after(self, step: &str, done: usize, total: usize) -> Self {
        let end = if self.mods { 750 } else { 1000 };
        let (from, to) = match step {
            i18n::JAVA_METADATA => (0, 20),
            i18n::MINECRAFT_LIBRARIES => (250, 400),
            i18n::ASSET_INDEX => (400, 410),
            i18n::ASSETS => (410, end),
            i18n::PACK_FILES => (750, 800),
            i18n::NEOFORGE_INSTALLER => (800, 850),
            _ if i18n::is_java(step) => (20, 250),
            _ => return self,
        };
        let done = ((to - from) * done.min(total))
            .checked_div(total)
            .unwrap_or(0);
        Self {
            thousandths: self.thousandths.max((from + done) as u16),
            ..self
        }
    }
}

/// Decides once whether a Play was canceled or launched, and holds it while paused.
#[derive(Default)]
pub(crate) struct Gate {
    cancel: Cancel,
    stage: Mutex<Stage>,
    moved: Condvar,
}

#[derive(Default)]
struct Stage {
    launched: bool,
    paused: bool,
    revoked: bool,
    slots: usize,
}

impl Gate {
    pub fn cancel(&self) -> bool {
        let stage = self.stage.lock().unwrap();
        if !stage.launched {
            self.cancel.stop();
            self.moved.notify_all();
        }
        !stage.launched
    }

    /// Cancels like `cancel`, and stops telling the client even if the game is open.
    pub fn revoke(&self) {
        self.stage.lock().unwrap().revoked = true;
        self.cancel();
    }

    pub fn revoked(&self) -> bool {
        self.stage.lock().unwrap().revoked
    }

    pub fn launch(&self) -> bool {
        let mut stage = self.stage.lock().unwrap();
        stage.launched = !self.cancel.stopped() && !stage.paused;
        stage.launched
    }

    pub fn launched(&self) -> bool {
        self.stage.lock().unwrap().launched
    }

    pub fn pause(&self) -> bool {
        let mut stage = self.stage.lock().unwrap();
        let running = !stage.launched && !stage.paused && !self.cancel.stopped();
        stage.paused |= running;
        running
    }

    pub fn resume(&self) -> bool {
        let mut stage = self.stage.lock().unwrap();
        let paused = stage.paused && !self.cancel.stopped();
        if paused {
            stage.paused = false;
            self.moved.notify_all();
        }
        paused
    }

    pub fn state(&self) -> State {
        let stage = self.stage.lock().unwrap();
        match (stage.paused, stage.slots) {
            (false, _) => State::Running,
            (true, 0) => State::Paused,
            (true, _) => State::Pausing,
        }
    }

    pub fn waits(&self) -> usize {
        self.cancel.waits()
    }

    fn paused(&self) -> bool {
        self.stage.lock().unwrap().paused
    }

    /// Waits while paused. False means canceled or `ended`.
    fn pass(&self, ended: &dyn Fn() -> bool) -> bool {
        let mut stage = self.stage.lock().unwrap();
        loop {
            if self.cancel.stopped() || ended() {
                return false;
            }
            if !stage.paused {
                return true;
            }
            let wait = Duration::from_millis(100);
            stage = self.moved.wait_timeout(stage, wait).unwrap().0;
        }
    }

    /// Refuses the slot if a pause came first.
    fn hold(self: &Arc<Self>, slot: Permit, settled: Settled) -> Option<Permit> {
        let mut stage = self.stage.lock().unwrap();
        let held = !stage.paused;
        stage.slots += usize::from(held);
        // The queue checks this gate under its own lock, so return the slot unlocked.
        drop(stage);
        let gate = self.clone();
        held.then(|| {
            Permit::new(move || {
                drop(slot);
                let mut stage = gate.stage.lock().unwrap();
                stage.slots -= 1;
                let settles = stage.paused && stage.slots == 0;
                drop(stage);
                if settles {
                    settled();
                }
            })
        })
    }
}

type Settled = Arc<dyn Fn() + Send + Sync>;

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

type Enter = Box<dyn Fn(&dyn Fn() -> bool) -> Option<Permit> + Send + Sync>;

pub struct Session {
    gate: Arc<Gate>,
    workers: usize,
    enter: Enter,
    /// Called when a pause takes effect.
    settled: Settled,
    report: Box<dyn Fn(Progress) + Send + Sync>,
    code: OnceLock<i32>,
}

impl Session {
    pub(crate) fn new(
        gate: Arc<Gate>,
        workers: usize,
        enter: Enter,
        settled: Settled,
        report: Box<dyn Fn(Progress) + Send + Sync>,
    ) -> Self {
        Self {
            gate,
            workers,
            enter,
            settled,
            report,
            code: OnceLock::new(),
        }
    }

    pub fn cancel(&self) -> &Cancel {
        &self.gate.cancel
    }

    pub fn workers(&self) -> usize {
        self.workers
    }

    /// Waits for a slot, and while paused. `None` means the Play was canceled.
    pub fn enter(&self) -> Option<Permit> {
        self.enter_unless(&|| false)
    }

    /// Like `enter`, but also gives up once `ended` returns true.
    pub fn enter_unless(&self, ended: &dyn Fn() -> bool) -> Option<Permit> {
        let gate = &self.gate;
        while gate.pass(ended) {
            let slot = (self.enter)(&|| gate.cancel.stopped() || gate.paused() || ended());
            let held = slot.and_then(|slot| gate.hold(slot, self.settled.clone()));
            if held.is_some() {
                return held;
            }
        }
        None
    }

    /// Whoever holds a slot should return it and call `enter` again.
    pub fn paused(&self) -> bool {
        self.gate.paused()
    }

    /// Call right before creating the game process, and create it only if this returns true.
    /// False means canceled or paused.
    pub fn launch(&self) -> bool {
        self.gate.launch()
    }

    pub fn report(&self, progress: Progress) {
        (self.report)(progress);
    }

    /// The code that the game process ended with.
    pub fn exited(&self, code: i32) {
        let _ = self.code.set(code);
    }

    pub(crate) fn code(&self) -> Option<i32> {
        self.code.get().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preparation_never_goes_back() {
        let steps = [
            (i18n::MINECRAFT_METADATA, 1),
            (i18n::JAVA_METADATA, 1),
            (i18n::java_label(21), 50),
            (i18n::MINECRAFT_LIBRARIES, 80),
            (i18n::ASSET_INDEX, 1),
            (i18n::ASSETS, 4000),
            (i18n::PACK_FILES, 2),
            (i18n::JAVA_METADATA, 1),
            (i18n::java_label(21), 50),
            (i18n::NEOFORGE_INSTALLER, 1),
        ];
        for (mods, count) in [(false, 6), (true, steps.len())] {
            let mut share = Share::new(mods);
            let mut phases = vec![share.phase()];
            for (step, total) in &steps[..count] {
                for done in 0..=*total {
                    let next = share.after(step, done, *total);
                    assert!(next.thousandths >= share.thousandths, "{step} {done}");
                    share = next;
                }
                phases.push(share.phase());
            }
            phases.dedup();
            let all = [Phase::Java, Phase::Minecraft, Phase::Mods];
            assert_eq!(phases, all[..2 + usize::from(mods)]);
            assert_eq!(share.thousandths, if mods { 850 } else { 1000 });
        }
        let empty = Share::new(false).after(i18n::ASSETS, 0, 0);
        assert_eq!(empty.thousandths, 410);
    }
}
