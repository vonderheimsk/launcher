use crate::coordinator::Refusal;
use crate::i18n;
use crate::java::Mismatch;
use crate::library::Lost;
use crate::play::Permit;
use crate::tasks::{TaskId, Tracked, Work};
use std::sync::{
    Arc, Condvar, Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

pub type Spawn = Box<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub running: usize,
    pub waiting: usize,
    pub passes: usize,
    /// The part of `running` that Play may use.
    pub play: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    Automatic,
    Explicit,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Failed(String),
    /// The target changed after the caller read it.
    Stale,
    Canceled,
    /// The Java of the instance needs to be accepted first.
    Java(Mismatch),
    /// The library did not open. The text tells more.
    Library(Lost, String),
}

impl Stop {
    pub fn message(self) -> String {
        match self {
            Self::Failed(reason) | Self::Library(_, reason) => reason,
            Self::Stale => i18n::STALE_INSTANCE.into(),
            Self::Canceled => i18n::TASK_CANCELED.into(),
            Self::Java(mismatch) => mismatch.message(),
        }
    }
}

impl From<String> for Stop {
    fn from(reason: String) -> Self {
        Self::Failed(reason)
    }
}

/// Stops one piece of work, and tells when it only waits for a server.
#[derive(Default)]
pub struct Cancel {
    stopped: AtomicBool,
    waiting: AtomicUsize,
}

impl Cancel {
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
    }

    pub fn stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    /// Closing does not wait for `run`, so it must not write anything.
    pub fn waiting<T>(&self, run: impl FnOnce() -> T) -> T {
        self.waiting.fetch_add(1, Ordering::SeqCst);
        let result = run();
        self.waiting.fetch_sub(1, Ordering::SeqCst);
        result
    }

    pub(crate) fn waits(&self) -> usize {
        self.waiting.load(Ordering::SeqCst)
    }
}

pub(crate) type Run<T> = Box<dyn FnOnce(&Cancel) -> Result<T, Stop> + Send>;
type Notify<T> = Box<dyn FnOnce(Tracked, Result<T, Stop>) + Send>;

pub(crate) struct Subscriber<T> {
    pub task: Tracked,
    pub notify: Notify<T>,
}

pub(crate) struct Request<T> {
    pub key: Option<Work>,
    pub support: bool,
    pub priority: Priority,
    pub after: Vec<usize>,
    pub run: Run<T>,
    pub subscribe: Box<dyn FnOnce() -> Subscriber<T>>,
}

struct Job<T> {
    id: u64,
    /// Its place among the jobs and the Play workers. The list stays in this order.
    turn: u64,
    key: Option<Work>,
    priority: Priority,
    passed: usize,
    after: Vec<u64>,
    run: Option<Run<T>>,
    cancel: Arc<Cancel>,
    subscribers: Vec<Subscriber<T>>,
}

impl<T> Job<T> {
    fn ready(&self) -> bool {
        self.run.is_some() && self.after.is_empty()
    }
}

struct Jobs<T> {
    last: u64,
    /// Includes canceled jobs that have not returned yet.
    running: usize,
    reserved: usize,
    list: Vec<Job<T>>,
    /// Started and not returned, canceled or not.
    started: Vec<(u64, Arc<Cancel>)>,
    /// Play workers waiting for a slot, in arrival order.
    waiting: Vec<u64>,
    entered: Vec<u64>,
    /// Slots held by Play. Also counted in `running`.
    playing: usize,
}

enum Turn<T> {
    Job(Start<T>),
    Play,
}

struct Inner<T> {
    spawn: Spawn,
    limits: Limits,
    jobs: Mutex<Jobs<T>>,
    entered: Condvar,
}

pub(crate) struct Queue<T>(Arc<Inner<T>>);

impl<T> Clone for Queue<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

struct Start<T> {
    id: u64,
    run: Run<T>,
    cancel: Arc<Cancel>,
}

pub(crate) struct Room<T> {
    queue: Queue<T>,
    count: usize,
}

impl<T> Drop for Room<T> {
    fn drop(&mut self) {
        // `submit` empties the room under the lock.
        if self.count > 0 {
            self.queue.0.jobs.lock().unwrap().reserved -= self.count;
        }
    }
}

impl<T: Clone + Send + 'static> Queue<T> {
    pub fn new(limits: Limits, spawn: Spawn) -> Self {
        Self(Arc::new(Inner {
            spawn,
            limits: limits.usable(),
            jobs: Mutex::new(Jobs {
                last: 0,
                running: 0,
                reserved: 0,
                list: vec![],
                started: vec![],
                waiting: vec![],
                entered: vec![],
                playing: 0,
            }),
            entered: Condvar::new(),
        }))
    }

    #[cfg(test)]
    pub fn usage(&self) -> (usize, usize) {
        let jobs = self.0.jobs.lock().unwrap();
        (jobs.running, jobs.playing)
    }

    pub fn play_limit(&self) -> usize {
        self.0.limits.play
    }

    /// Whether anything started may still write. `waits` counts the Play slots held by requests.
    pub fn busy(&self, waits: usize) -> bool {
        let jobs = self.0.jobs.lock().unwrap();
        jobs.playing > waits || jobs.started.iter().any(|(_, cancel)| cancel.waits() == 0)
    }

    /// Waits for a slot in arrival order, until `stop` returns true.
    pub fn enter(&self, stop: &dyn Fn() -> bool) -> Option<Permit> {
        let mut jobs = self.0.jobs.lock().unwrap();
        jobs.last += 1;
        let id = jobs.last;
        jobs.waiting.push(id);
        loop {
            self.dispatch(jobs);
            jobs = self.0.jobs.lock().unwrap();
            let stopped = stop();
            if let Some(i) = jobs.entered.iter().position(|&e| e == id) {
                jobs.entered.remove(i);
                drop(jobs);
                let queue = self.clone();
                let permit = Permit::new(move || queue.leave());
                return (!stopped).then_some(permit);
            }
            if stopped {
                jobs.waiting.retain(|&w| w != id);
                return None;
            }
            let wait = Duration::from_millis(100);
            jobs = self.0.entered.wait_timeout(jobs, wait).unwrap().0;
        }
    }

    fn leave(&self) {
        let mut jobs = self.0.jobs.lock().unwrap();
        jobs.running -= 1;
        jobs.playing -= 1;
        self.dispatch(jobs);
    }

    pub fn reserve(&self, count: usize) -> Result<Room<T>, Refusal> {
        let mut jobs = self.0.jobs.lock().unwrap();
        self.0.limits.admit(&jobs, count, count)?;
        jobs.reserved += count;
        Ok(Room {
            queue: self.clone(),
            count,
        })
    }

    /// Call `start` afterwards, without locks: a job may run right there.
    pub fn submit(
        &self,
        batch: Vec<Request<T>>,
        mut room: Option<Room<T>>,
    ) -> Result<Vec<Option<TaskId>>, Refusal> {
        if cyclic(&batch) {
            return Err(Refusal::Cyclic);
        }
        let mut jobs = self.0.jobs.lock().unwrap();
        if let Some(room) = &mut room {
            jobs.reserved -= std::mem::take(&mut room.count);
        }
        let known: Vec<_> = batch.iter().map(|r| jobs.find(&r.key)).collect();
        let new = known.iter().filter(|k| k.is_none()).count();
        let ready = batch
            .iter()
            .zip(&known)
            .filter(|(r, known)| known.is_none() && r.after.is_empty())
            .count();
        self.0.limits.admit(&jobs, new, ready)?;

        let first = jobs.last;
        let mut last = first;
        let ids: Vec<u64> = known
            .iter()
            .map(|known| {
                known.unwrap_or_else(|| {
                    last += 1;
                    last
                })
            })
            .collect();
        jobs.last = last;
        let mut tasks = vec![];
        for (i, request) in batch.into_iter().enumerate() {
            let joined = known[i].is_some();
            let subscriber = (!joined || !request.support).then(request.subscribe);
            tasks.push(subscriber.as_ref().map(|s| s.task.id()));
            if joined {
                let job = jobs.get(ids[i]).unwrap();
                if job.run.is_none()
                    && let Some(subscriber) = &subscriber
                {
                    subscriber.task.running();
                }
                job.subscribers.extend(subscriber);
                jobs.raise(ids[i], request.priority);
            } else {
                let mut after: Vec<_> = request.after.iter().map(|&n| ids[n]).collect();
                after.sort_unstable();
                after.dedup();
                jobs.list.push(Job {
                    id: ids[i],
                    turn: ids[i],
                    key: request.key,
                    priority: request.priority,
                    passed: 0,
                    after,
                    run: Some(request.run),
                    cancel: Arc::default(),
                    subscribers: subscriber.into_iter().collect(),
                });
            }
        }
        for id in first + 1..=last {
            let Some(job) = jobs.get(id) else { continue };
            let priority = job.priority;
            jobs.raise(id, priority);
        }
        Ok(tasks)
    }

    pub fn start(&self) {
        self.dispatch(self.0.jobs.lock().unwrap());
    }

    pub fn cancel(&self, task: TaskId) -> bool {
        let mut jobs = self.0.jobs.lock().unwrap();
        let found = jobs.list.iter_mut().find_map(|job| {
            let i = job.subscribers.iter().position(|s| s.task.id() == task)?;
            Some((job.id, job.subscribers.remove(i)))
        });
        let Some((id, subscriber)) = found else {
            return false;
        };
        jobs.release(id);
        self.dispatch(jobs);
        (subscriber.notify)(subscriber.task, Err(Stop::Canceled));
        true
    }

    /// The waiting tasks of `seen` that `move_up` accepts.
    pub fn movable(&self, seen: &[TaskId]) -> Vec<TaskId> {
        let jobs = self.0.jobs.lock().unwrap();
        let movable = seen
            .iter()
            .filter(|&&task| jobs.ahead(task, seen).is_some());
        movable.copied().collect()
    }

    /// Puts a waiting task, and what it still needs, before the previous one of `seen`. `placed`
    /// gets every waiting task in its new order, under the lock.
    pub fn move_up(&self, task: TaskId, seen: &[TaskId], placed: impl FnOnce(Vec<TaskId>)) -> bool {
        let mut jobs = self.0.jobs.lock().unwrap();
        let Some((at, passed)) = jobs.ahead(task, seen) else {
            return false;
        };
        let id = jobs.list[at].id;
        let priority = jobs.list[passed].priority;
        let needs = jobs.needs(id);
        let turns: Vec<_> = jobs.list[passed..=at].iter().map(|job| job.turn).collect();
        let part: Vec<_> = jobs.list.drain(passed..=at).collect();
        let (first, mut rest): (Vec<_>, Vec<_>) =
            part.into_iter().partition(|job| needs.contains(&job.id));
        for job in &mut rest {
            job.passed += usize::from(job.priority == Priority::Automatic && job.ready());
        }
        let moved = first.into_iter().chain(rest).zip(turns);
        let moved: Vec<_> = moved.map(|(job, turn)| Job { turn, ..job }).collect();
        jobs.list.splice(passed..passed, moved);
        jobs.raise(id, priority);
        let waiting = jobs.list.iter().filter(|job| job.run.is_some());
        let tasks = waiting.flat_map(|job| job.subscribers.iter().map(|s| s.task.id()));
        placed(tasks.collect());
        true
    }

    fn finish(&self, id: u64, result: Result<T, Stop>) {
        let mut jobs = self.0.jobs.lock().unwrap();
        let mut ended = vec![];
        if let Some(job) = jobs.take(id) {
            ended.extend(job.subscribers);
            match &result {
                Ok(_) => jobs
                    .list
                    .iter_mut()
                    .for_each(|job| job.after.retain(|&needed| needed != id)),
                Err(_) => jobs.fail_dependents(id, &mut ended),
            }
        }
        drop(jobs);
        // Notify first, so the list never exceeds the slot limit.
        for subscriber in ended {
            (subscriber.notify)(subscriber.task, result.clone());
        }
        let mut jobs = self.0.jobs.lock().unwrap();
        jobs.running -= 1;
        jobs.started.retain(|(started, _)| *started != id);
        self.dispatch(jobs);
    }

    fn dispatch(&self, mut jobs: MutexGuard<Jobs<T>>) {
        let mut starts = vec![];
        while jobs.running < self.0.limits.running
            && let Some(turn) = jobs.next(self.0.limits)
        {
            jobs.running += 1;
            match turn {
                Turn::Job(start) => starts.push(start),
                Turn::Play => self.0.entered.notify_all(),
            }
        }
        drop(jobs);
        for Start { id, run, cancel } in starts {
            let slot = Slot {
                queue: Some(self.clone()),
                id,
            };
            (self.0.spawn)(Box::new(move || {
                // Canceled between its turn and its thread.
                let result = match cancel.stopped() {
                    true => Err(Stop::Canceled),
                    false => run(&cancel),
                };
                slot.finish(result);
            }));
        }
    }
}

impl Limits {
    /// Play always gets a slot, and leaves one free when there are two or more.
    fn usable(self) -> Self {
        let running = self.running.max(1);
        let play = self.play.clamp(1, (running - 1).max(1));
        Self {
            running,
            play,
            ..self
        }
    }

    fn admit<T>(&self, jobs: &Jobs<T>, new: usize, ready: usize) -> Result<(), Refusal> {
        let queued = jobs.list.iter().filter(|j| j.run.is_some()).count();
        let free = self.running.saturating_sub(jobs.running);
        let unstarted = jobs.list.iter().filter(|j| j.ready()).count();
        let starting = free.min(jobs.reserved + ready + unstarted);
        if new > 0 && queued + jobs.reserved + new - starting > self.waiting {
            return Err(Refusal::Busy);
        }
        Ok(())
    }
}

impl<T> Jobs<T> {
    fn get(&mut self, id: u64) -> Option<&mut Job<T>> {
        self.list.iter_mut().find(|j| j.id == id)
    }

    fn find(&self, key: &Option<Work>) -> Option<u64> {
        let key = key.as_ref()?;
        let job = self.list.iter().find(|j| j.key.as_ref() == Some(key))?;
        Some(job.id)
    }

    fn take(&mut self, id: u64) -> Option<Job<T>> {
        let i = self.list.iter().position(|j| j.id == id)?;
        Some(self.list.remove(i))
    }

    fn raise(&mut self, id: u64, priority: Priority) {
        let Some(job) = self.get(id) else { return };
        job.priority = job.priority.max(priority);
        for needed in job.after.clone() {
            self.raise(needed, priority);
        }
    }

    /// The job and everything it waits for.
    fn needs(&self, id: u64) -> Vec<u64> {
        let mut needs = vec![id];
        let mut at = 0;
        while let Some(&id) = needs.get(at) {
            let job = self.list.iter().find(|job| job.id == id);
            for needed in job.iter().flat_map(|job| &job.after) {
                if !needs.contains(needed) {
                    needs.push(*needed);
                }
            }
            at += 1;
        }
        needs
    }

    /// Where a waiting task is, and the job of `seen` that it would pass.
    fn ahead(&self, task: TaskId, seen: &[TaskId]) -> Option<(usize, usize)> {
        let of = |job: &Job<T>| job.subscribers.iter().any(|s| s.task.id() == task);
        let at = self.list.iter().position(of)?;
        let job = &self.list[at];
        job.run.as_ref()?;
        let needs = self.needs(job.id);
        let passed = self.list[..at].iter().rposition(|job| {
            job.run.is_some()
                && !needs.contains(&job.id)
                && job.subscribers.iter().any(|s| seen.contains(&s.task.id()))
        })?;
        Some((at, passed))
    }

    fn next(&mut self, limits: Limits) -> Option<Turn<T>> {
        let ready = |priority| {
            self.list
                .iter()
                .find(|j| j.ready() && j.priority == priority)
                .map(|j| (j.turn, j.passed))
        };
        let clicked = ready(Priority::Explicit).map(|(turn, _)| turn);
        let room = self.playing < limits.play && self.running + self.reserved < limits.running;
        let play = self.waiting.first().copied().filter(|_| room);
        let explicit = clicked.into_iter().chain(play).min();
        let automatic = ready(Priority::Automatic);
        let turn = match (explicit, automatic) {
            (Some(_), Some((turn, passed))) if passed >= limits.passes => turn,
            (Some(turn), _) | (None, Some((turn, _))) => turn,
            (None, None) => return None,
        };
        if Some(turn) == explicit {
            for job in &mut self.list {
                if job.turn < turn && job.priority == Priority::Automatic && job.ready() {
                    job.passed += 1;
                }
            }
        }
        if Some(turn) == play {
            self.waiting.remove(0);
            self.entered.push(turn);
            self.playing += 1;
            return Some(Turn::Play);
        }
        let job = self.list.iter_mut().find(|job| job.turn == turn)?;
        let id = job.id;
        job.subscribers.iter().for_each(|s| s.task.running());
        let start = Start {
            id,
            run: job.run.take()?,
            cancel: job.cancel.clone(),
        };
        self.started.push((id, start.cancel.clone()));
        Some(Turn::Job(start))
    }

    fn release(&mut self, id: u64) {
        if self.list.iter().any(|j| j.after.contains(&id)) {
            return;
        }
        if self.get(id).is_none_or(|j| !j.subscribers.is_empty()) {
            return;
        }
        if let Some(job) = self.take(id) {
            job.cancel.stop();
            job.after
                .into_iter()
                .for_each(|needed| self.release(needed));
        }
    }

    fn fail_dependents(&mut self, id: u64, ended: &mut Vec<Subscriber<T>>) {
        while let Some(i) = self.list.iter().position(|j| j.after.contains(&id)) {
            let job = self.list.remove(i);
            ended.extend(job.subscribers);
            self.fail_dependents(job.id, ended);
            for needed in job.after {
                self.release(needed);
            }
        }
    }
}

/// Dropping it unfinished still frees the slot.
struct Slot<T: Clone + Send + 'static> {
    queue: Option<Queue<T>>,
    id: u64,
}

impl<T: Clone + Send + 'static> Slot<T> {
    fn finish(mut self, result: Result<T, Stop>) {
        if let Some(queue) = self.queue.take() {
            queue.finish(self.id, result);
        }
    }
}

impl<T: Clone + Send + 'static> Drop for Slot<T> {
    fn drop(&mut self) {
        if let Some(queue) = self.queue.take() {
            queue.finish(self.id, Err(Stop::Failed(i18n::TASK_INTERRUPTED.into())));
        }
    }
}

fn cyclic<T>(batch: &[Request<T>]) -> bool {
    let mut done = vec![false; batch.len()];
    for _ in 0..batch.len() {
        for (i, request) in batch.iter().enumerate() {
            done[i] |= request
                .after
                .iter()
                .all(|&n| done.get(n).copied().unwrap_or(false));
        }
    }
    done.contains(&false)
}

struct Cell<T> {
    value: Mutex<(Option<T>, Option<Waker>)>,
    ready: Condvar,
}

pub struct Reply<T>(Arc<Cell<T>>);

pub(crate) struct Answer<T>(Arc<Cell<T>>);

pub(crate) fn reply<T>() -> (Answer<T>, Reply<T>) {
    let cell = Arc::new(Cell {
        value: Mutex::new((None, None)),
        ready: Condvar::new(),
    });
    (Answer(cell.clone()), Reply(cell))
}

impl<T> Answer<T> {
    pub fn send(self, value: T) {
        let waker = {
            let mut cell = self.0.value.lock().unwrap();
            cell.0 = Some(value);
            cell.1.take()
        };
        self.0.ready.notify_all();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> Reply<T> {
    pub fn wait(self) -> T {
        let mut cell = self.0.value.lock().unwrap();
        loop {
            if let Some(value) = cell.0.take() {
                return value;
            }
            cell = self.0.ready.wait(cell).unwrap();
        }
    }
}

impl<T> Future for Reply<T> {
    type Output = T;

    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut Context) -> Poll<T> {
        let mut cell = self.0.value.lock().unwrap();
        match cell.0.take() {
            Some(value) => Poll::Ready(value),
            None => {
                cell.1 = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unusable_limits_are_corrected() {
        for ((running, play), expected) in [
            ((4, 3), (4, 3)),
            ((4, 0), (4, 1)),
            ((4, 4), (4, 3)),
            ((4, 9), (4, 3)),
            ((1, 1), (1, 1)),
            ((0, 0), (1, 1)),
        ] {
            let limits = Limits {
                running,
                waiting: 0,
                passes: 4,
                play,
            }
            .usable();
            assert_eq!((limits.running, limits.play), expected);
        }
    }
}
