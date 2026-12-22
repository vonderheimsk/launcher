//! Bounded in-memory scheduling: order, dependencies, shared work and cancellation.
//!
//! Blocking work runs through the host's executor. Nothing here waits, so cancel
//! and new requests stay available while every slot is busy.
use crate::coordinator::Refusal;
use crate::i18n;
use crate::tasks::{TaskId, Tracked, Work};
use std::sync::{
    Arc, Condvar, Mutex, MutexGuard,
    atomic::{AtomicBool, Ordering},
};
use std::task::{Context, Poll, Waker};

/// Runs a blocking job away from the caller's thread.
pub type Spawn = Box<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub running: usize,
    pub waiting: usize,
    /// Later clicks that may start before a waiting automatic task.
    pub passes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    /// Work that a screen starts by itself.
    Automatic,
    /// Work that someone asked for.
    Explicit,
}

/// Why accepted work gave no result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stop {
    Failed(String),
    Canceled,
}

pub(crate) type Run<T> = Box<dyn FnOnce(&AtomicBool) -> Result<T, String> + Send>;
type Notify<T> = Box<dyn FnOnce(Tracked, Result<T, Stop>) + Send>;

/// One consumer of a job. Consumers do not learn about each other.
pub(crate) struct Subscriber<T> {
    pub task: Tracked,
    pub notify: Notify<T>,
}

pub(crate) struct Request<T> {
    /// Compatible requests share one job under this key.
    pub key: Option<Work>,
    /// Exists only for others in the batch. It joins known work without a new task.
    pub support: bool,
    pub priority: Priority,
    /// Positions in the same batch that must succeed first.
    pub after: Vec<usize>,
    pub run: Run<T>,
    /// Called once the batch is admitted.
    pub subscribe: Box<dyn FnOnce() -> Subscriber<T>>,
}

struct Job<T> {
    /// Also the arrival order.
    id: u64,
    key: Option<Work>,
    priority: Priority,
    passed: usize,
    after: Vec<u64>,
    /// Taken when the job starts.
    run: Option<Run<T>>,
    cancel: Arc<AtomicBool>,
    subscribers: Vec<Subscriber<T>>,
}

impl<T> Job<T> {
    fn ready(&self) -> bool {
        self.run.is_some() && self.after.is_empty()
    }
}

struct Jobs<T> {
    last: u64,
    /// Occupied slots, including canceled jobs that have not returned yet.
    running: usize,
    reserved: usize,
    list: Vec<Job<T>>,
}

struct Inner<T> {
    spawn: Spawn,
    limits: Limits,
    jobs: Mutex<Jobs<T>>,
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
    cancel: Arc<AtomicBool>,
}

/// Room for requests that need a protected read before they can be described.
pub(crate) struct Room<T> {
    queue: Queue<T>,
    count: usize,
}

impl<T> Drop for Room<T> {
    fn drop(&mut self) {
        // `submit` empties the room while it holds the lock.
        if self.count > 0 {
            self.queue.0.jobs.lock().unwrap().reserved -= self.count;
        }
    }
}

impl<T: Clone + Send + 'static> Queue<T> {
    pub fn new(limits: Limits, spawn: Spawn) -> Self {
        Self(Arc::new(Inner {
            spawn,
            limits,
            jobs: Mutex::new(Jobs {
                last: 0,
                running: 0,
                reserved: 0,
                list: vec![],
            }),
        }))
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

    /// Admits the whole batch or nothing. Returns the task of each request.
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
        // A prerequisite cannot wait behind work that its dependent would pass.
        for id in first + 1..=last {
            let Some(job) = jobs.get(id) else { continue };
            let priority = job.priority;
            jobs.raise(id, priority);
        }
        self.dispatch(jobs);
        Ok(tasks)
    }

    /// Ends this consumer at once. The job stops when nobody else needs it.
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

    fn finish(&self, id: u64, result: Result<T, String>) {
        let mut jobs = self.0.jobs.lock().unwrap();
        let mut ended = vec![];
        // A canceled job has already left the list.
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
        // Outcomes come before the next start, so the list never shows more
        // running work than there are slots.
        for subscriber in ended {
            let result = result.clone().map_err(Stop::Failed);
            (subscriber.notify)(subscriber.task, result);
        }
        let mut jobs = self.0.jobs.lock().unwrap();
        jobs.running -= 1;
        self.dispatch(jobs);
    }

    /// Fills the free slots, then starts the work after releasing the lock.
    fn dispatch(&self, mut jobs: MutexGuard<Jobs<T>>) {
        let mut starts = vec![];
        while jobs.running < self.0.limits.running
            && let Some(start) = jobs.next(self.0.limits.passes)
        {
            jobs.running += 1;
            starts.push(start);
        }
        drop(jobs);
        for Start { id, run, cancel } in starts {
            let slot = Slot {
                queue: Some(self.clone()),
                id,
            };
            (self.0.spawn)(Box::new(move || {
                let result = run(&cancel);
                slot.finish(result);
            }));
        }
    }
}

impl Limits {
    /// `ready` of the `new` jobs could start now if a slot is free.
    fn admit<T>(&self, jobs: &Jobs<T>, new: usize, ready: usize) -> Result<(), Refusal> {
        let queued = jobs.list.iter().filter(|j| j.run.is_some()).count();
        let free = self.running.saturating_sub(jobs.running);
        let starting = free.min(jobs.reserved + ready);
        // Joining work already accepted takes no room.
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

    fn next(&mut self, passes: usize) -> Option<Start<T>> {
        let ready = |priority| {
            self.list
                .iter()
                .find(|j| j.ready() && j.priority == priority)
                .map(|j| (j.id, j.passed))
        };
        let explicit = ready(Priority::Explicit).map(|(id, _)| id);
        let automatic = ready(Priority::Automatic);
        let id = match (explicit, automatic) {
            (Some(_), Some((id, passed))) if passed >= passes => id,
            (Some(id), _) | (None, Some((id, _))) => id,
            (None, None) => return None,
        };
        if Some(id) == explicit {
            for job in &mut self.list {
                if job.id < id && job.priority == Priority::Automatic && job.ready() {
                    job.passed += 1;
                }
            }
        }
        let job = self.get(id)?;
        job.subscribers.iter().for_each(|s| s.task.running());
        Some(Start {
            id,
            run: job.run.take()?,
            cancel: job.cancel.clone(),
        })
    }

    /// Drops a job without consumers, then whatever only it needed.
    fn release(&mut self, id: u64) {
        if self.list.iter().any(|j| j.after.contains(&id)) {
            return;
        }
        if self.get(id).is_none_or(|j| !j.subscribers.is_empty()) {
            return;
        }
        if let Some(job) = self.take(id) {
            job.cancel.store(true, Ordering::Relaxed);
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

/// A started job. Dropping it unfinished, as in a panic, still frees the slot.
struct Slot<T: Clone + Send + 'static> {
    queue: Option<Queue<T>>,
    id: u64,
}

impl<T: Clone + Send + 'static> Slot<T> {
    fn finish(mut self, result: Result<T, String>) {
        if let Some(queue) = self.queue.take() {
            queue.finish(self.id, result);
        }
    }
}

impl<T: Clone + Send + 'static> Drop for Slot<T> {
    fn drop(&mut self) {
        if let Some(queue) = self.queue.take() {
            queue.finish(self.id, Err(i18n::TASK_INTERRUPTED.into()));
        }
    }
}

fn cyclic<T>(batch: &[Request<T>]) -> bool {
    let mut done = vec![false; batch.len()];
    // Each round settles what depends only on settled requests.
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

/// The result of accepted work. Dropping it does not cancel the work.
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
    /// Blocks until the work ends, for clients without an async executor.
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
