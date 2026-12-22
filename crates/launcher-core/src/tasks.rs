//! The list of authorized work shown on every screen.
//!
//! Each read is a fresh snapshot, so a reader that missed updates loses nothing.
use crate::catalog::{Query, Source};
use crate::coordinator::{AttemptId, Scope};
use crate::i18n;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, atomic::AtomicBool};
use std::task::{Poll, Waker};

/// Finished tasks kept for the session. Active tasks are never dropped.
pub const KEPT: usize = 20;

/// Distinct from [`AttemptId`], so one cannot stand in for the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskId(u64);

impl TaskId {
    pub fn get(self) -> u64 {
        self.0
    }
}

/// What a task does, with enough input to repeat it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Work {
    /// One source of a `catalog.search`.
    Search {
        source: Source,
        query: Query,
        scope: Scope,
    },
    LoadVersions,
    CheckVersion(String),
    Prepare {
        instance: i64,
        name: String,
    },
    /// A game session that ended with an error.
    Game {
        instance: i64,
        name: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Accepted, and waiting for a slot or for other work.
    Queued,
    Running,
    Succeeded,
    Failed(String),
    Canceled,
}

impl State {
    pub fn active(&self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

/// Who stops a task when asked.
#[derive(Clone)]
pub(crate) enum Control {
    None,
    /// The host's producer watches this flag.
    Flag(Arc<AtomicBool>),
    Queue,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: TaskId,
    /// The attempt this task belongs to, for work with several parts.
    pub attempt: Option<AttemptId>,
    pub caller: String,
    pub work: Work,
    pub state: State,
    /// Step name, finished items and total items.
    pub progress: Option<(&'static str, usize, usize)>,
    pub cancelable: bool,
}

struct Entry {
    task: Task,
    control: Control,
    /// The board change that last touched this task.
    changed: u64,
}

#[derive(Default)]
struct Entries {
    last: u64,
    list: Vec<Entry>,
    /// Finished IDs in the order they ended.
    ended: VecDeque<TaskId>,
    changes: u64,
    waiting: Vec<Waker>,
}

#[derive(Clone, Default)]
pub(crate) struct Board(Arc<Mutex<Entries>>);

impl Board {
    pub(crate) fn start(
        &self,
        caller: &str,
        work: Work,
        attempt: Option<AttemptId>,
        state: State,
        control: Control,
    ) -> Tracked {
        let mut entries = self.0.lock().unwrap();
        entries.last += 1;
        let id = TaskId(entries.last);
        entries.changes += 1;
        let changed = entries.changes;
        entries.list.push(Entry {
            task: Task {
                id,
                attempt,
                caller: caller.into(),
                work,
                state,
                progress: None,
                cancelable: !matches!(control, Control::None),
            },
            control,
            changed,
        });
        wake(entries);
        Tracked {
            board: self.clone(),
            id,
        }
    }

    /// Oldest first.
    pub(crate) fn snapshot(&self, visible: impl Fn(&Work) -> bool) -> Vec<Task> {
        let entries = self.0.lock().unwrap();
        entries
            .list
            .iter()
            .filter(|e| visible(&e.task.work))
            .map(|e| e.task.clone())
            .collect()
    }

    /// Resolves once visible work changed after `seen`, which it advances.
    /// Several changes between two waits count as one.
    pub(crate) async fn changed(&self, seen: &mut u64, visible: impl Fn(&Work) -> bool) {
        std::future::poll_fn(|cx| {
            let mut entries = self.0.lock().unwrap();
            let last = entries
                .list
                .iter()
                .filter(|e| visible(&e.task.work))
                .map(|e| e.changed)
                .max()
                .unwrap_or(0);
            if last > *seen {
                *seen = last;
                return Poll::Ready(());
            }
            if !entries.waiting.iter().any(|w| w.will_wake(cx.waker())) {
                entries.waiting.push(cx.waker().clone());
            }
            Poll::Pending
        })
        .await
    }

    /// How to stop an active task that the caller may see.
    pub(crate) fn control(&self, id: TaskId, visible: impl Fn(&Work) -> bool) -> Control {
        let entries = self.0.lock().unwrap();
        entries
            .list
            .iter()
            .find(|e| e.task.id == id && e.task.state.active() && visible(&e.task.work))
            .map_or(Control::None, |e| e.control.clone())
    }

    fn update(&self, id: TaskId, change: impl FnOnce(&mut Task)) {
        let mut guard = self.0.lock().unwrap();
        let entries = &mut *guard;
        // Only an active task changes, so each one ends once.
        let Some(entry) = entries
            .list
            .iter_mut()
            .find(|e| e.task.id == id && e.task.state.active())
        else {
            return;
        };
        change(&mut entry.task);
        entries.changes += 1;
        entry.changed = entries.changes;
        if !entry.task.state.active() {
            entry.task.cancelable = false;
            entry.control = Control::None;
            entries.ended.push_back(id);
            if entries.ended.len() > KEPT
                && let Some(oldest) = entries.ended.pop_front()
            {
                entries.list.retain(|e| e.task.id != oldest);
            }
        }
        wake(guard);
    }
}

/// Wakes readers after releasing the lock they need.
fn wake(mut entries: MutexGuard<Entries>) {
    let waiting = std::mem::take(&mut entries.waiting);
    drop(entries);
    waiting.into_iter().for_each(Waker::wake);
}

/// The producer's side of a task. Dropping it unfinished records an interruption.
pub struct Tracked {
    board: Board,
    id: TaskId,
}

impl Tracked {
    pub fn id(&self) -> TaskId {
        self.id
    }

    pub(crate) fn running(&self) {
        self.board
            .update(self.id, |task| task.state = State::Running);
    }

    pub fn progress(&self, step: &'static str, done: usize, total: usize) {
        self.board
            .update(self.id, |task| task.progress = Some((step, done, total)));
    }

    pub fn finish(self, state: State) {
        self.board.update(self.id, |task| task.state = state);
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        // No effect after `finish`.
        self.board.update(self.id, |task| {
            task.state = State::Failed(i18n::TASK_INTERRUPTED.into())
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(_: &Work) -> bool {
        true
    }

    #[test]
    fn a_late_reader_sees_every_outcome_once() {
        let board = Board::default();
        let flag = Arc::new(AtomicBool::new(false));
        let prepare = Work::Prepare {
            instance: 1,
            name: "A".into(),
        };
        let setup = board.start(
            "window",
            prepare,
            None,
            State::Running,
            Control::Flag(flag.clone()),
        );
        let load = board.start(
            "window",
            Work::LoadVersions,
            None,
            State::Queued,
            Control::None,
        );
        for n in 0..1000 {
            setup.progress("Assets", n, 1000);
        }
        let hidden = board.control(setup.id(), |_| false);
        assert!(matches!(hidden, Control::None));
        assert!(matches!(board.control(load.id(), all), Control::None));
        assert!(matches!(board.control(setup.id(), all), Control::Flag(_)));
        setup.finish(State::Canceled);
        drop(load);

        let tasks = board.snapshot(all);
        assert_eq!(tasks.len(), 2);
        assert_eq!(tasks[0].state, State::Canceled);
        assert_eq!(tasks[0].progress, Some(("Assets", 999, 1000)));
        assert!(!tasks[0].cancelable);
        assert_eq!(tasks[1].state, State::Failed(i18n::TASK_INTERRUPTED.into()));
    }

    #[test]
    fn only_finished_tasks_are_dropped() {
        let board = Board::default();
        let running = board.start(
            "window",
            Work::LoadVersions,
            None,
            State::Queued,
            Control::None,
        );
        for n in 0..KEPT + 5 {
            board
                .start(
                    "window",
                    Work::CheckVersion(n.to_string()),
                    None,
                    State::Running,
                    Control::None,
                )
                .finish(State::Succeeded);
        }
        let tasks = board.snapshot(all);
        assert_eq!(tasks.len(), KEPT + 1);
        assert_eq!(tasks[0].id, running.id());
        assert_eq!(tasks[1].work, Work::CheckVersion("5".into()));

        // It started first but ended last, so its outcome stays.
        let id = running.id();
        running.finish(State::Failed("x".into()));
        let tasks = board.snapshot(all);
        assert_eq!(tasks.len(), KEPT);
        assert_eq!(tasks[0].id, id);
        assert_eq!(tasks[0].state, State::Failed("x".into()));
        assert_eq!(tasks[1].work, Work::CheckVersion("6".into()));
    }
}
