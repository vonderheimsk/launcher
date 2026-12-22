use crate::Progress;
use crate::catalog::{Query, Source};
use crate::coordinator::{AttemptId, Instances, Scope};
use crate::i18n;
use crate::play::Gate;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Poll, Waker};

pub const KEPT: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TaskId(u64);

impl TaskId {
    pub fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Work {
    Search {
        source: Source,
        query: Query,
        scope: Scope,
    },
    LoadVersions,
    CheckVersion(String),
    LoadLibrary(Instances),
    CreateInstance,
    EditInstance(i64),
    SelectInstance(i64),
    ResolveInstance(i64),
    Prepare {
        instance: i64,
        name: String,
    },
    Game {
        instance: i64,
        name: String,
    },
}

impl Work {
    pub(crate) fn library(&self) -> bool {
        matches!(
            self,
            Self::LoadLibrary(_)
                | Self::CreateInstance
                | Self::EditInstance(_)
                | Self::SelectInstance(_)
                | Self::ResolveInstance(_)
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    Queued,
    Running,
    /// Waits for the files in progress.
    Pausing,
    Paused,
    Succeeded,
    Failed(String),
    Canceled,
}

impl State {
    pub fn active(&self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Running | Self::Pausing | Self::Paused
        )
    }

    pub fn held(&self) -> bool {
        matches!(self, Self::Pausing | Self::Paused)
    }
}

#[derive(Clone)]
pub(crate) enum Control {
    None,
    Play(Arc<Gate>),
    Queue,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Task {
    pub id: TaskId,
    pub attempt: Option<AttemptId>,
    pub caller: String,
    pub work: Work,
    pub state: State,
    pub progress: Option<(&'static str, usize, usize)>,
    pub cancelable: bool,
}

impl Task {
    pub fn pausable(&self) -> bool {
        matches!(self.work, Work::Prepare { .. }) && self.state == State::Running
    }
}

/// The latest Play, kept after it ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Play {
    pub attempt: AttemptId,
    pub instance: i64,
    pub task: TaskId,
    pub progress: Progress,
}

impl Play {
    pub fn active(&self) -> bool {
        matches!(self.progress, Progress::Preparing(..) | Progress::Running)
    }
}

/// What still runs in this process, for every client.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Activity {
    pub game: bool,
    pub library: bool,
    /// Searches, version work and preparation.
    pub other: bool,
}

struct Session {
    play: Play,
    work: Work,
    gate: Arc<Gate>,
    changed: u64,
}

struct Entry {
    task: Task,
    control: Control,
    changed: u64,
}

#[derive(Default)]
struct Entries {
    last: u64,
    list: Vec<Entry>,
    ended: VecDeque<TaskId>,
    session: Option<Session>,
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

    pub(crate) fn snapshot(&self, visible: impl Fn(&Work) -> bool) -> Vec<Task> {
        let entries = self.0.lock().unwrap();
        entries
            .list
            .iter()
            .filter(|e| visible(&e.task.work))
            .map(|e| e.task.clone())
            .collect()
    }

    pub(crate) async fn changed(&self, seen: &mut u64, visible: impl Fn(&Work) -> bool) {
        std::future::poll_fn(|cx| {
            let mut entries = self.0.lock().unwrap();
            let last = entries
                .list
                .iter()
                .filter(|e| visible(&e.task.work))
                .map(|e| e.changed)
                .chain(
                    entries
                        .session
                        .iter()
                        .filter(|s| visible(&s.work))
                        .map(|s| s.changed),
                )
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

    pub(crate) fn control(&self, id: TaskId, visible: impl Fn(&Work) -> bool) -> Control {
        let entries = self.0.lock().unwrap();
        entries
            .list
            .iter()
            .find(|e| e.task.id == id && e.task.state.active() && visible(&e.task.work))
            .map_or(Control::None, |e| e.control.clone())
    }

    pub(crate) fn play(&self, play: Play, work: Work, gate: Arc<Gate>) {
        let mut entries = self.0.lock().unwrap();
        entries.changes += 1;
        entries.session = Some(Session {
            play,
            work,
            gate,
            changed: entries.changes,
        });
        wake(entries);
    }

    /// Ignored once another Play has started.
    pub(crate) fn play_progress(&self, attempt: AttemptId, progress: Progress) {
        let mut guard = self.0.lock().unwrap();
        let entries = &mut *guard;
        let Some(session) = &mut entries.session else {
            return;
        };
        if session.play.attempt == attempt && session.play.active() {
            entries.changes += 1;
            session.changed = entries.changes;
            session.play.progress = progress;
            wake(guard);
        }
    }

    pub(crate) fn last_play(&self, visible: impl Fn(&Work) -> bool) -> Option<Play> {
        let entries = self.0.lock().unwrap();
        let session = entries.session.as_ref()?;
        visible(&session.work).then(|| session.play.clone())
    }

    /// Requests of the current Play that only wait for a server.
    pub(crate) fn play_waits(&self) -> usize {
        let entries = self.0.lock().unwrap();
        entries.session.as_ref().map_or(0, |s| s.gate.waits())
    }

    pub(crate) fn activity(&self) -> Activity {
        let entries = self.0.lock().unwrap();
        let session = entries.session.as_ref().filter(|s| s.play.active());
        let game = session.filter(|s| s.gate.launched());
        let mut activity = Activity {
            game: game.is_some(),
            ..Activity::default()
        };
        for task in entries.list.iter().map(|e| &e.task) {
            if !task.state.active() || game.is_some_and(|s| s.play.task == task.id) {
                continue;
            }
            if task.work.library() {
                activity.library = true;
            } else {
                activity.other = true;
            }
        }
        activity
    }

    pub(crate) fn active(&self) -> Vec<TaskId> {
        let entries = self.0.lock().unwrap();
        let active = entries.list.iter().filter(|e| e.task.state.active());
        active.map(|e| e.task.id).collect()
    }

    /// Shows whether a preparation is running, pausing or paused now.
    pub(crate) fn settle(&self, id: TaskId, gate: &Gate) {
        self.update(id, |task| task.state = gate.state());
    }

    /// For canceled work that has not returned yet.
    pub(crate) fn cancel(&self, id: TaskId) {
        self.update(id, |task| task.state = State::Canceled);
    }

    fn update(&self, id: TaskId, change: impl FnOnce(&mut Task)) {
        let mut guard = self.0.lock().unwrap();
        let entries = &mut *guard;
        // Each task ends once.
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

fn wake(mut entries: MutexGuard<Entries>) {
    let waiting = std::mem::take(&mut entries.waiting);
    drop(entries);
    waiting.into_iter().for_each(Waker::wake);
}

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
        let prepare = Work::Prepare {
            instance: 1,
            name: "A".into(),
        };
        let setup = board.start(
            "window",
            prepare,
            None,
            State::Running,
            Control::Play(Arc::default()),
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
        assert!(matches!(board.control(setup.id(), all), Control::Play(_)));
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

        let id = running.id();
        running.finish(State::Failed("x".into()));
        let tasks = board.snapshot(all);
        assert_eq!(tasks.len(), KEPT);
        assert_eq!(tasks[0].id, id);
        assert_eq!(tasks[0].state, State::Failed("x".into()));
        assert_eq!(tasks[1].work, Work::CheckVersion("6".into()));
    }
}
