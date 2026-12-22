//! The shared entry point for actions: authorization, then admission, then work.
//!
//! The host creates each [`Client`], so a request cannot name its own caller.
//! Search and version work wait in one [`Queue`]. The host supplies its executor.
use crate::catalog::{Loader, Page, Query, Source, SourceError};
use crate::i18n;
use crate::queue::{Limits, Priority, Queue, Reply, Request, Run, Spawn, Stop, Subscriber, reply};
use crate::tasks::{Board, Control, State, Task, TaskId, Tracked, Work};
use crate::versions::Catalog;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

pub trait Providers: Send + Sync {
    fn search(&self, source: Source, query: &Query) -> Result<Page, SourceError>;
}

/// Minecraft version data. Every call may block on the network except `listed`.
pub trait Versions: Send + Sync {
    /// Whether checking this version can start without loading the list first.
    fn listed(&self, id: &str) -> bool;
    fn load(&self, cancel: &AtomicBool) -> Result<Catalog, String>;
    fn check(&self, id: &str, cancel: &AtomicBool) -> Result<(), String>;
}

/// The only protected data a search may read. Called after authorization.
pub trait Projects: Send + Sync {
    fn search_context(&self, instance: i64) -> Option<ProjectContext>;
}

pub struct ProjectContext {
    pub minecraft: String,
    pub loader: Option<Loader>,
}

#[derive(Clone, Debug, Default)]
pub struct Grants {
    pub search: bool,
    pub versions: bool,
    pub play: bool,
    pub instances: Instances,
}

#[derive(Clone, Debug)]
pub enum Instances {
    All,
    Only(Vec<i64>),
}

impl Default for Instances {
    fn default() -> Self {
        Self::Only(vec![])
    }
}

impl Grants {
    /// The person at the window.
    pub fn owner() -> Self {
        Self {
            search: true,
            versions: true,
            play: true,
            instances: Instances::All,
        }
    }

    fn allows(&self, scope: Scope) -> bool {
        self.search
            && match scope {
                Scope::Global => true,
                Scope::Instance(id) => self.instance(id),
            }
    }

    fn instance(&self, id: i64) -> bool {
        match &self.instances {
            Instances::All => true,
            Instances::Only(ids) => ids.contains(&id),
        }
    }

    /// Whether this caller may start, see and cancel the work.
    fn covers(&self, work: &Work) -> bool {
        match work {
            Work::Search { scope, .. } => self.allows(*scope),
            Work::LoadVersions | Work::CheckVersion(_) => self.versions,
            Work::Prepare { instance, .. } | Work::Game { instance, .. } => {
                self.play && self.instance(*instance)
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Global,
    Instance(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sources {
    All,
    One(Source),
}

impl Sources {
    fn list(self) -> Vec<Source> {
        match self {
            Self::All => vec![Source::Modrinth, Source::CurseForge],
            Self::One(source) => vec![source],
        }
    }
}

/// One admitted request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttemptId(u64);

/// Input of the `catalog.search` action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Search {
    pub sources: Sources,
    pub query: Query,
    pub scope: Scope,
}

/// Why a request was not admitted. No attempt exists for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Denied,
    Busy,
    MissingProject,
    /// The work would wait for itself.
    Cyclic,
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::Denied => i18n::ACTION_DENIED,
            Self::Busy => i18n::QUEUE_FULL,
            Self::MissingProject => i18n::INSTANCE_MISSING,
            Self::Cyclic => i18n::CYCLIC_WORK,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Succeeded,
    Partial,
    Failed,
}

pub type SourceResult = Result<Page, SourceError>;

#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub attempt: AttemptId,
    pub caller: String,
    /// The request as executed, with contextual filters applied.
    pub search: Search,
    pub results: Vec<(Source, SourceResult)>,
    pub outcome: Outcome,
}

#[derive(Clone)]
enum Value {
    Search(SourceResult),
    Versions(Arc<Catalog>),
    Checked,
}

struct Inner {
    providers: Arc<dyn Providers>,
    versions: Arc<dyn Versions>,
    projects: Box<dyn Projects>,
    queue: Queue<Value>,
    attempts: AtomicU64,
    board: Board,
}

#[derive(Clone)]
pub struct Coordinator(Arc<Inner>);

impl Coordinator {
    pub fn new(
        providers: impl Providers + 'static,
        versions: impl Versions + 'static,
        projects: impl Projects + 'static,
        limits: Limits,
        spawn: Spawn,
    ) -> Self {
        Self(Arc::new(Inner {
            providers: Arc::new(providers),
            versions: Arc::new(versions),
            projects: Box::new(projects),
            queue: Queue::new(limits, spawn),
            attempts: AtomicU64::new(0),
            board: Board::default(),
        }))
    }

    pub fn client(&self, caller: &str, grants: Grants) -> Client {
        Client {
            inner: self.0.clone(),
            caller: caller.into(),
            grants,
        }
    }
}

#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
    caller: String,
    grants: Grants,
}

impl Client {
    /// Admits one attempt with one task per source, or refuses the whole request.
    pub fn submit(
        &self,
        mut search: Search,
        priority: Priority,
    ) -> Result<(Attempt, Vec<Part>), Refusal> {
        if !self.grants.allows(search.scope) {
            return Err(Refusal::Denied);
        }
        let sources = search.sources.list();
        let room = self.inner.queue.reserve(sources.len())?;
        if let Scope::Instance(instance) = search.scope {
            let context = self
                .inner
                .projects
                .search_context(instance)
                .ok_or(Refusal::MissingProject)?;
            search.query.version = Some(context.minecraft);
            search.query.loader = context.loader;
        }
        let id = AttemptId(self.inner.attempts.fetch_add(1, Ordering::Relaxed) + 1);
        let shared = Arc::new(Shared {
            id,
            caller: self.caller.clone(),
            search,
            results: Mutex::new(sources.iter().map(|_| None).collect()),
            report: OnceLock::new(),
        });
        let mut parts = vec![];
        let mut batch = vec![];
        for (slot, source) in sources.into_iter().enumerate() {
            let (answer, reply) = reply();
            parts.push((source, reply));
            let query = shared.search.query.clone();
            let work = Work::Search {
                source,
                query: query.clone(),
                scope: shared.search.scope,
            };
            let (inner, caller) = (self.inner.clone(), self.caller.clone());
            let shared = shared.clone();
            let providers = self.inner.providers.clone();
            batch.push(Request {
                key: None,
                support: false,
                priority,
                after: vec![],
                run: Box::new(move |_| Ok(Value::Search(providers.search(source, &query)))),
                subscribe: Box::new(move || Subscriber {
                    task: inner
                        .board
                        .start(&caller, work, Some(id), State::Queued, Control::None),
                    notify: Box::new(move |task, value| {
                        let result = match value {
                            Ok(Value::Search(result)) => result,
                            _ => Err(SourceError::Interrupted),
                        };
                        task.finish(match &result {
                            Ok(_) => State::Succeeded,
                            Err(e) => State::Failed(e.message().into()),
                        });
                        shared.finish(slot, source, result.clone());
                        answer.send(result);
                    }),
                }),
            });
        }
        self.inner.queue.submit(batch, Some(room))?;
        Ok((Attempt(shared), parts))
    }

    /// Loads the version list. Clients asking at the same time share one download.
    pub fn load_versions(&self, priority: Priority) -> Result<Pending<Arc<Catalog>>, Refusal> {
        let (request, reply) = self.load_request(priority, |value| match value {
            Value::Versions(catalog) => Some(catalog),
            _ => None,
        });
        self.enqueue(vec![request], reply)
    }

    /// Checks one version, after the list when this machine has none yet.
    pub fn check_version(&self, id: &str, priority: Priority) -> Result<Pending<()>, Refusal> {
        let work = Work::CheckVersion(id.into());
        if !self.grants.covers(&work) {
            return Err(Refusal::Denied);
        }
        let mut batch = vec![];
        if !self.inner.versions.listed(id) {
            let (mut load, _) = self.load_request(priority, |_| Some(()));
            load.support = true;
            batch.push(load);
        }
        let versions = self.inner.versions.clone();
        let id = id.to_owned();
        let (mut check, reply) = self.request(
            work,
            priority,
            Box::new(move |cancel| versions.check(&id, cancel).map(|()| Value::Checked)),
            |value| matches!(value, Value::Checked).then_some(()),
        );
        check.after = (0..batch.len()).collect();
        batch.push(check);
        self.enqueue(batch, reply)
    }

    fn load_request<T: Send + 'static>(
        &self,
        priority: Priority,
        pick: fn(Value) -> Option<T>,
    ) -> (Request<Value>, Reply<Result<T, Stop>>) {
        let versions = self.inner.versions.clone();
        self.request(
            Work::LoadVersions,
            priority,
            Box::new(move |cancel| versions.load(cancel).map(|c| Value::Versions(Arc::new(c)))),
            pick,
        )
    }

    /// One shareable, cancelable request and where its result arrives.
    fn request<T: Send + 'static>(
        &self,
        work: Work,
        priority: Priority,
        run: Run<Value>,
        pick: fn(Value) -> Option<T>,
    ) -> (Request<Value>, Reply<Result<T, Stop>>) {
        let (answer, reply) = reply();
        let (inner, caller) = (self.inner.clone(), self.caller.clone());
        let request = Request {
            key: Some(work.clone()),
            support: false,
            priority,
            after: vec![],
            run,
            subscribe: Box::new(move || Subscriber {
                task: inner
                    .board
                    .start(&caller, work, None, State::Queued, Control::Queue),
                notify: Box::new(move |task, value| {
                    let result = value.and_then(|value| {
                        pick(value).ok_or_else(|| Stop::Failed(i18n::TASK_INTERRUPTED.into()))
                    });
                    task.finish(match &result {
                        Ok(_) => State::Succeeded,
                        Err(Stop::Failed(reason)) => State::Failed(reason.clone()),
                        Err(Stop::Canceled) => State::Canceled,
                    });
                    answer.send(result);
                }),
            }),
        };
        (request, reply)
    }

    /// The last request of the batch is the one the caller asked for.
    fn enqueue<T>(
        &self,
        batch: Vec<Request<Value>>,
        reply: Reply<Result<T, Stop>>,
    ) -> Result<Pending<T>, Refusal> {
        let covered = |r: &Request<Value>| r.key.as_ref().is_some_and(|w| self.grants.covers(w));
        if !batch.iter().all(covered) {
            return Err(Refusal::Denied);
        }
        let tasks = self.inner.queue.submit(batch, None)?;
        let task = tasks
            .last()
            .copied()
            .flatten()
            .expect("the request has a task");
        Ok(Pending { task, reply })
    }

    /// Authorizes and lists work run by the host, such as game setup. The host
    /// starts nothing on a refusal. Search and version work is refused here
    /// because only the queue bounds it.
    pub fn track(&self, work: Work, cancel: Option<Arc<AtomicBool>>) -> Result<Tracked, Refusal> {
        let hosted = matches!(work, Work::Prepare { .. } | Work::Game { .. });
        if !hosted || !self.grants.covers(&work) {
            return Err(Refusal::Denied);
        }
        let control = cancel.map_or(Control::None, Control::Flag);
        Ok(self
            .inner
            .board
            .start(&self.caller, work, None, State::Running, control))
    }

    /// A snapshot of the work this caller may see, oldest first.
    pub fn tasks(&self) -> Vec<Task> {
        self.inner.board.snapshot(|work| self.grants.covers(work))
    }

    /// Follows changes to the work this caller may see.
    pub fn changes(&self) -> Changes {
        Changes {
            client: self.clone(),
            seen: 0,
        }
    }

    /// Stops a cancelable task. Version work ends at once. Work run by the
    /// host ends when its producer does.
    pub fn cancel(&self, task: TaskId) -> bool {
        let covers = |work: &Work| self.grants.covers(work);
        match self.inner.board.control(task, covers) {
            Control::None => false,
            Control::Flag(flag) => {
                flag.store(true, Ordering::Relaxed);
                true
            }
            Control::Queue => self.inner.queue.cancel(task),
        }
    }
}

/// Accepted work: its task, and where its result arrives.
pub struct Pending<T> {
    pub task: TaskId,
    pub reply: Reply<Result<T, Stop>>,
}

/// One source of an attempt and where its result arrives.
pub type Part = (Source, Reply<SourceResult>);

/// Tells a reader when to take a new [`Client::tasks`] snapshot.
pub struct Changes {
    client: Client,
    seen: u64,
}

impl Changes {
    /// Waits without polling. Changes missed since the last call resolve it at once.
    pub async fn next(&mut self) {
        let Client { inner, grants, .. } = &self.client;
        inner
            .board
            .changed(&mut self.seen, |work| grants.covers(work))
            .await
    }
}

struct Shared {
    id: AttemptId,
    caller: String,
    search: Search,
    results: Mutex<Vec<Option<(Source, SourceResult)>>>,
    report: OnceLock<Report>,
}

pub struct Attempt(Arc<Shared>);

impl Attempt {
    pub fn id(&self) -> AttemptId {
        self.0.id
    }

    /// Set once, when every part has ended.
    pub fn report(&self) -> Option<&Report> {
        self.0.report.get()
    }
}

impl Shared {
    fn finish(&self, slot: usize, source: Source, result: SourceResult) {
        let mut slots = self.results.lock().unwrap();
        slots[slot] = Some((source, result));
        if slots.iter().any(Option::is_none) {
            return;
        }
        let results: Vec<_> = slots.drain(..).flatten().collect();
        let failed = results.iter().filter(|(_, r)| r.is_err()).count();
        let outcome = match failed {
            0 => Outcome::Succeeded,
            n if n == results.len() => Outcome::Failed,
            _ => Outcome::Partial,
        };
        let _ = self.report.set(Report {
            attempt: self.id,
            caller: self.caller.clone(),
            search: self.search.clone(),
            results,
            outcome,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;

    type Job = Box<dyn FnOnce() + Send>;

    /// Records calls. Started jobs wait in `jobs` until a test runs them.
    #[derive(Clone, Default)]
    struct Spy {
        searches: Arc<AtomicUsize>,
        reads: Arc<AtomicUsize>,
        jobs: Arc<Mutex<VecDeque<Job>>>,
        /// Version calls in the order they ran.
        ran: Arc<Mutex<Vec<String>>>,
        /// No list on disk.
        unlisted: Arc<AtomicBool>,
        offline: Arc<AtomicBool>,
    }

    impl Providers for Spy {
        fn search(&self, source: Source, _: &Query) -> SourceResult {
            self.searches.fetch_add(1, Ordering::SeqCst);
            match source {
                Source::Modrinth => Ok(Page {
                    items: vec![],
                    more: false,
                }),
                Source::CurseForge => Err(SourceError::MissingKey),
            }
        }
    }

    impl Projects for Spy {
        fn search_context(&self, instance: i64) -> Option<ProjectContext> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            (instance == 2).then(|| ProjectContext {
                minecraft: "1.21.1".into(),
                loader: Some(Loader::NeoForge),
            })
        }
    }

    impl Versions for Spy {
        fn listed(&self, _: &str) -> bool {
            self.reads.fetch_add(1, Ordering::SeqCst);
            !self.unlisted.load(Ordering::SeqCst)
        }
        fn load(&self, _: &AtomicBool) -> Result<Catalog, String> {
            self.ran.lock().unwrap().push("list".into());
            if self.offline.load(Ordering::SeqCst) {
                return Err("offline".into());
            }
            Ok(Catalog {
                versions: vec![],
                cached: false,
            })
        }
        fn check(&self, id: &str, cancel: &AtomicBool) -> Result<(), String> {
            let stopped = cancel.load(Ordering::SeqCst);
            let entry = if stopped { "stopped" } else { id };
            self.ran.lock().unwrap().push(entry.into());
            assert_ne!(id, "panic");
            Ok(())
        }
    }

    impl Spy {
        fn coordinator(&self, running: usize, waiting: usize) -> Coordinator {
            let jobs = self.jobs.clone();
            let limits = Limits {
                running,
                waiting,
                passes: 4,
            };
            let spawn = Box::new(move |job| jobs.lock().unwrap().push_back(job));
            Coordinator::new(self.clone(), self.clone(), self.clone(), limits, spawn)
        }
        fn counts(&self) -> (usize, usize) {
            (
                self.searches.load(Ordering::SeqCst),
                self.reads.load(Ordering::SeqCst),
            )
        }
        fn started(&self) -> usize {
            self.jobs.lock().unwrap().len()
        }
        fn step(&self) {
            let job = self.jobs.lock().unwrap().pop_front();
            job.expect("nothing started")();
        }
        fn run_all(&self) {
            while self.started() > 0 {
                self.step();
            }
        }
        fn ran(&self) -> Vec<String> {
            std::mem::take(&mut self.ran.lock().unwrap())
        }
    }

    use Priority::{Automatic, Explicit};

    fn search(sources: Sources, scope: Scope) -> Search {
        Search {
            sources,
            scope,
            query: Query::default(),
        }
    }

    fn only(ids: &[i64]) -> Grants {
        Grants {
            search: true,
            versions: false,
            play: true,
            instances: Instances::Only(ids.to_vec()),
        }
    }

    fn states(client: &Client) -> Vec<State> {
        client.tasks().into_iter().map(|t| t.state).collect()
    }

    #[test]
    fn denials_touch_nothing() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(4, 4);
        let none = coordinator.client("test", Grants::default());
        let b_only = coordinator.client("test", only(&[2]));
        for (client, scope) in [
            (&none, Scope::Global),
            (&none, Scope::Instance(2)),
            (&b_only, Scope::Instance(1)),
            (&b_only, Scope::Instance(99)),
        ] {
            let refused = client.submit(search(Sources::All, scope), Explicit);
            assert_eq!(refused.err(), Some(Refusal::Denied));
        }
        // Neither client may use versions, so not even the disk is read.
        let refused = b_only.check_version("1.20.6", Explicit).err();
        assert_eq!(refused, Some(Refusal::Denied));
        let refused = b_only.load_versions(Explicit).err();
        assert_eq!(refused, Some(Refusal::Denied));
        assert_eq!((spy.counts(), spy.started()), ((0, 0), 0));
        let owner = coordinator.client("window", Grants::owner());
        assert!(owner.tasks().is_empty());
    }

    #[test]
    fn context_is_read_only_after_approval() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(2, 0);
        let client = coordinator.client("test", only(&[2, 3]));
        // The missing instance gives its room back.
        for reads in 1..=2 {
            let missing = client.submit(search(Sources::All, Scope::Instance(3)), Explicit);
            assert_eq!(missing.err(), Some(Refusal::MissingProject));
            assert_eq!(spy.counts(), (0, reads));
        }

        let (attempt, _) = client
            .submit(search(Sources::All, Scope::Instance(2)), Explicit)
            .unwrap();
        spy.run_all();
        let report = attempt.report().unwrap();
        assert_eq!(report.search.scope, Scope::Instance(2));
        assert_eq!(report.search.query.version.as_deref(), Some("1.21.1"));
        assert_eq!(report.search.query.loader, Some(Loader::NeoForge));
        assert_eq!(spy.counts(), (2, 3));
    }

    #[test]
    fn a_full_queue_refuses_without_side_effects() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(1, 2);
        let client = coordinator.client("test", Grants::owner());
        let both = |scope| client.submit(search(Sources::All, scope), Explicit);
        let (first, _) = both(Scope::Global).unwrap();
        client.check_version("1.20.6", Explicit).unwrap();
        let reads = spy.counts();
        // One running, two waiting. Nothing else fits, not even one source.
        assert_eq!(both(Scope::Instance(2)).err(), Some(Refusal::Busy));
        assert_eq!(client.load_versions(Explicit).err(), Some(Refusal::Busy));
        assert_eq!((spy.counts(), client.tasks().len()), (reads, 3));
        // Joining known work takes no room.
        client.check_version("1.20.6", Explicit).unwrap();
        spy.step();
        assert!(client.load_versions(Explicit).is_ok());
        spy.run_all();
        assert_eq!(first.report().unwrap().outcome, Outcome::Partial);
        let (second, _) = both(Scope::Global).unwrap();
        assert_ne!(first.id(), second.id());
    }

    #[test]
    fn clicks_pass_automatic_work_up_to_the_bound() {
        let spy = Spy::default();
        let client = spy.coordinator(1, 16).client("window", Grants::owner());
        client.check_version("first", Automatic).unwrap();
        for id in ["auto-1", "auto-2"] {
            client.check_version(id, Automatic).unwrap();
        }
        let mut order = vec![];
        for n in 0..12 {
            // A click arrives before every free slot.
            client.check_version(&format!("{n}"), Explicit).unwrap();
            assert_eq!(spy.started(), 1);
            spy.step();
            order.extend(spy.ran());
        }
        spy.run_all();
        order.extend(spy.ran());
        assert_eq!(
            order.join(" "),
            "first 0 1 2 3 auto-1 auto-2 4 5 6 7 8 9 10 11"
        );
    }

    #[test]
    fn a_click_raises_what_it_depends_on() {
        let spy = Spy::default();
        let client = spy.coordinator(1, 16).client("window", Grants::owner());
        client.check_version("first", Explicit).unwrap();
        client.check_version("auto", Automatic).unwrap();
        client.load_versions(Automatic).unwrap();
        spy.unlisted.store(true, Ordering::SeqCst);
        client.check_version("click", Explicit).unwrap();
        // The check joined the waiting load instead of listing another one.
        assert_eq!(client.tasks().len(), 4);
        spy.run_all();
        assert_eq!(spy.ran().join(" "), "first list click auto");
    }

    #[test]
    fn consumers_share_work_and_cancel_alone() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(1, 16);
        let versions = Grants {
            versions: true,
            ..Grants::default()
        };
        let a = coordinator.client("a", versions.clone());
        let b = coordinator.client("b", versions);
        for running in [false, true] {
            let hold = (!running).then(|| a.check_version("hold", Explicit).unwrap());
            let first = a.check_version("1.20.6", Explicit).unwrap();
            let second = b.check_version("1.20.6", Explicit).unwrap();
            assert!(a.cancel(first.task) && !a.cancel(first.task));
            assert_eq!(first.reply.wait(), Err(Stop::Canceled));
            spy.run_all();
            assert_eq!(second.reply.wait(), Ok(()));
            assert_eq!(hold.map(|h| h.reply.wait()), (!running).then_some(Ok(())));
            let ran = spy.ran();
            assert_eq!(ran.iter().filter(|id| *id == "1.20.6").count(), 1);
        }
    }

    #[test]
    fn canceling_the_last_consumer_stops_the_work() {
        let spy = Spy::default();
        let client = spy.coordinator(1, 16).client("window", Grants::owner());
        let running = client.check_version("1.20.6", Explicit).unwrap();
        let waiting = client.check_version("1.21", Explicit).unwrap();
        assert_eq!(states(&client), [State::Running, State::Queued]);
        assert!(client.cancel(waiting.task) && client.cancel(running.task));
        assert_eq!(states(&client), [State::Canceled, State::Canceled]);
        // The open call keeps its slot, and a new request does not join it.
        let again = client.check_version("1.20.6", Explicit).unwrap();
        assert_eq!(spy.started(), 1);
        assert_eq!(client.tasks()[2].state, State::Queued);
        spy.run_all();
        assert_eq!(again.reply.wait(), Ok(()));
        assert_eq!(spy.ran(), ["stopped", "1.20.6"]);
        assert_eq!(client.tasks()[0].state, State::Canceled);
    }

    #[test]
    fn a_check_waits_for_the_list() {
        let spy = Spy::default();
        spy.unlisted.store(true, Ordering::SeqCst);
        let client = spy.coordinator(4, 16).client("window", Grants::owner());
        let check = client.check_version("1.20.6", Explicit).unwrap();
        assert_eq!(states(&client), [State::Running, State::Queued]);
        spy.run_all();
        assert_eq!(check.reply.wait(), Ok(()));
        assert_eq!(spy.ran(), ["list", "1.20.6"]);

        // Canceling the list alone keeps it running for the check.
        let list = client.load_versions(Explicit).unwrap();
        let check = client.check_version("1.20.6", Explicit).unwrap();
        assert!(client.cancel(list.task));
        spy.run_all();
        assert_eq!(check.reply.wait(), Ok(()));
        assert_eq!(spy.ran(), ["list", "1.20.6"]);

        // A failed list fails the check with its reason and nothing else.
        spy.offline.store(true, Ordering::SeqCst);
        let check = client.check_version("1.20.6", Explicit).unwrap();
        let (other, _) = client
            .submit(
                search(Sources::One(Source::Modrinth), Scope::Global),
                Explicit,
            )
            .unwrap();
        spy.run_all();
        assert_eq!(check.reply.wait(), Err(Stop::Failed("offline".into())));
        assert_eq!(spy.ran(), ["list"]);
        assert_eq!(other.report().unwrap().outcome, Outcome::Succeeded);
        let failed = State::Failed("offline".into());
        assert_eq!(states(&client).iter().filter(|s| **s == failed).count(), 2);

        // Retry is new work.
        spy.offline.store(false, Ordering::SeqCst);
        let retry = client.check_version("1.20.6", Explicit).unwrap();
        assert_ne!(retry.task, check.task);
        spy.run_all();
        assert_eq!(retry.reply.wait(), Ok(()));
    }

    #[test]
    fn cycles_are_refused_before_any_work() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(4, 16);
        let client = coordinator.client("window", Grants::owner());
        for links in [vec![vec![0]], vec![vec![1], vec![0]], vec![vec![7]]] {
            let batch = links.into_iter().map(|after| {
                let (mut request, _) = client.load_request(Explicit, |_| Some(()));
                request.key = None;
                request.after = after;
                request
            });
            let refused = coordinator.0.queue.submit(batch.collect(), None);
            assert_eq!(refused.err(), Some(Refusal::Cyclic));
        }
        assert_eq!((spy.started(), client.tasks().len()), (0, 0));
    }

    #[test]
    fn lost_work_ends_and_frees_its_slot() {
        let spy = Spy::default();
        let client = spy.coordinator(1, 16).client("window", Grants::owner());
        let (dropped, _) = client
            .submit(search(Sources::All, Scope::Global), Explicit)
            .unwrap();
        // The host drops each job without running it.
        for _ in 0..2 {
            let job = spy.jobs.lock().unwrap().pop_front();
            drop(job.unwrap());
        }
        assert_eq!(dropped.report().unwrap().outcome, Outcome::Failed);

        let broken = client.check_version("panic", Explicit).unwrap();
        let after = client.check_version("1.21", Explicit).unwrap();
        let step = std::panic::AssertUnwindSafe(|| spy.step());
        assert!(std::panic::catch_unwind(step).is_err());
        let interrupted = Stop::Failed(i18n::TASK_INTERRUPTED.into());
        assert_eq!(broken.reply.wait(), Err(interrupted));
        spy.run_all();
        assert_eq!(after.reply.wait(), Ok(()));
    }

    #[test]
    fn slots_are_never_exceeded_under_load() {
        #[derive(Clone, Default)]
        struct Busy(Arc<Mutex<(usize, usize)>>);
        impl Versions for Busy {
            fn listed(&self, _: &str) -> bool {
                true
            }
            fn load(&self, _: &AtomicBool) -> Result<Catalog, String> {
                Err("offline".into())
            }
            fn check(&self, _: &str, _: &AtomicBool) -> Result<(), String> {
                let mut count = self.0.lock().unwrap();
                count.0 += 1;
                count.1 = count.1.max(count.0);
                drop(count);
                std::thread::yield_now();
                self.0.lock().unwrap().0 -= 1;
                Ok(())
            }
        }
        let busy = Busy::default();
        let limits = Limits {
            running: 4,
            waiting: 400,
            passes: 4,
        };
        let spawn: Spawn = Box::new(|job| drop(std::thread::spawn(job)));
        let coordinator =
            Coordinator::new(Spy::default(), busy.clone(), Spy::default(), limits, spawn);
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let client = coordinator.client("test", Grants::owner());
                scope.spawn(move || {
                    let pending: Vec<_> = (0..50)
                        .map(|n| {
                            let id = format!("{thread}-{n}");
                            client.check_version(&id, Automatic).unwrap()
                        })
                        .collect();
                    for (n, work) in pending.into_iter().enumerate() {
                        let canceled = n % 3 == 0 && client.cancel(work.task);
                        let expected = if canceled {
                            Err(Stop::Canceled)
                        } else {
                            Ok(())
                        };
                        assert_eq!(work.reply.wait(), expected);
                    }
                });
            }
        });
        let peak = busy.0.lock().unwrap().1;
        assert!((1..=4).contains(&peak), "{peak}");
    }

    #[test]
    fn tasks_show_only_covered_work() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(2, 0);
        let window = coordinator.client("window", Grants::owner());
        let b_only = coordinator.client("test", only(&[2]));
        let none = coordinator.client("test", Grants::default());
        let prepare = |instance| Work::Prepare {
            instance,
            name: "x".into(),
        };
        let flag = Arc::new(AtomicBool::new(false));
        let a = window.track(prepare(1), Some(flag.clone())).unwrap();
        let _b = window.track(prepare(2), None).unwrap();
        assert_eq!(b_only.track(prepare(1), None).err(), Some(Refusal::Denied));
        let (attempt, _) = window
            .submit(search(Sources::All, Scope::Global), Explicit)
            .unwrap();
        spy.run_all();
        let linked = |t: &Task| t.attempt == Some(attempt.id());
        assert_eq!(window.tasks().iter().filter(|t| linked(t)).count(), 2);
        let bypass = window.tasks().pop().unwrap().work;
        for work in [bypass, Work::LoadVersions] {
            assert_eq!(window.track(work, None).err(), Some(Refusal::Denied));
        }

        assert_eq!(window.tasks().len(), 4);
        assert_eq!(b_only.tasks().len(), 3);
        assert!(none.tasks().is_empty());
        assert!(!b_only.cancel(a.id()) && !flag.load(Ordering::SeqCst));
        assert!(window.cancel(a.id()) && flag.load(Ordering::SeqCst));
        let check = window.check_version("1.21", Explicit).unwrap();
        assert!(!b_only.cancel(check.task));
        assert_eq!(states(&window)[2], State::Succeeded);
        assert_eq!(states(&window)[3], State::Failed(i18n::MISSING_KEY.into()));
        assert_eq!(states(&window)[4], State::Running);
    }

    #[test]
    fn changes_wake_only_for_covered_work() {
        struct Count(AtomicUsize);
        impl std::task::Wake for Count {
            fn wake(self: Arc<Self>) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
        }
        let spy = Spy::default();
        let coordinator = spy.coordinator(1, 0);
        let window = coordinator.client("window", Grants::owner());
        let mut changes = coordinator.client("test", only(&[2])).changes();
        let count = Arc::new(Count(AtomicUsize::new(0)));
        let waker = count.clone().into();
        let mut ready = || {
            let mut cx = std::task::Context::from_waker(&waker);
            std::pin::pin!(changes.next()).poll(&mut cx).is_ready()
        };
        assert!(!ready());
        window.load_versions(Automatic).unwrap();
        assert_eq!(count.0.load(Ordering::SeqCst), 1);
        assert!(!ready());
        spy.run_all();
        let prepare = Work::Prepare {
            instance: 2,
            name: "x".into(),
        };
        // Changes made while nobody waits still arrive, once.
        let task = window.track(prepare, None).unwrap();
        task.progress("Assets", 1, 2);
        assert!(ready() && !ready());
        task.finish(State::Succeeded);
        assert!(ready() && !ready());
    }

    #[test]
    fn each_attempt_ends_once_with_results_per_source() {
        let spy = Spy::default();
        let client = spy.coordinator(2, 0).client("window", Grants::owner());
        let (attempt, mut parts) = client
            .submit(search(Sources::All, Scope::Global), Explicit)
            .unwrap();
        // The second source answers first and the first is still pending.
        let second = spy.jobs.lock().unwrap().pop_back().unwrap();
        second();
        assert!(parts.pop().unwrap().1.wait().is_err());
        assert!(attempt.report().is_none());
        spy.step();
        assert!(parts.pop().unwrap().1.wait().is_ok());
        let report = attempt.report().unwrap();
        assert_eq!(report.outcome, Outcome::Partial);
        assert_eq!(report.caller, "window");
        assert_eq!(report.results[0].0, Source::Modrinth);
        assert_eq!(report.results[1].1, Err(SourceError::MissingKey));
    }
}
