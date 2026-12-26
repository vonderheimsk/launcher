use crate::Progress;
use crate::accounts::AccountChange;
use crate::catalog::{Query, Source};
use crate::coordinator::{AttemptId, ClientId, Instances, Scope};
use crate::i18n;
use crate::play::{Gate, Share};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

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
    LoadJava,
    LoadLibrary(Instances),
    CreateInstance,
    EditInstance(i64),
    SelectInstance(i64),
    ResolveInstance(i64),
    /// The name stays readable after it is gone.
    DeleteInstance {
        instance: i64,
        name: String,
    },
    /// Counts what a deletion takes.
    CheckContents(i64),
    OpenFolder(i64),
    OpenLibraryFolder,
    KeepLayout,
    ChangeAccount(AccountChange),
    EditSettings,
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
                | Self::DeleteInstance { .. }
                | Self::CheckContents(_)
                | Self::OpenFolder(_)
                | Self::OpenLibraryFolder
                | Self::KeepLayout
                | Self::ChangeAccount(_)
                | Self::EditSettings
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
    pub client: ClientId,
    pub caller: String,
    pub work: Work,
    pub state: State,
    pub progress: Option<(&'static str, usize, usize)>,
    /// Of a whole preparation.
    pub share: Option<Share>,
    pub cancelable: bool,
    /// The date, in seconds since 1970.
    pub ended: Option<i64>,
}

impl Task {
    pub fn pausable(&self) -> bool {
        matches!(self.work, Work::Prepare { .. }) && self.state == State::Running
    }
}

/// The latest Play of an instance, kept after it ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Play {
    pub attempt: AttemptId,
    pub instance: i64,
    pub task: TaskId,
    pub progress: Progress,
    /// Why the end of the game could not be recorded.
    pub unrecorded: Option<String>,
    /// The date, in seconds since 1970.
    pub ended: Option<i64>,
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
    client: ClientId,
    play: Play,
    work: Work,
    gate: Arc<Gate>,
    /// When the game opened, by the clock of the runs.
    opened: Option<Duration>,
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
    /// One per instance, in the order they started.
    sessions: Vec<Session>,
    changes: u64,
    waiting: Vec<Waker>,
}

#[derive(Clone, Default)]
pub(crate) struct Board(Arc<Mutex<Entries>>);

impl Board {
    pub(crate) fn start(
        &self,
        client: ClientId,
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
                client,
                caller: caller.into(),
                work,
                state,
                progress: None,
                share: None,
                ended: None,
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

    /// `other` is the last change outside the tasks that this reader may know about.
    pub(crate) fn poll_changed(
        &self,
        cx: &Context,
        seen: &mut u64,
        other: u64,
        visible: impl Fn(&Work) -> bool,
    ) -> Poll<()> {
        let mut entries = self.0.lock().unwrap();
        let tasks = entries.list.iter().filter(|e| visible(&e.task.work));
        let session = entries.sessions.iter().filter(|s| visible(&s.work));
        let last = tasks
            .map(|e| e.changed)
            .chain(session.map(|s| s.changed))
            .fold(other, u64::max);
        if last > *seen {
            *seen = last;
            return Poll::Ready(());
        }
        if !entries.waiting.iter().any(|w| w.will_wake(cx.waker())) {
            entries.waiting.push(cx.waker().clone());
        }
        Poll::Pending
    }

    pub(crate) fn control(&self, id: TaskId, visible: impl Fn(&Work) -> bool) -> Control {
        let entries = self.0.lock().unwrap();
        entries
            .list
            .iter()
            .find(|e| e.task.id == id && e.task.state.active() && visible(&e.task.work))
            .map_or(Control::None, |e| e.control.clone())
    }

    pub(crate) fn play(&self, client: ClientId, play: Play, work: Work, gate: Arc<Gate>) {
        let mut entries = self.0.lock().unwrap();
        entries.changes += 1;
        let changed = entries.changes;
        let instance = play.instance;
        entries.sessions.retain(|s| s.play.instance != instance);
        entries.sessions.push(Session {
            client,
            play,
            work,
            gate,
            opened: None,
            changed,
        });
        wake(entries);
    }

    pub(crate) fn play_opened(&self, attempt: AttemptId, now: Duration) {
        let mut entries = self.0.lock().unwrap();
        let mut sessions = entries.sessions.iter_mut();
        if let Some(session) = sessions.find(|s| s.play.attempt == attempt) {
            session.opened.get_or_insert(now);
        }
    }

    /// When the open game of this instance opened.
    pub(crate) fn opened(
        &self,
        instance: i64,
        visible: impl Fn(&Work) -> bool,
    ) -> Option<Duration> {
        let entries = self.0.lock().unwrap();
        let mut sessions = entries.sessions.iter();
        let open =
            |s: &&Session| s.play.instance == instance && s.play.progress == Progress::Running;
        sessions.find(open).filter(|s| visible(&s.work))?.opened
    }

    /// Shows waiting tasks in the order in which they will run.
    pub(crate) fn arrange(&self, order: Vec<TaskId>) {
        let mut guard = self.0.lock().unwrap();
        let entries = &mut *guard;
        let old = std::mem::take(&mut entries.list);
        let (mut waiting, mut list): (Vec<_>, Vec<_>) = old
            .into_iter()
            .enumerate()
            .partition(|(_, entry)| order.contains(&entry.task.id));
        let places: Vec<_> = waiting.iter().map(|(at, _)| *at).collect();
        waiting.sort_by_key(|(_, entry)| order.iter().position(|id| *id == entry.task.id));
        for (place, (at, mut entry)) in places.into_iter().zip(waiting) {
            if place != at {
                entries.changes += 1;
                entry.changed = entries.changes;
            }
            list.push((place, entry));
        }
        list.sort_by_key(|(place, _)| *place);
        entries.list = list.into_iter().map(|(_, entry)| entry).collect();
        wake(guard);
    }

    /// Shown with the last progress, which comes right after.
    pub(crate) fn play_unrecorded(&self, attempt: AttemptId, reason: String) {
        let mut entries = self.0.lock().unwrap();
        let mut sessions = entries.sessions.iter_mut();
        if let Some(session) = sessions.find(|s| s.play.attempt == attempt) {
            session.play.unrecorded = Some(reason);
        }
    }

    /// Ignored once another Play of the instance has started.
    pub(crate) fn play_progress(&self, attempt: AttemptId, progress: Progress) {
        let mut guard = self.0.lock().unwrap();
        let entries = &mut *guard;
        let mut sessions = entries.sessions.iter_mut();
        let session = sessions.find(|s| s.play.attempt == attempt && s.play.active());
        if let Some(session) = session {
            entries.changes += 1;
            session.changed = entries.changes;
            session.play.progress = progress;
            session.play.ended = (!session.play.active()).then(crate::runs::now);
            wake(guard);
        }
    }

    pub(crate) fn plays(&self, visible: impl Fn(&Work) -> bool) -> Vec<Play> {
        let entries = self.0.lock().unwrap();
        let sessions = entries.sessions.iter().filter(|s| visible(&s.work));
        sessions.map(|s| s.play.clone()).collect()
    }

    /// Requests of every Play that only wait for a server.
    pub(crate) fn play_waits(&self) -> usize {
        let entries = self.0.lock().unwrap();
        entries.sessions.iter().map(|s| s.gate.waits()).sum()
    }

    pub(crate) fn activity(&self) -> Activity {
        let entries = self.0.lock().unwrap();
        let sessions = entries.sessions.iter();
        let games: Vec<_> = sessions
            .filter(|s| s.play.active() && s.gate.launched())
            .map(|s| s.play.task)
            .collect();
        let mut activity = Activity {
            game: !games.is_empty(),
            ..Activity::default()
        };
        for task in entries.list.iter().map(|e| &e.task) {
            if !task.state.active() || games.contains(&task.id) {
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

    /// Stops the active work of a client that `covers` no longer includes. Returns what is
    /// still in a queue. A preparation ends when its thread returns.
    pub(crate) fn revoke(&self, client: ClientId, covers: impl Fn(&Work) -> bool) -> Vec<TaskId> {
        let entries = self.0.lock().unwrap();
        for session in &entries.sessions {
            if session.client == client && session.play.active() && !covers(&session.work) {
                session.gate.revoke();
            }
        }
        let queued = |e: &&Entry| {
            e.task.client == client
                && e.task.state.active()
                && !matches!(e.control, Control::Play(_))
                && !covers(&e.task.work)
        };
        let stopped: Vec<_> = entries
            .list
            .iter()
            .filter(queued)
            .map(|e| e.task.id)
            .collect();
        drop(entries);
        stopped.iter().for_each(|&id| self.cancel(id));
        stopped
    }

    /// Counts a change outside the tasks and wakes the readers.
    pub(crate) fn touch(&self) -> u64 {
        let mut entries = self.0.lock().unwrap();
        entries.changes += 1;
        let changes = entries.changes;
        wake(entries);
        changes
    }

    /// For canceled work that has not returned yet.
    pub(crate) fn cancel(&self, id: TaskId) {
        self.update(id, |task| task.state = State::Canceled);
    }

    /// False means the task had already ended.
    fn update(&self, id: TaskId, change: impl FnOnce(&mut Task)) -> bool {
        let mut guard = self.0.lock().unwrap();
        let entries = &mut *guard;
        // Each task ends once.
        let Some(entry) = entries
            .list
            .iter_mut()
            .find(|e| e.task.id == id && e.task.state.active())
        else {
            return false;
        };
        change(&mut entry.task);
        entries.changes += 1;
        entry.changed = entries.changes;
        if !entry.task.state.active() {
            entry.task.cancelable = false;
            entry.task.ended = Some(crate::runs::now());
            entry.control = Control::None;
            entries.ended.push_back(id);
            if entries.ended.len() > KEPT
                && let Some(oldest) = entries.ended.pop_front()
            {
                entries.list.retain(|e| e.task.id != oldest);
            }
        }
        wake(guard);
        true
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

    pub(crate) fn share(&self, share: Share) {
        self.board.update(self.id, |task| task.share = Some(share));
    }

    /// False means it had already ended, so its result must not be delivered.
    pub fn finish(self, state: State) -> bool {
        self.board.update(self.id, |task| task.state = state)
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

    const CLIENT: ClientId = ClientId(1);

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
            CLIENT,
            "window",
            prepare,
            None,
            State::Running,
            Control::Play(Arc::default()),
        );
        let load = board.start(
            CLIENT,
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
            CLIENT,
            "window",
            Work::LoadVersions,
            None,
            State::Queued,
            Control::None,
        );
        for n in 0..KEPT + 5 {
            board
                .start(
                    CLIENT,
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
