mod access;
mod recording;
mod window;

use crate::accounts::{AccountChange, Accounts, Roster};
use crate::catalog::{Loader, Page, Query, Source, SourceError};
use crate::config::{Configuration, Java, Overrides};
use crate::i18n;
use crate::java::Mismatch;
use crate::jvm::{Crowd, JvmSettings, Settings};
use crate::library::{Contents, Draft, Layout, Revision, Store, Target};
use crate::play::{Games, Gate, Session, Share};
use crate::queue::{
    Cancel, Limits, Priority, Queue, Reply, Request, Run, Spawn, Stop, Subscriber, reply,
};
use crate::runs::{End, Run as GameRun, Runs};
use crate::tasks::{Activity, Board, Control, Play, State, Task, TaskId, Work};
use crate::versions::Catalog;
use crate::{Instance, Progress};
use std::cmp::Reverse;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use access::Access;
pub use access::{AccessRequest, ClientId, Permission, RequestId};
use recording::Recording;
pub use window::{
    AccountQuestion, CatalogFilter, CloseAnswer, Done, Field, JavaAnswer, JavaField, JvmField,
    LeaveAnswer, Order, Turn, VersionFilter, View, WindowAction, WindowArea,
};

pub trait Providers: Send + Sync {
    /// Reads from a server and writes nothing.
    fn search(&self, source: Source, query: &Query) -> Result<Page, SourceError>;
}

pub trait Versions: Send + Sync {
    fn listed(&self, id: &str) -> bool;
    fn load(&self, cancel: &Cancel) -> Result<Catalog, String>;
    fn check(&self, id: &str, cancel: &Cancel) -> Result<(), String>;

    /// The Java that Minecraft asks for, if its metadata is on the disk.
    fn needed_java(&self, _id: &str) -> Option<u8> {
        None
    }

    /// The Temurin versions that can be installed, newest first.
    fn java(&self, _: &Cancel) -> Result<Vec<String>, String> {
        Err(i18n::UNAVAILABLE.into())
    }

    /// Runs the executable to ask for its version.
    fn check_java(&self, _path: &str) -> Result<(), String> {
        Err(i18n::UNAVAILABLE.into())
    }
}

/// Protected data. Read only after authorization.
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
    pub read: bool,
    pub edit: bool,
    /// Does not extend access to the created instance.
    pub create: bool,
    pub delete: bool,
    /// Lets Play and creation move the window's selection too.
    pub select: bool,
    /// Manages the accounts, together with access to every instance.
    pub accounts: bool,
    /// Changes Java, memory and JVM options, which can run other code on the PC. Creating or editing
    /// an instance with them needs it too, and the defaults also need every instance.
    pub java: bool,
    /// Lets it use the screen, filters and forms, and move or close the window.
    pub window: bool,
    pub instances: Instances,
}

#[derive(Clone, Debug, PartialEq, Eq)]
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
    /// Everything. Only `Coordinator::owner` can also decide the permissions of others.
    pub fn owner() -> Self {
        Self {
            search: true,
            versions: true,
            play: true,
            read: true,
            edit: true,
            create: true,
            delete: true,
            select: true,
            accounts: true,
            java: true,
            window: true,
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

    /// One change can reach any instance.
    fn manages_accounts(&self) -> bool {
        self.accounts && self.instances == Instances::All
    }

    /// The defaults reach every instance that follows them.
    fn edits_settings(&self) -> bool {
        self.java && self.instances == Instances::All
    }

    fn covers(&self, work: &Work) -> bool {
        match work {
            Work::Search { scope, .. } => self.allows(*scope),
            Work::LoadVersions | Work::CheckVersion(_) | Work::LoadJava => self.versions,
            Work::LoadLibrary(scope) => {
                self.read
                    && match scope {
                        Instances::All => self.instances == Instances::All,
                        Instances::Only(ids) => ids.iter().all(|id| self.instance(*id)),
                    }
            }
            Work::CreateInstance => self.create,
            Work::EditInstance(id) => self.edit && self.instance(*id),
            Work::SelectInstance(id) => self.select && self.instance(*id),
            Work::ResolveInstance(id) => self.play && self.instance(*id),
            Work::DeleteInstance { instance, .. } | Work::CheckContents(instance) => {
                self.delete && self.instance(*instance)
            }
            Work::OpenFolder(id) => self.window && self.instance(*id),
            Work::OpenLibraryFolder => self.window && self.instances == Instances::All,
            Work::KeepLayout => self.window,
            Work::ChangeAccount(_) => self.manages_accounts(),
            Work::EditSettings => self.edits_settings(),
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttemptId(u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Search {
    pub sources: Sources,
    pub query: Query,
    pub scope: Scope,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Denied,
    Busy,
    MissingProject,
    Cyclic,
    SamePlay,
    /// Playing needs `Client::accept_memory` first.
    Memory(Crowd),
    /// The instance is being prepared or played, so it cannot change.
    InUse,
    /// The change would reach the instance being prepared or played.
    AccountInUse,
    MissingAccount,
    /// Nothing can be created before the first account.
    NoAccount,
    Closing,
    MissingRequest,
    OwnerAccess,
    WindowRequired,
    /// Someone else started the form.
    FormInUse,
    /// The same control is hidden or disabled now.
    Unavailable,
    NotListed,
    InvalidArea,
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::Denied => i18n::ACTION_DENIED,
            Self::Busy => i18n::QUEUE_FULL,
            Self::MissingProject => i18n::INSTANCE_MISSING,
            Self::Cyclic => i18n::CYCLIC_WORK,
            Self::SamePlay => i18n::SAME_PLAY,
            Self::Memory(_) => i18n::MEMORY_SHORT,
            Self::InUse => i18n::INSTANCE_IN_USE,
            Self::AccountInUse => i18n::ACCOUNT_IN_USE,
            Self::MissingAccount => i18n::ACCOUNT_MISSING,
            Self::NoAccount => i18n::NO_ACCOUNT,
            Self::Closing => i18n::CLOSING,
            Self::MissingRequest => i18n::MISSING_REQUEST,
            Self::OwnerAccess => i18n::OWNER_ACCESS,
            Self::WindowRequired => i18n::WINDOW_REQUIRED,
            Self::FormInUse => i18n::FORM_IN_USE,
            Self::Unavailable => i18n::UNAVAILABLE,
            Self::NotListed => i18n::NOT_LISTED,
            Self::InvalidArea => i18n::INVALID_AREA,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Succeeded,
    Partial,
    Failed,
    Canceled,
}

pub type SourceResult = Result<Page, SourceError>;

#[derive(Debug, PartialEq, Eq)]
pub struct Report {
    pub attempt: AttemptId,
    pub caller: String,
    pub search: Search,
    pub results: Vec<(Source, SourceResult)>,
    pub outcome: Outcome,
}

#[derive(Clone)]
enum Value {
    Search(SourceResult),
    Versions(Arc<Catalog>),
    Java(Vec<String>),
    Instances(Vec<Instance>),
    Instance(Box<Instance>),
    Created(i64),
    Contents(Contents),
    Done,
}

impl Value {
    fn instance(self) -> Option<Instance> {
        match self {
            Self::Instance(item) => Some(*item),
            _ => None,
        }
    }
}

/// Current contents of the library.
struct Loaded {
    items: Vec<Instance>,
    roster: Roster,
    defaults: JvmSettings,
    layout: Layout,
    /// Of every instance, in the order they were recorded.
    runs: Vec<GameRun>,
}

struct Inner {
    providers: Arc<dyn Providers>,
    versions: Arc<dyn Versions>,
    projects: Box<dyn Projects>,
    store: Box<dyn Store>,
    games: Box<dyn Games>,
    /// The instances being prepared or played, with the maximum memory of each.
    playing: Mutex<Vec<(i64, u32)>>,
    /// The user already accepted that memory may run short, in this process.
    crowded: AtomicBool,
    queue: Queue<Value>,
    /// One slot of its own, so slow network work never delays a save.
    library: Queue<Value>,
    /// The library file is locked, so nothing else can change it.
    loaded: Mutex<Option<Loaded>>,
    created: Mutex<HashMap<(String, String), (Draft, i64)>>,
    attempts: AtomicU64,
    /// For clients and their requests.
    ids: AtomicU64,
    clients: Mutex<Vec<Weak<Access>>>,
    board: Board,
    window: OnceLock<window::Port>,
    closing: AtomicBool,
}

#[derive(Clone)]
pub struct Coordinator(Arc<Inner>);

impl Coordinator {
    pub fn new(
        providers: impl Providers + 'static,
        versions: impl Versions + 'static,
        projects: impl Projects + 'static,
        store: impl Store + 'static,
        games: impl Games + 'static,
        limits: Limits,
        spawn: Spawn,
    ) -> Self {
        let spawn = Arc::new(spawn);
        let lane = |running| {
            let spawn = spawn.clone();
            Queue::new(
                Limits { running, ..limits },
                Box::new(move |job| spawn(job)),
            )
        };
        Self(Arc::new(Inner {
            providers: Arc::new(providers),
            versions: Arc::new(versions),
            projects: Box::new(projects),
            store: Box::new(store),
            games: Box::new(games),
            playing: Mutex::default(),
            crowded: AtomicBool::new(false),
            queue: lane(limits.running),
            library: lane(1),
            loaded: Mutex::default(),
            created: Mutex::default(),
            attempts: AtomicU64::new(0),
            ids: AtomicU64::new(0),
            clients: Mutex::default(),
            board: Board::default(),
            window: OnceLock::new(),
            closing: AtomicBool::new(false),
        }))
    }

    pub fn activity(&self) -> Activity {
        self.0.board.activity()
    }

    /// Refuses new work and cancels everything except library work and open games.
    pub fn close(&self) {
        self.0.closing.store(true, Ordering::SeqCst);
        for task in self.0.board.active() {
            self.0.cancel(task, self.0.board.control(task, |_| true));
        }
    }

    /// Accepts work again after `close`.
    pub fn reopen(&self) {
        self.0.closing.store(false, Ordering::SeqCst);
    }

    /// After `close`: true once nothing is writing. Requests still waiting for a server are
    /// reported as canceled and may be abandoned.
    pub fn stopped(&self) -> bool {
        let Inner {
            board,
            queue,
            library,
            ..
        } = &*self.0;
        if board.activity().library || library.busy(0) || queue.busy(board.play_waits()) {
            return false;
        }
        if board.activity().other {
            board.active().into_iter().for_each(|id| board.cancel(id));
        }
        true
    }
}

impl Inner {
    fn open(&self) -> Result<(), Refusal> {
        match self.closing.load(Ordering::SeqCst) {
            true => Err(Refusal::Closing),
            false => Ok(()),
        }
    }

    fn cancel(&self, task: TaskId, control: Control) -> bool {
        match control {
            Control::None => false,
            Control::Play(gate) => gate.cancel(),
            Control::Queue => self.queue.cancel(task),
        }
    }

    fn hold(&self, task: TaskId, change: fn(&Gate) -> bool, control: Control) -> bool {
        let Control::Play(gate) = control else {
            return false;
        };
        let changed = change(&gate);
        if changed {
            self.board.settle(task, &gate);
        }
        changed
    }

    fn in_use(&self, instance: i64) -> bool {
        let playing = self.playing.lock().unwrap();
        playing.iter().any(|(id, _)| *id == instance)
    }

    fn attempt(&self) -> AttemptId {
        AttemptId(self.attempts.fetch_add(1, Ordering::Relaxed) + 1)
    }

    fn change<T>(&self, change: impl FnOnce(&mut Vec<Instance>) -> T) -> Result<T, Stop> {
        match &mut *self.loaded.lock().unwrap() {
            Some(loaded) => Ok(change(&mut loaded.items)),
            None => Err(Stop::Failed(i18n::LIBRARY_CLOSED.into())),
        }
    }

    fn replace(&self, item: &Instance) -> Result<(), Stop> {
        self.change(|items| {
            if let Some(old) = items.iter_mut().find(|old| old.id == item.id) {
                *old = item.clone();
            }
        })
    }

    fn defaults(&self) -> Result<JvmSettings, Stop> {
        let loaded = self.loaded.lock().unwrap();
        let loaded = loaded.as_ref();
        loaded
            .map(|loaded| loaded.defaults.clone())
            .ok_or_else(|| Stop::Failed(i18n::LIBRARY_CLOSED.into()))
    }

    fn accounts(&self) -> Result<Accounts, Stop> {
        let loaded = self.loaded.lock().unwrap();
        let loaded = loaded.as_ref();
        loaded
            .map(|loaded| loaded.roster.view(&loaded.items))
            .ok_or_else(|| Stop::Failed(i18n::LIBRARY_CLOSED.into()))
    }

    fn reaches_game(&self, accounts: &Accounts, change: &AccountChange) -> bool {
        let affected = accounts.affected(change);
        affected.into_iter().any(|id| self.in_use(id))
    }

    /// A client chooses only among the accounts it can see. Another one looks missing.
    fn may_choose(&self, access: &Access, instance: Option<i64>, draft: &Draft) -> bool {
        let grants = access.rights().grants.clone();
        let loaded = self.loaded.lock().unwrap();
        let Some(Loaded { items, roster, .. }) = &*loaded else {
            return true;
        };
        if grants.instances == Instances::All || instance.is_none() && draft.account.is_none() {
            return true;
        }
        let account = |choice| roster.resolve(choice).map(|(id, _)| *id);
        let chosen = account(draft.account);
        items
            .iter()
            .filter(|item| grants.instance(item.id))
            .any(|item| {
                Some(item.id) == instance && item.account == draft.account
                    || chosen.is_some() && account(item.account) == chosen
            })
    }

    /// A draft that changes Java, memory or JVM options needs the permission for them. One made from an
    /// older version passes here, because the store refuses it as stale.
    fn may_set_java(&self, access: &Access, target: Option<Target>, draft: &Draft) -> bool {
        if access.rights().grants.java {
            return true;
        }
        let own = &draft.config.overrides;
        let Some(target) = target else {
            return *own == Overrides::default();
        };
        let loaded = self.loaded.lock().unwrap();
        let mut items = loaded.iter().flat_map(|loaded| &loaded.items);
        items
            .find(|item| item.id == target.instance)
            .is_none_or(|item| item.revision() != target.revision || item.config.overrides == *own)
    }

    /// Checks a new choice of Java. The caller already has the permission to make it.
    fn settle_java(&self, old: Option<&Configuration>, draft: &mut Draft) -> Result<(), Stop> {
        let new = &mut draft.config;
        let old = old.map(|old| (&old.minecraft, &old.overrides));
        let kept = old.filter(|(minecraft, own)| {
            **minecraft == new.minecraft && own.java == new.overrides.java
        });
        new.overrides.java_accepted = kept.and_then(|(_, own)| own.java_accepted);
        if old.is_some_and(|(_, own)| own.java == new.overrides.java) {
            return Ok(());
        }
        if let Some(java) = new.overrides.own_java() {
            java.check().map_err(str::to_string)?;
            if let Java::Local(path) = java {
                self.versions.check_java(path)?;
            }
        }
        Ok(())
    }

    fn select_loaded(&self, id: i64) -> Result<(), Stop> {
        self.change(|items| items.sort_by_key(|item| (item.id != id, Reverse(item.id))))
    }
}

/// Ends the shown Play even if its thread is lost.
struct Shown {
    board: Board,
    attempt: AttemptId,
}

impl Drop for Shown {
    fn drop(&mut self) {
        let lost = Progress::Failed(i18n::SETUP_INTERRUPTED.into());
        self.board.play_progress(self.attempt, lost);
    }
}

/// Keeps an instance in use until it is dropped.
struct Playing {
    inner: Arc<Inner>,
    instance: i64,
}

impl Playing {
    fn claim(
        inner: &Arc<Inner>,
        instance: i64,
        max_mib: u32,
        accepted: bool,
    ) -> Result<Self, Refusal> {
        let mut playing = inner.playing.lock().unwrap();
        if playing.iter().any(|(id, _)| *id == instance) {
            return Err(Refusal::SamePlay);
        }
        let active: Vec<_> = playing.iter().map(|(_, max)| *max).collect();
        let asks = !accepted && !active.is_empty();
        if asks && let Some(crowd) = Crowd::check(&active, max_mib, inner.games.memory_mib()) {
            return Err(Refusal::Memory(crowd));
        }
        playing.push((instance, max_mib));
        Ok(Self {
            inner: inner.clone(),
            instance,
        })
    }
}

impl Drop for Playing {
    fn drop(&mut self) {
        let mut playing = self.inner.playing.lock().unwrap();
        playing.retain(|(id, _)| *id != self.instance);
    }
}

#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
    access: Arc<Access>,
}

impl Client {
    /// Checks the permission and starts the work in one step, so a revocation comes before
    /// or after both.
    fn admit<T>(
        &self,
        allowed: impl FnOnce(&Grants) -> bool,
        start: impl FnOnce() -> Result<T, Refusal>,
    ) -> Result<T, Refusal> {
        let rights = self.access.rights();
        if !allowed(&rights.grants) {
            return Err(Refusal::Denied);
        }
        self.inner.open()?;
        let started = start();
        drop(rights);
        self.inner.queue.start();
        self.inner.library.start();
        started
    }

    pub fn submit(
        &self,
        mut search: Search,
        priority: Priority,
    ) -> Result<(Attempt, Vec<Part>), Refusal> {
        let scope = search.scope;
        let sources = search.sources.list();
        let room = self.admit(
            |grants| grants.allows(scope),
            || self.inner.queue.reserve(sources.len()),
        )?;
        if let Scope::Instance(instance) = search.scope {
            let context = self
                .inner
                .projects
                .search_context(instance)
                .ok_or(Refusal::MissingProject)?;
            search.query.version = Some(context.minecraft);
            search.query.loader = context.loader;
        }
        let id = self.inner.attempt();
        let shared = Arc::new(Shared {
            id,
            caller: self.access.caller.clone(),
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
            let (inner, access) = (self.inner.clone(), self.access.clone());
            let shared = shared.clone();
            let providers = self.inner.providers.clone();
            batch.push(Request {
                key: None,
                support: false,
                priority,
                after: vec![],
                run: Box::new(move |cancel| {
                    let result = cancel.waiting(|| providers.search(source, &query));
                    Ok(Value::Search(result))
                }),
                subscribe: Box::new(move || Subscriber {
                    task: inner.board.start(
                        access.id,
                        &access.caller,
                        work,
                        Some(id),
                        State::Queued,
                        Control::Queue,
                    ),
                    notify: Box::new(move |task, value| {
                        let _rights = access.rights();
                        let mut result = match value {
                            Ok(Value::Search(result)) => result,
                            Err(Stop::Canceled) => Err(SourceError::Canceled),
                            _ => Err(SourceError::Interrupted),
                        };
                        let ended = task.finish(match &result {
                            Ok(_) => State::Succeeded,
                            Err(SourceError::Canceled) => State::Canceled,
                            Err(e) => State::Failed(e.message().into()),
                        });
                        if !ended {
                            result = Err(SourceError::Canceled);
                        }
                        shared.finish(slot, source, result.clone());
                        answer.send(result);
                    }),
                }),
            });
        }
        self.admit(
            |grants| grants.allows(scope),
            || self.inner.queue.submit(batch, Some(room)),
        )?;
        Ok((Attempt(shared), parts))
    }

    pub fn load_versions(&self, priority: Priority) -> Result<Pending<Arc<Catalog>>, Refusal> {
        let (request, reply) = self.load_request(priority, |value| match value {
            Value::Versions(catalog) => Some(catalog),
            _ => None,
        });
        self.enqueue(vec![request], reply)
    }

    pub fn check_version(&self, id: &str, priority: Priority) -> Result<Pending<()>, Refusal> {
        let work = Work::CheckVersion(id.into());
        if !self.access.rights().grants.covers(&work) {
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
            Box::new(move |cancel| {
                versions.check(&id, cancel)?;
                Ok(Value::Done)
            }),
            |value| matches!(value, Value::Done).then_some(()),
        );
        check.after = (0..batch.len()).collect();
        batch.push(check);
        self.enqueue(batch, reply)
    }

    /// The Temurin versions that can be installed, newest first.
    pub fn load_java(&self, priority: Priority) -> Result<Pending<Vec<String>>, Refusal> {
        let versions = self.inner.versions.clone();
        let (request, reply) = self.request(
            Work::LoadJava,
            priority,
            Box::new(move |cancel| Ok(Value::Java(versions.java(cancel)?))),
            |value| match value {
                Value::Java(list) => Some(list),
                _ => None,
            },
        );
        self.enqueue(vec![request], reply)
    }

    /// The Java that a Minecraft version asks for. `None` until its metadata was read once.
    pub fn needed_java(&self, id: &str) -> Option<u8> {
        let allowed = self.access.rights().grants.versions;
        allowed.then(|| self.inner.versions.needed_java(id))?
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
            Box::new(move |cancel| Ok(Value::Versions(Arc::new(versions.load(cancel)?)))),
            pick,
        )
    }

    fn request<T: Send + 'static>(
        &self,
        work: Work,
        priority: Priority,
        run: Run<Value>,
        pick: fn(Value) -> Option<T>,
    ) -> (Request<Value>, Reply<Result<T, Stop>>) {
        let (answer, reply) = reply();
        let (inner, access) = (self.inner.clone(), self.access.clone());
        let control = if work.library() {
            Control::None
        } else {
            Control::Queue
        };
        let request = Request {
            key: Some(work.clone()),
            support: false,
            priority,
            after: vec![],
            run,
            subscribe: Box::new(move || Subscriber {
                task: inner.board.start(
                    access.id,
                    &access.caller,
                    work,
                    None,
                    State::Queued,
                    control,
                ),
                notify: Box::new(move |task, value| {
                    let _rights = access.rights();
                    let mut result = value.and_then(|value| {
                        pick(value).ok_or_else(|| Stop::Failed(i18n::TASK_INTERRUPTED.into()))
                    });
                    let ended = task.finish(match &result {
                        Ok(_) => State::Succeeded,
                        Err(Stop::Canceled) => State::Canceled,
                        Err(stop) => State::Failed(stop.clone().message()),
                    });
                    if !ended {
                        result = Err(Stop::Canceled);
                    }
                    answer.send(result);
                }),
            }),
        };
        (request, reply)
    }

    fn enqueue<T>(
        &self,
        batch: Vec<Request<Value>>,
        reply: Reply<Result<T, Stop>>,
    ) -> Result<Pending<T>, Refusal> {
        let works: Vec<_> = batch.iter().map(|r| r.key.clone()).collect();
        self.admit(
            |grants| {
                works
                    .iter()
                    .all(|w| w.as_ref().is_some_and(|w| grants.covers(w)))
            },
            || submit(&self.inner.queue, batch, reply),
        )
    }

    /// Reads only the instances this client may read.
    pub fn load_library(&self) -> Result<Pending<Vec<Instance>>, Refusal> {
        let scope = self.access.rights().grants.instances.clone();
        self.library_work(
            Work::LoadLibrary(scope.clone()),
            move |inner| {
                let items = match scope {
                    Instances::All => {
                        let items = inner.store.load(None)?;
                        let roster = inner.store.accounts()?;
                        let defaults = inner.store.defaults()?;
                        let layout = inner.store.layout()?;
                        // Later ones would miss what a game saves meanwhile.
                        let first = inner.loaded.lock().unwrap().is_none();
                        let runs = first.then(|| inner.store.runs()).transpose()?;
                        let mut loaded = inner.loaded.lock().unwrap();
                        let kept = loaded.take().map(|loaded| loaded.runs);
                        *loaded = Some(Loaded {
                            items: items.clone(),
                            roster,
                            defaults,
                            layout,
                            runs: kept.or(runs).unwrap_or_default(),
                        });
                        items
                    }
                    Instances::Only(ids) => {
                        inner.change(|_| ())?;
                        inner.store.load(Some(&ids))?
                    }
                };
                Ok(Value::Instances(items))
            },
            |value| match value {
                Value::Instances(items) => Some(items),
                _ => None,
            },
        )
    }

    /// The loaded library, without a database read. Only for clients that may read all of it.
    pub fn library(&self) -> Option<Vec<Instance>> {
        let rights = self.access.rights();
        if !rights.grants.covers(&Work::LoadLibrary(Instances::All)) {
            return None;
        }
        let loaded = self.inner.loaded.lock().unwrap();
        loaded.as_ref().map(|loaded| loaded.items.clone())
    }

    /// When an instance was played. `None` if this client may not read it.
    pub fn runs(&self, instance: i64) -> Option<Runs> {
        let rights = self.access.rights();
        let allowed = rights.grants.read && rights.grants.instance(instance);
        allowed.then(|| self.inner.runs(instance))?
    }

    /// Without access to every instance, only the accounts that its instances use.
    pub fn accounts(&self) -> Option<Accounts> {
        let rights = self.access.rights();
        let grants = &rights.grants;
        if !grants.read {
            return None;
        }
        let loaded = self.inner.loaded.lock().unwrap();
        let Loaded { items, roster, .. } = loaded.as_ref()?;
        if grants.instances == Instances::All {
            return Some(roster.view(items));
        }
        let theirs = items.iter().filter(|item| grants.instance(item.id));
        let theirs: Vec<_> = theirs.cloned().collect();
        Some(roster.view(&theirs).only_used())
    }

    /// The first account becomes the default.
    pub fn create_account(&self, name: &str) -> Result<Pending<()>, Refusal> {
        self.account_work(AccountChange::Create(name.into()), None)
    }

    /// `seen` is the revision of the accounts that the choice was made with.
    pub fn change_account(
        &self,
        change: AccountChange,
        seen: Revision,
    ) -> Result<Pending<()>, Refusal> {
        self.account_work(change, Some(seen))
    }

    fn account_work(
        &self,
        change: AccountChange,
        seen: Option<Revision>,
    ) -> Result<Pending<()>, Refusal> {
        let work = Work::ChangeAccount(change.clone());
        let allowed = self.access.rights().grants.covers(&work);
        if allowed
            && let Ok(accounts) = self.inner.accounts()
            && self.inner.reaches_game(&accounts, &change)
        {
            return Err(Refusal::AccountInUse);
        }
        self.library_work(
            work,
            move |inner| {
                let accounts = inner.accounts()?;
                if seen.is_some_and(|seen| seen != accounts.revision) {
                    return Err(Stop::Failed(i18n::STALE_ACCOUNTS.into()));
                }
                // Play may have started while this waited.
                if inner.reaches_game(&accounts, &change) {
                    return Err(Stop::Failed(i18n::ACCOUNT_IN_USE.into()));
                }
                let (items, roster) = inner.store.change_accounts(&change)?;
                if let Some(loaded) = &mut *inner.loaded.lock().unwrap() {
                    (loaded.items, loaded.roster) = (items, roster);
                }
                inner.announce_instances(&accounts.affected(&change));
                Ok(Value::Done)
            },
            |value| matches!(value, Value::Done).then_some(()),
        )
    }

    /// The defaults, naming only the instances this client may use.
    pub fn settings(&self) -> Option<Settings> {
        let rights = self.access.rights();
        let grants = &rights.grants;
        if !grants.read {
            return None;
        }
        let loaded = self.inner.loaded.lock().unwrap();
        let Loaded {
            items, defaults, ..
        } = loaded.as_ref()?;
        Some(defaults.view(items.iter().filter(|item| grants.instance(item.id))))
    }

    /// `seen` is the revision of the defaults that the change was made from. A game being
    /// prepared or played keeps the values it started with.
    pub fn edit_settings(
        &self,
        values: JvmSettings,
        seen: Revision,
    ) -> Result<Pending<()>, Refusal> {
        self.library_work(
            Work::EditSettings,
            move |inner| {
                let current = inner.defaults()?;
                if Revision::of(&current) != seen {
                    return Err(Stop::Failed(i18n::STALE_SETTINGS.into()));
                }
                values.validate().map_err(str::to_string)?;
                inner.store.edit_defaults(&values)?;
                if let Some(loaded) = &mut *inner.loaded.lock().unwrap() {
                    loaded.defaults = values;
                }
                inner.announce_settings();
                Ok(Value::Done)
            },
            |value| matches!(value, Value::Done).then_some(()),
        )
    }

    /// Repeating a request with the same key returns the first instance.
    pub fn create_instance(&self, key: &str, draft: Draft) -> Result<Pending<i64>, Refusal> {
        if !self.inner.may_set_java(&self.access, None, &draft) {
            return Err(Refusal::Denied);
        }
        let key = (self.access.caller.clone(), key.to_owned());
        let access = self.access.clone();
        self.library_work(
            Work::CreateInstance,
            move |inner| {
                inner.change(|_| ())?;
                let mut created = inner.created.lock().unwrap();
                if let Some((first, id)) = created.get(&key) {
                    if *first != draft {
                        return Err(Stop::Failed(i18n::REUSED_REQUEST.into()));
                    }
                    return Ok(Value::Created(*id));
                }
                // The permission may have been revoked while this waited.
                if !inner.may_set_java(&access, None, &draft) {
                    return Err(Stop::Failed(i18n::ACTION_DENIED.into()));
                }
                if !inner.may_choose(&access, None, &draft) {
                    return Err(Stop::Failed(i18n::ACCOUNT_MISSING.into()));
                }
                let mut checked = draft.clone();
                inner.settle_java(None, &mut checked)?;
                let select = access.rights().grants.select;
                let item = inner.store.create(&checked, select)?;
                let id = item.id;
                created.insert(key, (draft, id));
                inner.change(|items| {
                    let at = items.len().min(1);
                    items.insert(at, item);
                })?;
                if select {
                    inner.select_loaded(id)?;
                }
                Ok(Value::Created(id))
            },
            |value| match value {
                Value::Created(id) => Some(id),
                _ => None,
            },
        )
    }

    /// Never changes the selection. Refused while the instance is prepared or played.
    pub fn edit_instance(
        &self,
        target: Target,
        mut draft: Draft,
    ) -> Result<Pending<Instance>, Refusal> {
        let work = Work::EditInstance(target.instance);
        let allowed = self.access.rights().grants.covers(&work);
        if allowed && self.inner.in_use(target.instance) {
            return Err(Refusal::InUse);
        }
        if !self.inner.may_set_java(&self.access, Some(target), &draft) {
            return Err(Refusal::Denied);
        }
        let access = self.access.clone();
        self.library_work(
            work,
            move |inner| {
                inner.change(|_| ())?;
                // Play may have started while this waited.
                if inner.in_use(target.instance) {
                    return Err(Stop::Failed(i18n::INSTANCE_IN_USE.into()));
                }
                if !inner.may_set_java(&access, Some(target), &draft) {
                    return Err(Stop::Failed(i18n::ACTION_DENIED.into()));
                }
                if !inner.may_choose(&access, Some(target.instance), &draft) {
                    return Err(Stop::Failed(i18n::ACCOUNT_MISSING.into()));
                }
                let old = inner.change(|items| {
                    let old = items.iter().find(|old| old.id == target.instance);
                    old.map(|old| (old.revision(), old.config.clone()))
                })?;
                // The store refuses a stale draft, so nothing is run for it.
                match old {
                    Some((revision, old)) if revision == target.revision => {
                        inner.settle_java(Some(&old), &mut draft)?;
                    }
                    Some(_) => return Err(Stop::Stale),
                    None => {}
                }
                let item = inner.store.edit(target, &draft)?;
                inner.replace(&item)?;
                Ok(Value::Instance(Box::new(item)))
            },
            Value::instance,
        )
    }

    /// What deleting it would take.
    pub fn instance_contents(&self, id: i64) -> Result<Pending<Contents>, Refusal> {
        self.library_work(
            Work::CheckContents(id),
            move |inner| Ok(Value::Contents(inner.store.contents(id)?)),
            |value| match value {
                Value::Contents(contents) => Some(contents),
                _ => None,
            },
        )
    }

    /// Sends its folder to the Recycle Bin. Refused while the instance is prepared or played.
    /// The newest one left takes its selection.
    pub fn delete_instance(&self, target: Target) -> Result<Pending<()>, Refusal> {
        let instance = target.instance;
        let work = |name| Work::DeleteInstance { instance, name };
        if !self.access.rights().grants.covers(&work(String::new())) {
            return Err(Refusal::Denied);
        }
        if self.inner.in_use(instance) {
            return Err(Refusal::InUse);
        }
        let name = {
            let loaded = self.inner.loaded.lock().unwrap();
            let mut items = loaded.iter().flat_map(|loaded| &loaded.items);
            let item = items.find(|item| item.id == instance);
            item.ok_or(Refusal::MissingProject)?.name.clone()
        };
        self.library_work(
            work(name),
            move |inner| {
                // A Play that starts from here on waits for this, and finds it gone.
                if inner.in_use(instance) {
                    return Err(Stop::Failed(i18n::INSTANCE_IN_USE.into()));
                }
                inner.store.delete(target)?;
                inner.change(|items| items.retain(|item| item.id != instance))?;
                if let Some(loaded) = &mut *inner.loaded.lock().unwrap() {
                    loaded.runs.retain(|run| run.instance != instance);
                }
                inner.announce_instances(&[instance]);
                Ok(Value::Done)
            },
            |value| matches!(value, Value::Done).then_some(()),
        )
    }

    /// Shows the folder to the user, and tells nothing about it to this client.
    pub fn open_folder(&self, id: i64) -> Result<Pending<()>, Refusal> {
        self.library_work(
            Work::OpenFolder(id),
            move |inner| {
                inner.store.open_folder(id)?;
                Ok(Value::Done)
            },
            |value| matches!(value, Value::Done).then_some(()),
        )
    }

    /// Works before the library opens, when a person has to look at its files.
    pub fn open_library_folder(&self) -> Result<Pending<()>, Refusal> {
        self.library_work(
            Work::OpenLibraryFolder,
            |inner| {
                inner.store.open_library_folder()?;
                Ok(Value::Done)
            },
            |value| matches!(value, Value::Done).then_some(()),
        )
    }

    /// How the library was last shown. Only for clients of the window.
    pub fn layout(&self) -> Option<Layout> {
        let window = self.access.rights().grants.window;
        let loaded = self.inner.loaded.lock().unwrap();
        let loaded = loaded.as_ref().filter(|_| window);
        loaded.map(|loaded| loaded.layout)
    }

    pub fn keep_layout(&self, layout: Layout) -> Result<Pending<()>, Refusal> {
        self.library_work(
            Work::KeepLayout,
            move |inner| {
                inner.store.keep_layout(layout)?;
                if let Some(loaded) = &mut *inner.loaded.lock().unwrap() {
                    loaded.layout = layout;
                }
                Ok(Value::Done)
            },
            |value| matches!(value, Value::Done).then_some(()),
        )
    }

    pub fn select_instance(&self, id: i64) -> Result<Pending<()>, Refusal> {
        self.library_work(
            Work::SelectInstance(id),
            move |inner| {
                inner.change(|_| ())?;
                inner.store.select(id)?;
                inner.select_loaded(id)?;
                Ok(Value::Done)
            },
            |value| matches!(value, Value::Done).then_some(()),
        )
    }

    /// Returns the exact instance to play, or fails if it changed.
    pub fn resolve_instance(&self, target: Target) -> Result<Pending<Instance>, Refusal> {
        self.resolve(target, None)
    }

    fn resolve(
        &self,
        target: Target,
        accepted: Option<Mismatch>,
    ) -> Result<Pending<Instance>, Refusal> {
        let access = self.access.clone();
        self.library_work(
            Work::ResolveInstance(target.instance),
            move |inner| {
                inner.change(|_| ())?;
                let Grants {
                    select, edit, java, ..
                } = access.rights().grants;
                let mut item = inner.store.resolve(target, select)?;
                let own = &mut item.config.overrides;
                if accepted.is_some() && own.java.is_some() && own.java_accepted != accepted {
                    own.java_accepted = accepted;
                    // Without these permissions it counts only for this Play.
                    if edit && java {
                        let draft = Draft {
                            name: item.name.clone(),
                            account: item.account,
                            place: None,
                            config: item.config.clone(),
                        };
                        item = inner.store.edit(target, &draft)?;
                        inner.replace(&item)?;
                    }
                }
                if select {
                    inner.select_loaded(item.id)?;
                }
                Ok(Value::Instance(Box::new(item)))
            },
            Value::instance,
        )
    }

    fn library_work<T: Send + 'static>(
        &self,
        work: Work,
        run: impl FnOnce(&Inner) -> Result<Value, Stop> + Send + 'static,
        pick: fn(Value) -> Option<T>,
    ) -> Result<Pending<T>, Refusal> {
        let inner = self.inner.clone();
        let run = Box::new(move |_: &Cancel| run(&inner));
        let (mut request, reply) = self.request(work.clone(), Priority::Explicit, run, pick);
        request.key = None;
        self.admit(
            |grants| grants.covers(&work),
            || submit(&self.inner.library, vec![request], reply),
        )
    }

    /// Prepares the instance, opens the game and waits for it on a separate thread.
    /// The last report is always `Finished`, `Canceled`, `AskJava` or `Failed`, except that
    /// nothing is reported after the permission is revoked with the game open.
    pub fn play(
        &self,
        target: Target,
        report: impl Fn(Progress) + Send + Sync + 'static,
    ) -> Result<TaskId, Refusal> {
        self.play_with(target, None, report)
    }

    /// Plays after `AskJava`. It asks again if the difference is not `accepted`. The answer is
    /// kept in the instance when this client may also change its Java.
    pub fn play_anyway(
        &self,
        target: Target,
        accepted: Mismatch,
        report: impl Fn(Progress) + Send + Sync + 'static,
    ) -> Result<TaskId, Refusal> {
        self.play_with(target, Some(accepted), report)
    }

    /// From now on this client plays even if memory may run short. The answer of the user lasts
    /// as long as the process.
    pub fn accept_memory(&self) -> Result<(), Refusal> {
        self.admit(
            |grants| grants.play,
            || {
                self.crowded().store(true, Ordering::SeqCst);
                Ok(())
            },
        )
    }

    fn crowded(&self) -> &AtomicBool {
        match self.access.owner {
            true => &self.inner.crowded,
            false => &self.access.crowded,
        }
    }

    fn play_with(
        &self,
        target: Target,
        accepted: Option<Mismatch>,
        report: impl Fn(Progress) + Send + Sync + 'static,
    ) -> Result<TaskId, Refusal> {
        let instance = target.instance;
        self.admit(
            |grants| grants.play && grants.instance(instance),
            || self.start_play(target, accepted, report),
        )
    }

    fn start_play(
        &self,
        target: Target,
        accepted: Option<Mismatch>,
        report: impl Fn(Progress) + Send + Sync + 'static,
    ) -> Result<TaskId, Refusal> {
        let instance = target.instance;
        let (name, defaults, max_mib, mods) = {
            let loaded = self.inner.loaded.lock().unwrap();
            let loaded = loaded.as_ref().ok_or(Refusal::MissingProject)?;
            let item = loaded.items.iter().find(|item| item.id == instance);
            let item = item.ok_or(Refusal::MissingProject)?;
            let memory = loaded.defaults.with(&item.config.overrides).memory;
            let mods = item.config.preset.is_some();
            let name = item.name.clone();
            (name, loaded.defaults.clone(), memory.max_mib, mods)
        };
        let accepts = self.crowded().load(Ordering::SeqCst);
        let playing = Playing::claim(&self.inner, instance, max_mib, accepts)?;
        let attempt = self.inner.attempt();
        let gate = Arc::new(Gate::default());
        let setup = self.inner.board.start(
            self.access.id,
            &self.access.caller,
            Work::Prepare {
                instance,
                name: name.clone(),
            },
            Some(attempt),
            State::Running,
            Control::Play(gate.clone()),
        );
        let task = setup.id();
        let board = self.inner.board.clone();
        let play = Play {
            attempt,
            instance,
            task,
            progress: Progress::Preparing(i18n::PREPARING_FILES, 0, 0),
            unrecorded: None,
            ended: None,
        };
        let work = Work::Game {
            instance,
            name: name.clone(),
        };
        board.play(self.access.id, play, work, gate.clone());
        // `close` may have run since the check above.
        if self.inner.open().is_err() {
            gate.cancel();
        }
        let client = self.clone();
        std::thread::spawn(move || {
            let _shown = Shown {
                board: board.clone(),
                attempt,
            };
            let setup = Arc::new(Mutex::new(Some(setup)));
            let report = Arc::new(report);
            let (step, send) = (setup.clone(), report.clone());
            let queue = client.inner.queue.clone();
            let shown = board.clone();
            let (paused, held) = (board.clone(), gate.clone());
            let (told, ended) = (gate.clone(), gate.clone());
            let recording = Arc::new(Mutex::new(None));
            let (opens, inner) = (recording.clone(), client.inner.clone());
            let share = Mutex::new(Share::new(mods));
            let session = Session::new(
                gate,
                queue.play_limit(),
                Box::new(move |stop| queue.enter(stop)),
                Arc::new(move || paused.settle(task, &held)),
                Box::new(move |progress| {
                    let mut setup = step.lock().unwrap();
                    match &progress {
                        Progress::Preparing(step, done, total) => {
                            if let Some(task) = &*setup {
                                let mut share = share.lock().unwrap();
                                *share = share.after(step, *done, *total);
                                task.share(*share);
                                task.progress(step, *done, *total);
                            }
                        }
                        Progress::Running => {
                            shown.play_opened(attempt, inner.games.awake());
                            let mut open = opens.lock().unwrap();
                            open.get_or_insert_with(|| Recording::start(&inner, instance));
                            if let Some(task) = setup.take() {
                                task.finish(State::Succeeded);
                            }
                        }
                        _ => return,
                    }
                    drop(setup);
                    shown.play_progress(attempt, progress.clone());
                    if !told.revoked() {
                        send(progress);
                    }
                }),
            );
            let mut result = client.run_game(target, accepted, &defaults, &session);
            // Before anyone may delete the instance, or the process may exit.
            if let Some(open) = recording.lock().unwrap().take() {
                let end = match (&result, session.code()) {
                    (Ok(()), _) => End::Closed,
                    (Err(_), Some(code)) => End::Error(code),
                    (Err(_), None) => End::Unknown,
                };
                if let Err(reason) = open.finish(end) {
                    board.play_unrecorded(attempt, reason);
                }
                client.inner.announce_instances(&[instance]);
            }
            let rights = client.access.rights();
            let opened = ended.launched();
            if ended.revoked() && !opened {
                result = Err(Stop::Canceled);
            }
            let setup = setup.lock().unwrap().take();
            let (state, last) = match result {
                Ok(()) => (State::Succeeded, Progress::Finished),
                Err(Stop::Canceled) => (State::Canceled, Progress::Canceled),
                Err(Stop::Java(mismatch)) => (State::Canceled, Progress::AskJava(mismatch)),
                Err(stop) => {
                    let reason = stop.message();
                    (State::Failed(reason.clone()), Progress::Failed(reason))
                }
            };
            if let Some(task) = setup {
                task.finish(state);
            } else if matches!(state, State::Failed(_)) {
                let work = Work::Game { instance, name };
                let access = &client.access;
                board
                    .start(
                        access.id,
                        &access.caller,
                        work,
                        Some(attempt),
                        State::Running,
                        Control::None,
                    )
                    .finish(state);
            }
            drop(rights);
            // Whoever reads the last report can play again or close the library.
            drop((session, playing, client));
            board.play_progress(attempt, last.clone());
            if !ended.revoked() {
                report(last);
            } else if !opened {
                report(Progress::Canceled);
            }
        });
        Ok(task)
    }

    fn run_game(
        &self,
        target: Target,
        accepted: Option<Mismatch>,
        defaults: &JvmSettings,
        session: &Session,
    ) -> Result<(), Stop> {
        if session.cancel().stopped() {
            return Err(Stop::Canceled);
        }
        let pending = self
            .resolve(target, accepted)
            .map_err(|refusal| match refusal {
                // Play was allowed when it started, so `Denied` means revoked.
                Refusal::Closing | Refusal::Denied => Stop::Canceled,
                _ => Stop::Failed(refusal.message().into()),
            })?;
        let item = pending.reply.wait()?;
        if session.cancel().stopped() {
            return Err(Stop::Canceled);
        }
        // The target fixes the own values.
        let jvm = defaults.with(&item.config.overrides);
        self.inner.games.play(&item, &jvm, session)
    }

    pub fn tasks(&self) -> Vec<Task> {
        let rights = self.access.rights();
        self.inner.board.snapshot(|work| rights.grants.covers(work))
    }

    pub fn changes(&self) -> Changes {
        Changes {
            client: self.clone(),
            seen: 0,
        }
    }

    pub fn cancel(&self, task: TaskId) -> bool {
        self.inner.cancel(task, self.control(task))
    }

    /// The waiting tasks that `move_up` accepts now.
    pub fn movable(&self) -> Vec<TaskId> {
        let rights = self.access.rights();
        self.inner.queue.movable(&self.waiting(&rights.grants))
    }

    /// Puts a waiting task before the previous one that this client can see. It answers the same
    /// for a task that started, is a save or cannot be seen.
    pub fn move_up(&self, task: TaskId) -> Result<(), Refusal> {
        let rights = self.access.rights();
        self.inner.open()?;
        let seen = self.waiting(&rights.grants);
        let board = &self.inner.board;
        let moved = seen.contains(&task)
            && self
                .inner
                .queue
                .move_up(task, &seen, |order| board.arrange(order));
        moved.then_some(()).ok_or(Refusal::Unavailable)
    }

    fn waiting(&self, grants: &Grants) -> Vec<TaskId> {
        let tasks = self.inner.board.snapshot(|work| grants.covers(work));
        let waiting = tasks.iter().filter(|task| task.state == State::Queued);
        waiting.map(|task| task.id).collect()
    }

    /// How long the game of this instance is open, in seconds, without the time asleep.
    pub fn open_for(&self, instance: i64) -> Option<u64> {
        let rights = self.access.rights();
        let visible = |work: &Work| rights.grants.covers(work);
        let opened = self.inner.board.opened(instance, visible)?;
        Some(self.inner.games.awake().saturating_sub(opened).as_secs())
    }

    fn control(&self, task: TaskId) -> Control {
        let rights = self.access.rights();
        let visible = |work: &Work| rights.grants.covers(work);
        self.inner.board.control(task, visible)
    }

    /// Only a preparation can be paused. Files in progress finish first.
    pub fn pause(&self, task: TaskId) -> bool {
        self.inner.hold(task, Gate::pause, self.control(task))
    }

    pub fn resume(&self, task: TaskId) -> bool {
        self.inner.hold(task, Gate::resume, self.control(task))
    }

    /// The latest Play of each instance, in the order they started.
    pub fn plays(&self) -> Vec<Play> {
        let rights = self.access.rights();
        let visible = |work: &Work| rights.grants.covers(work);
        self.inner.board.plays(visible)
    }

    /// The one that started last.
    pub fn last_play(&self) -> Option<Play> {
        self.plays().pop()
    }
}

fn submit<T>(
    queue: &Queue<Value>,
    batch: Vec<Request<Value>>,
    reply: Reply<Result<T, Stop>>,
) -> Result<Pending<T>, Refusal> {
    let tasks = queue.submit(batch, None)?;
    let task = tasks
        .last()
        .copied()
        .flatten()
        .expect("the request has a task");
    Ok(Pending { task, reply })
}

pub struct Pending<T> {
    pub task: TaskId,
    pub reply: Reply<Result<T, Stop>>,
}

pub type Part = (Source, Reply<SourceResult>);

pub struct Changes {
    client: Client,
    seen: u64,
}

impl Changes {
    pub async fn next(&mut self) {
        let Client { inner, access } = &self.client;
        let seen = &mut self.seen;
        std::future::poll_fn(|cx| {
            let rights = access.rights();
            let visible = |work: &Work| rights.grants.covers(work);
            inner.board.poll_changed(cx, seen, rights.changed, visible)
        })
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
            _ if results
                .iter()
                .all(|(_, r)| *r == Err(SourceError::Canceled)) =>
            {
                Outcome::Canceled
            }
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
    mod access;
    mod accounts;
    mod deletion;
    mod java;
    mod runs;
    mod settings;
    mod window;

    use super::*;
    use crate::tasks::Tracked;
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicUsize;

    type Job = Box<dyn FnOnce() + Send>;

    #[derive(Clone, Default)]
    struct Spy {
        searches: Arc<AtomicUsize>,
        reads: Arc<AtomicUsize>,
        jobs: Arc<Mutex<VecDeque<Job>>>,
        ran: Arc<Mutex<Vec<String>>>,
        unlisted: Arc<AtomicBool>,
        offline: Arc<AtomicBool>,
        items: Arc<Mutex<Vec<Instance>>>,
        roster: Arc<Mutex<Roster>>,
        defaults: Arc<Mutex<JvmSettings>>,
        runs: Arc<Mutex<Vec<GameRun>>>,
        /// No run can be saved.
        full: Arc<AtomicBool>,
    }

    impl Store for Spy {
        fn load(&self, only: Option<&[i64]>) -> Result<Vec<Instance>, Stop> {
            self.ran.lock().unwrap().push(format!("load {only:?}"));
            if self.offline.load(Ordering::SeqCst) {
                return Err(Stop::Failed("offline".into()));
            }
            let items = self.items.lock().unwrap();
            let wanted = |i: &&Instance| only.is_none_or(|ids| ids.contains(&i.id));
            Ok(items.iter().filter(wanted).cloned().collect())
        }
        fn create(&self, draft: &Draft, select: bool) -> Result<Instance, String> {
            let entry = format!("create {} {select}", draft.name);
            self.ran.lock().unwrap().push(entry);
            let mut items = self.items.lock().unwrap();
            let item = draft.validated(items.len() as i64 + 1, "Player")?;
            items.push(item.clone());
            Ok(item)
        }
        fn edit(&self, target: Target, draft: &Draft) -> Result<Instance, Stop> {
            let item = self.resolve(target, false)?;
            let new = draft.validated(item.id, "Player").map_err(str::to_string)?;
            self.ran.lock().unwrap().push(format!("edit {}", item.id));
            let mut items = self.items.lock().unwrap();
            *items.iter_mut().find(|i| i.id == item.id).unwrap() = new.clone();
            Ok(new)
        }
        fn resolve(&self, target: Target, select: bool) -> Result<Instance, Stop> {
            let entry = format!("resolve {} {select}", target.instance);
            self.ran.lock().unwrap().push(entry);
            let items = self.items.lock().unwrap();
            let item = items.iter().find(|i| i.id == target.instance);
            let item = item.ok_or(i18n::INSTANCE_MISSING.to_string())?;
            if item.revision() != target.revision {
                return Err(Stop::Stale);
            }
            Ok(item.clone())
        }
        fn delete(&self, target: Target) -> Result<(), Stop> {
            self.resolve(target, false)?;
            let entry = format!("delete {}", target.instance);
            self.ran.lock().unwrap().push(entry);
            let mut items = self.items.lock().unwrap();
            items.retain(|item| item.id != target.instance);
            Ok(())
        }
        fn contents(&self, instance: i64) -> Result<Contents, Stop> {
            self.ran
                .lock()
                .unwrap()
                .push(format!("contents {instance}"));
            Ok(Contents {
                folder: true,
                worlds: 2,
            })
        }
        fn open_folder(&self, instance: i64) -> Result<(), Stop> {
            self.ran.lock().unwrap().push(format!("folder {instance}"));
            Ok(())
        }
        fn open_library_folder(&self) -> Result<(), String> {
            self.ran.lock().unwrap().push("library folder".into());
            Ok(())
        }
        fn layout(&self) -> Result<Layout, String> {
            Ok(Layout::Grid)
        }
        fn keep_layout(&self, layout: Layout) -> Result<(), String> {
            self.ran.lock().unwrap().push(format!("{layout:?}"));
            Ok(())
        }
        fn select(&self, instance: i64) -> Result<(), String> {
            self.ran.lock().unwrap().push(format!("select {instance}"));
            Ok(())
        }
        fn accounts(&self) -> Result<Roster, String> {
            Ok(self.roster.lock().unwrap().clone())
        }
        fn defaults(&self) -> Result<JvmSettings, String> {
            Ok(self.defaults.lock().unwrap().clone())
        }
        fn edit_defaults(&self, values: &JvmSettings) -> Result<(), String> {
            self.ran.lock().unwrap().push("settings".into());
            *self.defaults.lock().unwrap() = values.clone();
            Ok(())
        }
        fn runs(&self) -> Result<Vec<GameRun>, String> {
            Ok(self.runs.lock().unwrap().clone())
        }
        fn save_run(&self, run: &GameRun) -> Result<i64, String> {
            if self.full.load(Ordering::SeqCst) {
                return Err("full".into());
            }
            let mut runs = self.runs.lock().unwrap();
            let id = if run.id == 0 {
                runs.len() as i64 + 1
            } else {
                run.id
            };
            runs.retain(|known| known.id != id);
            runs.push(GameRun { id, ..run.clone() });
            Ok(id)
        }
        fn change_accounts(
            &self,
            change: &AccountChange,
        ) -> Result<(Vec<Instance>, Roster), String> {
            self.ran.lock().unwrap().push(format!("{change:?}"));
            let mut roster = self.roster.lock().unwrap();
            let mut items = self.items.lock().unwrap();
            match change {
                AccountChange::Rename(id, name) => {
                    let account = roster.accounts.iter_mut().find(|(a, _)| a == id);
                    account.unwrap().1 = name.clone();
                }
                AccountChange::SetDefault(id) => roster.default = Some(*id),
                _ => unreachable!(),
            }
            for item in &mut *items {
                item.player = roster.player(item.account)?.into();
            }
            Ok((items.clone(), roster.clone()))
        }
    }

    struct NoGames;

    impl Games for NoGames {
        fn play(&self, _: &Instance, _: &JvmSettings, _: &Session) -> Result<(), Stop> {
            unreachable!()
        }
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
        fn load(&self, _: &Cancel) -> Result<Catalog, String> {
            self.ran.lock().unwrap().push("list".into());
            if self.offline.load(Ordering::SeqCst) {
                return Err("offline".into());
            }
            Ok(Catalog {
                versions: vec![],
                cached: false,
            })
        }
        fn check(&self, id: &str, cancel: &Cancel) -> Result<(), String> {
            let stopped = cancel.stopped();
            let entry = if stopped { "stopped" } else { id };
            self.ran.lock().unwrap().push(entry.into());
            assert_ne!(id, "panic");
            Ok(())
        }
        fn needed_java(&self, _: &str) -> Option<u8> {
            Some(21)
        }
        fn java(&self, _: &Cancel) -> Result<Vec<String>, String> {
            self.ran.lock().unwrap().push("java".into());
            Ok(vec!["21.0.5+11".into()])
        }
        fn check_java(&self, path: &str) -> Result<(), String> {
            self.ran.lock().unwrap().push("run".into());
            match path.contains("broken") {
                true => Err("not Java".into()),
                false => Ok(()),
            }
        }
    }

    impl Spy {
        fn coordinator(&self, running: usize, waiting: usize) -> Coordinator {
            let jobs = self.jobs.clone();
            let limits = Limits {
                running,
                waiting,
                passes: 4,
                play: 1,
            };
            let spawn = Box::new(move |job| jobs.lock().unwrap().push_back(job));
            Coordinator::new(
                self.clone(),
                self.clone(),
                self.clone(),
                self.clone(),
                NoGames,
                limits,
                spawn,
            )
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
            read: true,
            edit: true,
            instances: Instances::Only(ids.to_vec()),
            ..Grants::default()
        }
    }

    fn draft(name: &str) -> Draft {
        Draft {
            name: name.into(),
            account: None,
            place: None,
            config: crate::config::Configuration::reference(false),
        }
    }

    /// A is 1, B is 2 and C is 3. A is selected.
    fn library(spy: &Spy) -> Coordinator {
        let items = ["A", "B", "C"].iter().zip(1..);
        *spy.items.lock().unwrap() = items
            .map(|(name, id)| draft(name).validated(id, "Player").unwrap())
            .collect();
        spy.coordinator(1, 16)
    }

    fn ids(client: &Client) -> Vec<i64> {
        client.library().unwrap().iter().map(|i| i.id).collect()
    }

    #[test]
    fn library_denials_leave_no_trace() {
        let spy = Spy::default();
        let coordinator = library(&spy);
        let window = coordinator.client("window", Grants::owner());
        window.load_library().unwrap();
        spy.run_all();
        spy.ran();
        let (tasks, items) = (window.tasks().len(), window.library().unwrap());
        let b_only = coordinator.client("test", only(&[2]));
        let none = coordinator.client("test", Grants::default());
        let c = items[2].target();
        let denied = Some(Refusal::Denied);
        assert_eq!(b_only.edit_instance(c, draft("X")).err(), denied);
        assert_eq!(b_only.resolve_instance(c).err(), denied);
        assert_eq!(b_only.select_instance(2).err(), denied);
        assert_eq!(b_only.create_instance("k", draft("X")).err(), denied);
        assert_eq!(none.load_library().err(), denied);
        assert!(b_only.library().is_none() && none.library().is_none());
        assert!(spy.ran().is_empty() && spy.started() == 0);
        assert_eq!(window.tasks().len(), tasks);
        assert!(b_only.tasks().is_empty());
    }

    #[test]
    fn a_client_for_b_edits_b_alone() {
        let spy = Spy::default();
        let coordinator = library(&spy);
        let window = coordinator.client("window", Grants::owner());
        let b_only = coordinator.client("test", only(&[2]));
        let early = b_only.load_library().unwrap();
        spy.run_all();
        let closed = Stop::Failed(i18n::LIBRARY_CLOSED.into());
        assert_eq!(early.reply.wait(), Err(closed));
        assert!(spy.ran().is_empty());

        window.load_library().unwrap();
        let seen = b_only.load_library().unwrap();
        spy.run_all();
        let seen = seen.reply.wait().unwrap();
        assert_eq!(seen.iter().map(|i| i.id).collect::<Vec<_>>(), [2]);
        assert_eq!(spy.ran(), ["load None", "load Some([2])"]);

        let edit = b_only.edit_instance(seen[0].target(), draft("B2")).unwrap();
        spy.run_all();
        assert_eq!(edit.reply.wait().unwrap().name, "B2");
        assert_eq!(ids(&window), [1, 2, 3]);
        assert_eq!(window.library().unwrap()[1].name, "B2");
        assert_eq!(spy.ran(), ["resolve 2 false", "edit 2"]);

        let old = window.edit_instance(seen[0].target(), draft("B3")).unwrap();
        let play = window.resolve_instance(seen[0].target()).unwrap();
        spy.run_all();
        assert_eq!(old.reply.wait(), Err(Stop::Stale));
        assert_eq!(play.reply.wait(), Err(Stop::Stale));
        assert_eq!(ids(&window), [1, 2, 3]);
        assert_eq!(window.library().unwrap()[1].name, "B2");
        let failed = State::Failed(i18n::STALE_INSTANCE.into());
        assert_eq!(window.tasks().pop().unwrap().state, failed);
    }

    #[test]
    fn an_edit_that_waited_is_refused_once_play_starts() {
        let spy = Spy::default();
        let coordinator = library(&spy);
        let window = coordinator.client("window", Grants::owner());
        window.load_library().unwrap();
        spy.run_all();
        let b = window.library().unwrap()[1].target();
        let edit = window.edit_instance(b, draft("B2")).unwrap();
        window.play(b, |_| {}).unwrap();
        spy.run_all();
        let in_use = Stop::Failed(i18n::INSTANCE_IN_USE.into());
        assert_eq!(edit.reply.wait(), Err(in_use));
        assert_eq!(window.library().unwrap()[1].name, "B");
        eventually(|| {
            spy.run_all();
            !window.last_play().unwrap().active()
        });
    }

    #[test]
    fn a_repeated_creation_keeps_one_instance() {
        let spy = Spy::default();
        let coordinator = library(&spy);
        let window = coordinator.client("window", Grants::owner());
        let maker = Grants {
            create: true,
            ..only(&[2])
        };
        let maker = coordinator.client("maker", maker);
        window.load_library().unwrap();
        let first = window.create_instance("k", draft("D")).unwrap();
        let again = window.create_instance("k", draft("D")).unwrap();
        let other = window.create_instance("k", draft("E")).unwrap();
        let theirs = maker.create_instance("k", draft("E")).unwrap();
        spy.run_all();
        assert_eq!((first.reply.wait(), again.reply.wait()), (Ok(4), Ok(4)));
        let reused = Stop::Failed(i18n::REUSED_REQUEST.into());
        assert_eq!(other.reply.wait(), Err(reused));
        assert_eq!(theirs.reply.wait(), Ok(5));
        assert_eq!(spy.ran(), ["load None", "create D true", "create E false"]);
        assert_eq!(ids(&window), [4, 5, 3, 2, 1]);
        let new = window.library().unwrap()[1].target();
        let refused = maker.edit_instance(new, draft("F")).err();
        assert_eq!(refused, Some(Refusal::Denied));

        let invalid = window.create_instance("retry", draft(" ")).unwrap();
        let fixed = window.create_instance("retry", draft("G")).unwrap();
        spy.run_all();
        assert!(invalid.reply.wait().is_err());
        assert_eq!(fixed.reply.wait(), Ok(6));
    }

    #[test]
    fn slow_searches_do_not_delay_the_library() {
        let spy = Spy::default();
        let window = library(&spy).client("window", Grants::owner());
        window.check_version("slow", Explicit).unwrap();
        window.check_version("queued", Explicit).unwrap();
        let slow = spy.jobs.lock().unwrap().pop_front().unwrap();
        window.load_library().unwrap();
        window.select_instance(3).unwrap();
        assert_eq!(spy.started(), 1);
        spy.run_all();
        assert_eq!(spy.ran(), ["load None", "select 3"]);
        assert_eq!(ids(&window), [3, 2, 1]);
        slow();
        spy.run_all();
        assert_eq!(spy.ran(), ["slow", "queued"]);
    }

    #[test]
    fn a_failed_load_is_not_an_empty_library() {
        let spy = Spy::default();
        spy.offline.store(true, Ordering::SeqCst);
        let window = spy.coordinator(1, 16).client("window", Grants::owner());
        let failed = window.load_library().unwrap();
        spy.run_all();
        assert_eq!(failed.reply.wait(), Err(Stop::Failed("offline".into())));
        assert!(window.library().is_none());
        spy.offline.store(false, Ordering::SeqCst);
        window.load_library().unwrap();
        spy.run_all();
        assert_eq!(window.library(), Some(vec![]));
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
        assert_eq!(both(Scope::Instance(2)).err(), Some(Refusal::Busy));
        assert_eq!(client.load_versions(Explicit).err(), Some(Refusal::Busy));
        assert_eq!((spy.counts(), client.tasks().len()), (reads, 3));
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
        assert_eq!(client.tasks().len(), 4);
        spy.run_all();
        assert_eq!(spy.ran().join(" "), "first list click auto");
    }

    fn queued(client: &Client) -> String {
        let tasks = client.tasks().into_iter();
        let queued = tasks.filter(|task| task.state == State::Queued);
        let names = queued.map(|task| match task.work {
            Work::CheckVersion(id) => id,
            Work::LoadVersions => "list".into(),
            work => format!("{work:?}"),
        });
        names.collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn a_waiting_task_moves_one_place() {
        let spy = Spy::default();
        let window = spy.coordinator(1, 4).client("window", Grants::owner());
        let first = window.check_version("first", Explicit).unwrap();
        let [a, b, c] = ["a", "b", "c"].map(|id| window.check_version(id, Explicit).unwrap());
        assert_eq!(window.movable(), [b.task, c.task]);
        for task in [first.task, a.task] {
            assert_eq!(window.move_up(task), Err(Refusal::Unavailable));
        }
        // Also with a full queue.
        window.check_version("d", Explicit).unwrap();
        assert_eq!(window.load_versions(Explicit).err(), Some(Refusal::Busy));
        assert_eq!(window.move_up(c.task), Ok(()));
        assert_eq!(queued(&window), "a c b d");
        assert_eq!(window.move_up(c.task), Ok(()));
        assert_eq!(window.move_up(c.task), Err(Refusal::Unavailable));
        assert_eq!(queued(&window), "c a b d");
        spy.run_all();
        assert_eq!(spy.ran().join(" "), "first c a b d");
        assert_eq!(window.move_up(b.task), Err(Refusal::Unavailable));
    }

    #[test]
    fn a_task_moves_with_what_it_needs() {
        let spy = Spy::default();
        spy.unlisted.store(true, Ordering::SeqCst);
        let window = spy.coordinator(1, 16).client("window", Grants::owner());
        let first = search(Sources::One(Source::Modrinth), Scope::Global);
        window.submit(first, Explicit).unwrap();
        window.load_java(Automatic).unwrap();
        let check = window.check_version("a", Automatic).unwrap();
        // It cannot pass the list, only what comes before it.
        assert_eq!(window.move_up(check.task), Ok(()));
        assert_eq!(queued(&window), "list a LoadJava");
        assert_eq!(window.move_up(check.task), Err(Refusal::Unavailable));
        spy.run_all();
        assert_eq!(spy.ran().join(" "), "list a java");
    }

    #[test]
    fn a_moved_task_takes_the_priority_of_the_one_it_passes() {
        let spy = Spy::default();
        let window = spy.coordinator(1, 16).client("window", Grants::owner());
        window.check_version("first", Explicit).unwrap();
        window.check_version("a", Explicit).unwrap();
        let auto = window.check_version("auto", Automatic).unwrap();
        window.check_version("b", Explicit).unwrap();
        window.move_up(auto.task).unwrap();
        spy.run_all();
        assert_eq!(spy.ran().join(" "), "first auto a b");
    }

    #[test]
    fn automatic_work_is_passed_at_most_four_times() {
        let spy = Spy::default();
        let window = spy.coordinator(1, 16).client("window", Grants::owner());
        window.check_version("first", Explicit).unwrap();
        window.check_version("auto", Automatic).unwrap();
        for id in 0..6 {
            let task = window.check_version(&id.to_string(), Explicit).unwrap();
            while window.move_up(task.task).is_ok() {}
        }
        assert_eq!(queued(&window), "5 4 3 2 1 0 auto");
        spy.run_all();
        assert_eq!(spy.ran()[1], "auto");
    }

    #[test]
    fn a_client_moves_only_what_it_can_see() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(1, 16);
        let window = coordinator.owner("window");
        let searches = coordinator.client("test", only(&[]));
        let one = |client: &Client| {
            let search = search(Sources::One(Source::Modrinth), Scope::Global);
            client.submit(search, Explicit).unwrap();
            client.tasks().last().unwrap().id
        };
        let first = one(&window);
        let theirs = one(&window);
        let hidden = window.check_version("hidden", Explicit).unwrap();
        let mine = one(&searches);
        assert_eq!(searches.move_up(hidden.task), Err(Refusal::Unavailable));
        assert_eq!(searches.movable(), [mine]);
        assert_eq!(searches.move_up(mine), Ok(()));
        let order = |client: &Client| client.tasks().iter().map(|t| t.id).collect::<Vec<_>>();
        assert_eq!(order(&window), [first, mine, theirs, hidden.task]);
        assert_eq!(order(&searches), [first, mine, theirs]);
        window
            .revoke_access(searches.id(), Permission::Search)
            .unwrap();
        assert_eq!(searches.move_up(theirs), Err(Refusal::Unavailable));
        coordinator.close();
        assert_eq!(window.move_up(theirs), Err(Refusal::Closing));
    }

    #[test]
    fn shared_work_moves_for_everyone() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(1, 16);
        let (a, b) = (coordinator.owner("a"), coordinator.owner("b"));
        a.check_version("first", Explicit).unwrap();
        a.check_version("x", Explicit).unwrap();
        a.check_version("y", Explicit).unwrap();
        let again = b.check_version("y", Explicit).unwrap();
        assert_eq!(b.move_up(again.task), Ok(()));
        assert_eq!(queued(&a), "y y x");
        spy.run_all();
        assert_eq!(spy.ran().join(" "), "first y x");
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
        let again = client.check_version("1.20.6", Explicit).unwrap();
        assert_eq!(spy.started(), 1);
        assert_eq!(client.tasks()[2].state, State::Queued);
        spy.run_all();
        assert_eq!(again.reply.wait(), Ok(()));
        assert_eq!(spy.ran(), ["1.20.6"]);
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

        let list = client.load_versions(Explicit).unwrap();
        let check = client.check_version("1.20.6", Explicit).unwrap();
        assert!(client.cancel(list.task));
        spy.run_all();
        assert_eq!(check.reply.wait(), Ok(()));
        assert_eq!(spy.ran(), ["list", "1.20.6"]);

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
            fn load(&self, _: &Cancel) -> Result<Catalog, String> {
                Err("offline".into())
            }
            fn check(&self, _: &str, _: &Cancel) -> Result<(), String> {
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
            play: 3,
        };
        let spawn: Spawn = Box::new(|job| drop(std::thread::spawn(job)));
        let coordinator = Coordinator::new(
            Spy::default(),
            busy.clone(),
            Spy::default(),
            Spy::default(),
            NoGames,
            limits,
            spawn,
        );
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

    fn prepare(client: &Client, instance: i64, control: Control) -> Tracked {
        let name = "x".into();
        let work = Work::Prepare { instance, name };
        let board = &client.inner.board;
        board.start(client.id(), "test", work, None, State::Running, control)
    }

    #[test]
    fn tasks_show_only_covered_work() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(2, 0);
        let window = coordinator.client("window", Grants::owner());
        let b_only = coordinator.client("test", only(&[2]));
        let none = coordinator.client("test", Grants::default());
        let gate = Arc::new(Gate::default());
        let a = prepare(&window, 1, Control::Play(gate.clone()));
        let _b = prepare(&window, 2, Control::None);
        let (attempt, _) = window
            .submit(search(Sources::All, Scope::Global), Explicit)
            .unwrap();
        spy.run_all();
        let linked = |t: &Task| t.attempt == Some(attempt.id());
        assert_eq!(window.tasks().iter().filter(|t| linked(t)).count(), 2);
        assert_eq!(window.tasks().len(), 4);
        assert_eq!(b_only.tasks().len(), 3);
        assert!(none.tasks().is_empty());
        assert!(!b_only.cancel(a.id()) && window.cancel(a.id()));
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
        let task = prepare(&window, 2, Control::None);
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

    type Script = Box<dyn Fn(&Instance, &Session) -> Result<(), Stop> + Send + Sync>;

    struct Scripted(Script);

    impl Games for Scripted {
        fn play(&self, item: &Instance, _: &JvmSettings, session: &Session) -> Result<(), Stop> {
            (self.0)(item, session)
        }
    }

    const LIMITS: Limits = Limits {
        running: 4,
        waiting: 400,
        passes: 4,
        play: 3,
    };

    /// Loads the library of `library` with real threads and the given game.
    fn scripted(
        versions: impl Versions + 'static,
        script: impl Fn(&Instance, &Session) -> Result<(), Stop> + Send + Sync + 'static,
    ) -> (Spy, Coordinator, Client) {
        let spy = Spy::default();
        library(&spy);
        let coordinator = Coordinator::new(
            spy.clone(),
            versions,
            spy.clone(),
            spy.clone(),
            Scripted(Box::new(script)),
            LIMITS,
            Box::new(|job| drop(std::thread::spawn(job))),
        );
        let window = coordinator.owner("window");
        window.load_library().unwrap().reply.wait().unwrap();
        spy.ran();
        (spy, coordinator, window)
    }

    type Reports = std::sync::mpsc::Receiver<Progress>;

    fn start(client: &Client, target: Target) -> (TaskId, Reports) {
        let (tx, rx) = std::sync::mpsc::channel();
        let send = move |progress| drop(tx.send(progress));
        (client.play(target, send).unwrap(), rx)
    }

    fn target(client: &Client, id: i64) -> Target {
        let items = client.library().unwrap();
        items.iter().find(|i| i.id == id).unwrap().target()
    }

    fn plays(client: &Client) -> Vec<Task> {
        let play = |t: &Task| matches!(t.work, Work::Prepare { .. } | Work::Game { .. });
        client.tasks().into_iter().filter(play).collect()
    }

    #[test]
    fn a_play_ends_once_and_keeps_its_reason() {
        let failed = || Stop::Failed("exit 1".into());
        let error = State::Failed("exit 1".into());
        for (opened, result, expected) in [
            (false, Err(failed()), vec![error.clone()]),
            (false, Err(Stop::Canceled), vec![State::Canceled]),
            (true, Ok(()), vec![State::Succeeded]),
            (true, Err(failed()), vec![State::Succeeded, error.clone()]),
        ] {
            let ends = result.clone();
            let (_, _, window) = scripted(Spy::default(), move |_, session| {
                session.report(Progress::Preparing("Assets", 1, 1));
                if opened {
                    assert!(session.launch());
                    session.report(Progress::Running);
                }
                ends.clone()
            });
            for _ in 0..2 {
                let (_, reports) = start(&window, target(&window, 1));
                let last = reports.iter().last().unwrap();
                assert!(match &result {
                    Ok(()) => matches!(last, Progress::Finished),
                    Err(Stop::Canceled) => matches!(last, Progress::Canceled),
                    Err(_) => matches!(last, Progress::Failed(e) if e == "exit 1"),
                });
            }
            let tasks = plays(&window);
            let states: Vec<_> = tasks.iter().map(|t| t.state.clone()).collect();
            assert_eq!(states, [expected.clone(), expected].concat());
            let (first, second) = tasks.split_at(tasks.len() / 2);
            assert!(first.iter().all(|t| t.attempt == first[0].attempt));
            assert_ne!(first[0].attempt, second[0].attempt);
        }
    }

    #[test]
    fn each_instance_opens_one_game() {
        let (spy, coordinator, window, end) = open_games();
        let b_only = coordinator.client("test", only(&[2]));
        let denied = b_only.play(target(&window, 1), |_| {}).err();
        assert_eq!(denied, Some(Refusal::Denied));
        assert!(spy.ran().is_empty() && plays(&window).is_empty());

        let (task, reports) = start(&window, target(&window, 1));
        assert!(matches!(reports.recv(), Ok(Progress::Running)));
        assert!(!window.cancel(task));
        assert_eq!(spy.ran(), ["resolve 1 true"]);
        let before = window.tasks().len();
        let again = window.play(target(&window, 1), |_| {}).err();
        assert_eq!(again, Some(Refusal::SamePlay));
        let edit = |client: &Client, target| client.edit_instance(target, draft("X")).err();
        assert_eq!(edit(&window, target(&window, 1)), Some(Refusal::InUse));
        assert_eq!(edit(&b_only, target(&window, 1)), Some(Refusal::Denied));
        assert!(spy.ran().is_empty() && window.tasks().len() == before);
        let b = window
            .edit_instance(target(&window, 2), draft("B2"))
            .unwrap();
        assert_eq!(b.reply.wait().unwrap().name, "B2");
        assert_eq!(ids(&window)[0], 1);

        let checks: Vec<_> = (0..4)
            .map(|n| window.check_version(&n.to_string(), Explicit).unwrap())
            .collect();
        checks.into_iter().for_each(|c| c.reply.wait().unwrap());

        // B opens beside A, and each one ends on its own.
        let (_, second) = start(&b_only, target(&window, 2));
        assert!(matches!(second.recv(), Ok(Progress::Running)));
        assert_eq!(spy.ran().last().unwrap(), "resolve 2 false");
        let order = |client: &Client| {
            client
                .plays()
                .iter()
                .map(|p| p.instance)
                .collect::<Vec<_>>()
        };
        assert_eq!((order(&window), order(&b_only)), (vec![1, 2], vec![2]));
        for id in [1, 2] {
            let again = window.play(target(&window, id), |_| {}).err();
            assert_eq!(again, Some(Refusal::SamePlay));
        }
        end(1, Err(Stop::Failed("exit 1".into())));
        assert!(matches!(reports.iter().last(), Some(Progress::Failed(_))));
        assert_eq!(b_only.last_play().unwrap().progress, Progress::Running);
        assert!(coordinator.activity().game);
        let (_, reports) = start(&window, target(&window, 1));
        assert!(matches!(reports.recv(), Ok(Progress::Running)));
        assert_eq!(order(&window), [2, 1]);
        end(2, Ok(()));
        assert!(matches!(second.iter().last(), Some(Progress::Finished)));
        assert!(coordinator.activity().game);
        end(1, Ok(()));
        assert!(matches!(reports.iter().last(), Some(Progress::Finished)));
        assert_eq!(coordinator.activity(), Activity::default());
    }

    type End = Box<dyn Fn(i64, Result<(), Stop>)>;

    /// Games that stay open until told how to end.
    fn open_games() -> (Spy, Coordinator, Client, End) {
        let ends: Arc<Mutex<HashMap<i64, Result<(), Stop>>>> = Arc::default();
        let told = ends.clone();
        let (spy, coordinator, window) = scripted(Spy::default(), move |item, session| {
            assert!(session.launch());
            session.report(Progress::Running);
            loop {
                if let Some(end) = told.lock().unwrap().remove(&item.id) {
                    return end;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        });
        let end = move |id, result| drop(ends.lock().unwrap().insert(id, result));
        (spy, coordinator, window, Box::new(end))
    }

    #[test]
    fn preparations_are_canceled_paused_and_closed_apart() {
        let (_, coordinator, window) = scripted(Spy::default(), |_, session| {
            session.report(Progress::Preparing("Files", 0, 1));
            while session.enter().is_some() {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            Err(Stop::Canceled)
        });
        let begin = |id| {
            let (task, reports) = start(&window, target(&window, id));
            reports.recv().unwrap();
            (task, reports)
        };
        let state = |id: TaskId| {
            let tasks = plays(&window);
            tasks.into_iter().find(|t| t.id == id).unwrap().state
        };
        let ((a, first), (b, second)) = (begin(1), begin(2));
        assert!(window.pause(a));
        eventually(|| state(a) == State::Paused);
        assert_eq!(state(b), State::Running);
        assert!(window.cancel(b));
        assert_eq!(second.iter().last(), Some(Progress::Canceled));
        assert_eq!((state(a), state(b)), (State::Paused, State::Canceled));

        let (b, second) = begin(2);
        coordinator.close();
        eventually(|| coordinator.stopped());
        for reports in [first, second] {
            assert_eq!(reports.iter().last(), Some(Progress::Canceled));
        }
        assert_eq!((state(a), state(b)), (State::Canceled, State::Canceled));
        eventually(|| window.inner.queue.usage() == (0, 0));
    }

    /// The PC has this much memory.
    struct Small(Scripted, u32);

    impl Games for Small {
        fn play(&self, item: &Instance, jvm: &JvmSettings, session: &Session) -> Result<(), Stop> {
            self.0.play(item, jvm, session)
        }
        fn memory_mib(&self) -> Option<u32> {
            Some(self.1)
        }
    }

    #[test]
    fn short_memory_asks_until_it_is_accepted() {
        let game = |pc| {
            let script = |_: &Instance, session: &Session| {
                session.report(Progress::Preparing("Files", 0, 1));
                while session.enter().is_some() {}
                Err(Stop::Canceled)
            };
            let spy = Spy::default();
            library(&spy);
            let coordinator = Coordinator::new(
                spy.clone(),
                spy.clone(),
                spy.clone(),
                spy.clone(),
                Small(Scripted(Box::new(script)), pc),
                LIMITS,
                Box::new(|job| drop(std::thread::spawn(job))),
            );
            let owner = coordinator.owner("window");
            owner.load_library().unwrap().reply.wait().unwrap();
            (coordinator, owner)
        };
        let max = JvmSettings::default().memory.max_mib;
        let enough = 4096 + 2 * max;
        let (_, owner) = game(enough);
        let (_a, _b) = (
            start(&owner, target(&owner, 1)),
            start(&owner, target(&owner, 2)),
        );

        let (coordinator, owner) = game(enough - 1);
        let client = coordinator.client("test", only(&[2]));
        // One alone never asks.
        let (a, first) = start(&owner, target(&owner, 1));
        let asked = Refusal::Memory(Crowd {
            active: 1,
            new_mib: max,
            all_mib: 2 * max,
            pc_mib: enough - 1,
        });
        let before = owner.tasks().len();
        for by in [&owner, &client] {
            let play = by.play(target(&owner, 2), |_| {}).err();
            assert_eq!(play, Some(asked));
        }
        assert_eq!((owner.tasks().len(), owner.plays().len()), (before, 1));

        // Each one answers for itself, and the answer stays.
        client.accept_memory().unwrap();
        let (b, second) = start(&client, target(&owner, 2));
        owner.cancel(a);
        assert_eq!(first.iter().last(), Some(Progress::Canceled));
        let again = owner.play(target(&owner, 1), |_| {}).err();
        assert_eq!(again, Some(asked));
        owner.cancel(b);
        assert_eq!(second.iter().last(), Some(Progress::Canceled));
        let window = coordinator.owner("another window");
        window.accept_memory().unwrap();
        let (_, _first) = start(&owner, target(&owner, 1));
        let (_, _second) = start(&owner, target(&owner, 2));
        let none = coordinator.client("none", Grants::default());
        assert_eq!(none.accept_memory(), Err(Refusal::Denied));
        coordinator.close();
        eventually(|| coordinator.stopped());
    }

    #[test]
    fn a_changed_or_canceled_play_opens_nothing() {
        let opened = Arc::new(AtomicUsize::new(0));
        let count = opened.clone();
        let (_, _, window) = scripted(Spy::default(), move |_, session| {
            session.report(Progress::Preparing("Assets", 0, 1));
            while session.enter().is_some() {}
            if session.launch() {
                count.fetch_add(1, Ordering::SeqCst);
            }
            Err(Stop::Canceled)
        });
        let (task, reports) = start(&window, target(&window, 1));
        assert!(matches!(reports.recv(), Ok(Progress::Preparing(..))));
        assert!(window.cancel(task));
        assert!(matches!(reports.iter().last(), Some(Progress::Canceled)));

        let old = target(&window, 1);
        let edit = window.edit_instance(old, draft("A2")).unwrap();
        edit.reply.wait().unwrap();
        let (_, reports) = start(&window, old);
        let last = reports.iter().last();
        assert!(matches!(last, Some(Progress::Failed(e)) if e == i18n::STALE_INSTANCE));
        assert_eq!(opened.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn cancel_or_launch_wins_never_both() {
        for _ in 0..200 {
            let gate = Gate::default();
            let (canceled, launched) = std::thread::scope(|scope| {
                let cancel = scope.spawn(|| gate.cancel());
                let launched = gate.launch();
                (cancel.join().unwrap(), launched)
            });
            assert_ne!(canceled, launched);
        }
    }

    #[test]
    fn a_pause_returns_every_slot_and_blocks_the_launch() {
        let (step, wait) = std::sync::mpsc::channel::<()>();
        let wait = Mutex::new(wait);
        let opened = Arc::new(AtomicUsize::new(0));
        let count = opened.clone();
        let (_, coordinator, window) = scripted(Usage::default(), move |_, session| {
            let hold = || wait.lock().unwrap().recv().unwrap();
            let slot = session.enter().unwrap();
            session.report(Progress::Preparing("File", 0, 2));
            hold();
            drop(slot);
            let slot = session.enter().ok_or(Stop::Canceled)?;
            session.report(Progress::Preparing("File", 1, 2));
            hold();
            assert!(session.paused() && !session.launch());
            drop(slot);
            let _slot = session.enter().ok_or(Stop::Canceled)?;
            assert!(session.launch());
            count.fetch_add(1, Ordering::SeqCst);
            session.report(Progress::Running);
            hold();
            Ok(())
        });
        let other = coordinator.client("test", only(&[2]));
        let state = || plays(&window).pop().unwrap().state;
        let (task, reports) = start(&window, target(&window, 1));
        reports.recv().unwrap();
        assert!(!other.pause(task) && !window.resume(task));
        assert!(window.pause(task) && !window.pause(task));
        assert_eq!(state(), State::Pausing);
        step.send(()).unwrap();
        eventually(|| state() == State::Paused);
        assert_eq!(window.inner.queue.usage(), (0, 0));
        let again = window.play(target(&window, 1), |_| {}).err();
        assert_eq!(again, Some(Refusal::SamePlay));
        assert!(coordinator.activity().other);
        assert!(!other.resume(task) && window.resume(task));
        assert_eq!(state(), State::Running);
        assert!(matches!(reports.recv(), Ok(Progress::Preparing(_, 1, 2))));

        // Just before launch.
        assert!(window.pause(task));
        step.send(()).unwrap();
        eventually(|| state() == State::Paused);
        assert_eq!(opened.load(Ordering::SeqCst), 0);
        assert!(window.resume(task));
        assert_eq!(reports.recv(), Ok(Progress::Running));
        assert!(!window.pause(task) && !window.resume(task));
        step.send(()).unwrap();
        assert_eq!(reports.iter().last(), Some(Progress::Finished));
        assert_eq!(opened.load(Ordering::SeqCst), 1);
        assert_eq!(state(), State::Succeeded);
    }

    #[test]
    fn a_paused_play_obeys_with_a_full_queue() {
        for cancel in [true, false] {
            let usage = Usage::default();
            let (ready, wait) = std::sync::mpsc::channel::<()>();
            let wait = Mutex::new(wait);
            let (_, _, window) = scripted(Full(usage.clone()), move |_, session| {
                session.report(Progress::Preparing("Files", 0, 1));
                wait.lock().unwrap().recv().unwrap();
                let slot = session.enter().ok_or(Stop::Canceled)?;
                assert!(session.launch());
                drop(slot);
                Ok(())
            });
            let (task, reports) = start(&window, target(&window, 1));
            reports.recv().unwrap();
            let mut checks = vec![];
            let refused = loop {
                match window.check_version(&checks.len().to_string(), Explicit) {
                    Ok(check) => checks.push(check),
                    Err(refusal) => break refusal,
                }
            };
            assert_eq!(refused, Refusal::Busy);
            ready.send(()).unwrap();
            // Waiting for a slot holds none, so the pause takes effect at once.
            std::thread::sleep(std::time::Duration::from_millis(20));
            assert!(window.pause(task));
            assert_eq!(plays(&window)[0].state, State::Paused);
            if cancel {
                assert!(window.cancel(task));
                assert_eq!(reports.iter().last(), Some(Progress::Canceled));
            } else {
                assert!(window.resume(task));
                assert_eq!(plays(&window)[0].state, State::Running);
            }
            usage.open.store(true, Ordering::SeqCst);
            if !cancel {
                assert_eq!(reports.iter().last(), Some(Progress::Finished));
            }
            checks.into_iter().for_each(|c| c.reply.wait().unwrap());
            eventually(|| window.inner.queue.usage() == (0, 0));
        }
    }

    #[test]
    fn pause_or_launch_wins_never_both() {
        for _ in 0..200 {
            let gate = Gate::default();
            let (paused, launched) = std::thread::scope(|scope| {
                let pause = scope.spawn(|| gate.pause());
                let launched = gate.launch();
                (pause.join().unwrap(), launched)
            });
            assert_ne!(paused, launched);
        }
    }

    #[test]
    fn closing_cancels_a_paused_play() {
        let (_, coordinator, window) = scripted(Spy::default(), |_, session| {
            session.report(Progress::Preparing("Files", 0, 1));
            while session.enter().is_some() {}
            Err(Stop::Canceled)
        });
        let (task, reports) = start(&window, target(&window, 1));
        reports.recv().unwrap();
        assert!(window.pause(task));
        eventually(|| plays(&window)[0].state == State::Paused);
        coordinator.close();
        eventually(|| coordinator.stopped());
        assert_eq!(reports.iter().last(), Some(Progress::Canceled));
        assert!(!window.resume(task));
        assert_eq!(plays(&window)[0].state, State::Canceled);
    }

    /// Checks hold their slots until opened.
    struct Full(Usage);

    impl Versions for Full {
        fn listed(&self, _: &str) -> bool {
            true
        }
        fn load(&self, _: &Cancel) -> Result<Catalog, String> {
            Err("offline".into())
        }
        fn check(&self, _: &str, _: &Cancel) -> Result<(), String> {
            while !self.0.open.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            Ok(())
        }
    }

    #[derive(Clone, Default)]
    struct Usage {
        /// Now and peak, for all work and for Play alone.
        all: Arc<[AtomicUsize; 2]>,
        play: Arc<[AtomicUsize; 2]>,
        open: Arc<AtomicBool>,
    }

    impl Usage {
        fn work(&self, play: bool) {
            let counters = [Some(&self.all), play.then_some(&self.play)];
            for [now, peak] in counters.iter().flatten().map(|c| &***c) {
                peak.fetch_max(now.fetch_add(1, Ordering::SeqCst) + 1, Ordering::SeqCst);
            }
            std::thread::sleep(std::time::Duration::from_micros(200));
            for [now, _] in counters.iter().flatten().map(|c| &***c) {
                now.fetch_sub(1, Ordering::SeqCst);
            }
        }
    }

    impl Versions for Usage {
        fn listed(&self, _: &str) -> bool {
            true
        }
        fn load(&self, _: &Cancel) -> Result<Catalog, String> {
            Err("offline".into())
        }
        fn check(&self, _: &str, _: &Cancel) -> Result<(), String> {
            self.work(false);
            Ok(())
        }
    }

    #[test]
    fn play_workers_share_the_limit_and_leave_room() {
        let usage = Usage::default();
        let game = usage.clone();
        let (_, _, window) = scripted(usage.clone(), move |_, session| {
            // More threads than slots, so only the queue can hold them back.
            std::thread::scope(|scope| {
                for _ in 0..8 {
                    scope.spawn(|| {
                        for _ in 0..50 {
                            let _slot = session.enter().unwrap();
                            game.work(true);
                        }
                    });
                }
            });
            // Play holds everything it may have until the check below ends.
            let held: Vec<_> = (0..3).map(|_| session.enter().unwrap()).collect();
            session.report(Progress::Preparing("Held", 0, 1));
            while !game.open.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            drop(held);
            Ok(())
        });
        let (_, reports) = start(&window, target(&window, 1));
        let checks: Vec<_> = (0..100)
            .map(|n| {
                let priority = if n % 2 == 0 { Automatic } else { Explicit };
                window.check_version(&n.to_string(), priority).unwrap()
            })
            .collect();
        checks.into_iter().for_each(|c| c.reply.wait().unwrap());
        assert!(matches!(reports.recv(), Ok(Progress::Preparing(..))));
        let check = window.check_version("beside", Automatic).unwrap();
        check.reply.wait().unwrap();
        usage.open.store(true, Ordering::SeqCst);
        assert!(matches!(reports.iter().last(), Some(Progress::Finished)));
        let peak = |c: &[AtomicUsize; 2]| c[1].load(Ordering::SeqCst);
        assert_eq!((peak(&usage.all), peak(&usage.play)), (4, 3));
        let jobs = window.inner.queue.usage();
        assert_eq!(jobs, (0, 0));
    }

    #[test]
    fn several_plays_stay_within_the_shared_limit() {
        let usage = Usage::default();
        let game = usage.clone();
        let (_, _, window) = scripted(usage.clone(), move |_, session| {
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        for _ in 0..50 {
                            let _slot = session.enter().unwrap();
                            game.work(true);
                        }
                    });
                }
            });
            Ok(())
        });
        let plays = [1, 2, 3].map(|id| start(&window, target(&window, id)));
        let checks: Vec<_> = (0..50)
            .map(|n| window.check_version(&n.to_string(), Automatic).unwrap())
            .collect();
        checks.into_iter().for_each(|c| c.reply.wait().unwrap());
        for (_, reports) in plays {
            assert_eq!(reports.iter().last(), Some(Progress::Finished));
        }
        let peak = |c: &[AtomicUsize; 2]| c[1].load(Ordering::SeqCst);
        assert_eq!((peak(&usage.all), peak(&usage.play)), (4, 3));
        assert_eq!(window.inner.queue.usage(), (0, 0));
    }

    #[test]
    fn one_source_can_be_canceled_alone() {
        let spy = Spy::default();
        let window = spy.coordinator(2, 0).client("window", Grants::owner());
        let (attempt, mut parts) = window
            .submit(search(Sources::All, Scope::Global), Explicit)
            .unwrap();
        let tasks = window.tasks();
        assert!(tasks.iter().all(|t| t.cancelable));
        assert!(window.cancel(tasks[1].id) && !window.cancel(tasks[1].id));
        let canceled = parts.pop().unwrap().1.wait();
        assert_eq!(canceled, Err(SourceError::Canceled));
        assert!(attempt.report().is_none());
        spy.run_all();
        assert!(parts.pop().unwrap().1.wait().is_ok());
        assert_eq!(attempt.report().unwrap().outcome, Outcome::Partial);
        assert_eq!(states(&window), [State::Succeeded, State::Canceled]);
    }

    #[test]
    fn closing_ends_work_once_and_lets_saves_finish() {
        let spy = Spy::default();
        let coordinator = library(&spy);
        let window = coordinator.client("window", Grants::owner());
        window.load_library().unwrap();
        spy.run_all();
        let b = target(&window, 2);
        let running = window.check_version("1", Explicit).unwrap();
        let (attempt, _) = window
            .submit(search(Sources::All, Scope::Global), Explicit)
            .unwrap();
        let save = window.edit_instance(b, draft("B2")).unwrap();
        let all = Activity {
            game: false,
            library: true,
            other: true,
        };
        assert_eq!(coordinator.activity(), all);

        coordinator.close();
        assert_eq!(running.reply.wait(), Err(Stop::Canceled));
        assert_eq!(attempt.report().unwrap().outcome, Outcome::Canceled);
        let closing = Some(Refusal::Closing);
        assert_eq!(window.load_versions(Explicit).err(), closing);
        assert_eq!(window.select_instance(1).err(), closing);
        assert_eq!(window.play(b, |_| {}).err(), closing);
        let more = window.submit(search(Sources::All, Scope::Global), Explicit);
        assert_eq!(more.err(), closing);

        assert!(!coordinator.stopped());
        spy.run_all();
        assert!(coordinator.stopped());
        assert_eq!(save.reply.wait().unwrap().name, "B2");
        assert_eq!(coordinator.activity(), Activity::default());
        let canceled = [State::Canceled, State::Canceled, State::Canceled];
        assert_eq!(states(&window)[1..4], canceled);
        assert_eq!(spy.counts().0, 0);

        coordinator.reopen();
        assert!(window.load_versions(Explicit).is_ok());
    }

    #[test]
    fn a_lost_play_does_not_stay_active() {
        let (_, coordinator, window) = scripted(Spy::default(), |_, _| panic!("lost"));
        let (_, reports) = start(&window, target(&window, 1));
        assert!(reports.iter().last().is_none());
        eventually(|| coordinator.activity() == Activity::default());
        let lost = Progress::Failed(i18n::SETUP_INTERRUPTED.into());
        eventually(|| window.last_play().unwrap().progress == lost);
        assert!(window.play(target(&window, 1), |_| {}).is_ok());
    }

    fn eventually(done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("never happened");
    }

    #[test]
    fn closing_waits_for_writes_but_not_for_servers() {
        for (server, launched) in [(true, false), (false, false), (false, true)] {
            let (open, wait) = std::sync::mpsc::channel::<()>();
            let wait = Mutex::new(wait);
            let (_, coordinator, window) = scripted(Spy::default(), move |_, session| {
                let slot = session.enter();
                let hold = || wait.lock().unwrap().recv().unwrap();
                if launched {
                    assert!(session.launch());
                    drop(slot);
                    session.report(Progress::Running);
                    hold();
                    return Ok(());
                }
                session.report(Progress::Preparing("Held", 0, 1));
                match server {
                    true => session.cancel().waiting(hold),
                    false => hold(),
                }
                Err(Stop::Canceled)
            });
            let (_, reports) = start(&window, target(&window, 1));
            reports.recv().unwrap();
            coordinator.close();
            if server || launched {
                eventually(|| coordinator.stopped());
            } else {
                std::thread::sleep(std::time::Duration::from_millis(50));
                assert!(!coordinator.stopped());
            }
            assert_eq!(coordinator.activity().game, launched);
            if server {
                assert_eq!(plays(&window)[0].state, State::Canceled);
            }
            open.send(()).unwrap();
            let last = reports.iter().last().unwrap();
            let expected = match launched {
                true => (Progress::Finished, State::Succeeded),
                false => (Progress::Canceled, State::Canceled),
            };
            assert_eq!(last, expected.0);
            assert_eq!(window.last_play().unwrap().progress, last);
            let ended: Vec<_> = plays(&window).into_iter().map(|t| t.state).collect();
            assert_eq!(ended, [expected.1]);
            assert!(coordinator.stopped());
            assert_eq!(coordinator.activity(), Activity::default());
            let none = coordinator.client("test", Grants::default());
            assert!(none.last_play().is_none());
        }
    }
}
