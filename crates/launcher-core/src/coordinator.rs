//! The shared entry point for actions: authorization, then admission, then work.
//!
//! The host creates each [`Client`], so a request cannot name its own caller.
//! The host also runs the returned [`Part`]s on whatever executor it has.
use crate::catalog::{Loader, Page, Query, Source, SourceError};
use crate::i18n;
use std::sync::{Arc, Mutex, OnceLock};

pub trait Providers: Send + Sync {
    fn search(&self, source: Source, query: &Query) -> Result<Page, SourceError>;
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
            instances: Instances::All,
        }
    }

    fn allows(&self, scope: Scope) -> bool {
        self.search
            && match (scope, &self.instances) {
                (Scope::Global, _) | (_, Instances::All) => true,
                (Scope::Instance(id), Instances::Only(ids)) => ids.contains(&id),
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
}

impl Refusal {
    pub fn message(self) -> &'static str {
        match self {
            Self::Denied => i18n::SEARCH_DENIED,
            Self::Busy => i18n::TOO_MANY_SEARCHES,
            Self::MissingProject => i18n::INSTANCE_MISSING,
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
    pub attempt: u64,
    pub caller: String,
    /// The request as executed, with contextual filters applied.
    pub search: Search,
    pub results: Vec<(Source, SourceResult)>,
    pub outcome: Outcome,
}

#[derive(Default)]
struct Load {
    calls: usize,
    attempts: u64,
}

struct Inner {
    providers: Box<dyn Providers>,
    projects: Box<dyn Projects>,
    capacity: usize,
    load: Mutex<Load>,
}

#[derive(Clone)]
pub struct Coordinator(Arc<Inner>);

impl Coordinator {
    /// `capacity` bounds the provider calls admitted and not yet finished.
    pub fn new(
        providers: impl Providers + 'static,
        projects: impl Projects + 'static,
        capacity: usize,
    ) -> Self {
        Self(Arc::new(Inner {
            providers: Box::new(providers),
            projects: Box::new(projects),
            capacity,
            load: Mutex::default(),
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

pub struct Client {
    inner: Arc<Inner>,
    caller: String,
    grants: Grants,
}

impl Client {
    /// Admits one attempt with one part per source, or refuses the whole request.
    pub fn submit(&self, mut search: Search) -> Result<(Attempt, Vec<Part>), Refusal> {
        if !self.grants.allows(search.scope) {
            return Err(Refusal::Denied);
        }
        let sources = search.sources.list();
        let id = {
            let mut load = self.inner.load.lock().unwrap();
            if load.calls + sources.len() > self.inner.capacity {
                return Err(Refusal::Busy);
            }
            load.calls += sources.len();
            load.attempts += 1;
            load.attempts
        };
        if let Scope::Instance(instance) = search.scope {
            let Some(context) = self.inner.projects.search_context(instance) else {
                self.inner.load.lock().unwrap().calls -= sources.len();
                return Err(Refusal::MissingProject);
            };
            search.query.version = Some(context.minecraft);
            search.query.loader = context.loader;
        }
        let shared = Arc::new(Shared {
            inner: self.inner.clone(),
            id,
            caller: self.caller.clone(),
            search,
            results: Mutex::new(sources.iter().map(|_| None).collect()),
            report: OnceLock::new(),
        });
        let parts = sources
            .into_iter()
            .enumerate()
            .map(|(slot, source)| Part {
                shared: shared.clone(),
                slot,
                source,
                finished: false,
            })
            .collect();
        Ok((Attempt(shared), parts))
    }
}

struct Shared {
    inner: Arc<Inner>,
    id: u64,
    caller: String,
    search: Search,
    results: Mutex<Vec<Option<(Source, SourceResult)>>>,
    report: OnceLock<Report>,
}

pub struct Attempt(Arc<Shared>);

impl Attempt {
    pub fn id(&self) -> u64 {
        self.0.id
    }

    /// Set once, when every part has ended.
    pub fn report(&self) -> Option<&Report> {
        self.0.report.get()
    }
}

/// One source of an attempt. Dropping it unrun ends it as interrupted.
pub struct Part {
    shared: Arc<Shared>,
    slot: usize,
    source: Source,
    finished: bool,
}

impl Part {
    pub fn source(&self) -> Source {
        self.source
    }

    /// Blocks on the provider. Run it off the UI thread.
    pub fn run(mut self) -> SourceResult {
        let shared = &self.shared;
        let result = shared
            .inner
            .providers
            .search(self.source, &shared.search.query);
        self.finish(result.clone());
        result
    }

    fn finish(&mut self, result: SourceResult) {
        self.finished = true;
        let shared = &self.shared;
        shared.inner.load.lock().unwrap().calls -= 1;
        let mut slots = shared.results.lock().unwrap();
        slots[self.slot] = Some((self.source, result));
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
        let _ = shared.report.set(Report {
            attempt: shared.id,
            caller: shared.caller.clone(),
            search: shared.search.clone(),
            results,
            outcome,
        });
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if !self.finished {
            self.finish(Err(SourceError::Interrupted));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Clone, Default)]
    struct Spy {
        searches: Arc<AtomicUsize>,
        reads: Arc<AtomicUsize>,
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

    impl Spy {
        fn coordinator(&self, capacity: usize) -> Coordinator {
            Coordinator::new(self.clone(), self.clone(), capacity)
        }
        fn counts(&self) -> (usize, usize) {
            (
                self.searches.load(Ordering::SeqCst),
                self.reads.load(Ordering::SeqCst),
            )
        }
    }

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
            instances: Instances::Only(ids.to_vec()),
        }
    }

    #[test]
    fn denials_touch_nothing() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(4);
        let none = coordinator.client("test", Grants::default());
        let b_only = coordinator.client("test", only(&[2]));
        for (client, scope) in [
            (&none, Scope::Global),
            (&none, Scope::Instance(2)),
            (&b_only, Scope::Instance(1)),
            (&b_only, Scope::Instance(99)),
        ] {
            let refused = client.submit(search(Sources::All, scope));
            assert_eq!(refused.err(), Some(Refusal::Denied));
        }
        assert_eq!(spy.counts(), (0, 0));
    }

    #[test]
    fn context_is_read_only_after_approval() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(2);
        let client = coordinator.client("test", only(&[2, 3]));
        let missing = client.submit(search(Sources::All, Scope::Instance(3)));
        assert_eq!(missing.err(), Some(Refusal::MissingProject));
        assert_eq!(spy.counts(), (0, 1));

        let (attempt, parts) = client
            .submit(search(Sources::All, Scope::Instance(2)))
            .unwrap();
        parts.into_iter().for_each(|p| drop(p.run()));
        let report = attempt.report().unwrap();
        assert_eq!(report.search.scope, Scope::Instance(2));
        assert_eq!(report.search.query.version.as_deref(), Some("1.21.1"));
        assert_eq!(report.search.query.loader, Some(Loader::NeoForge));
        assert_eq!(spy.counts(), (2, 2));
    }

    #[test]
    fn admission_is_bounded_and_recovers() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(2);
        let client = coordinator.client("test", Grants::owner());
        let one = search(Sources::One(Source::Modrinth), Scope::Global);
        let (first, mut parts) = client.submit(one.clone()).unwrap();
        let both = search(Sources::All, Scope::Instance(2));
        assert_eq!(client.submit(both).err(), Some(Refusal::Busy));
        assert_eq!(spy.counts(), (0, 0));
        parts.pop().unwrap().run().unwrap();
        assert_eq!(first.report().unwrap().outcome, Outcome::Succeeded);
        let (second, _parts) = client.submit(search(Sources::All, Scope::Global)).unwrap();
        assert_ne!(first.id(), second.id());
    }

    #[test]
    fn each_attempt_ends_once_with_results_per_source() {
        let spy = Spy::default();
        let coordinator = spy.coordinator(2);
        let client = coordinator.client("window", Grants::owner());
        let (attempt, mut parts) = client.submit(search(Sources::All, Scope::Global)).unwrap();
        // The second source answers first and the first is still pending.
        assert!(parts.pop().unwrap().run().is_err());
        assert!(attempt.report().is_none());
        assert!(parts.pop().unwrap().run().is_ok());
        let report = attempt.report().unwrap();
        assert_eq!(report.outcome, Outcome::Partial);
        assert_eq!(report.caller, "window");
        assert_eq!(report.results[0].0, Source::Modrinth);
        assert_eq!(report.results[1].1, Err(SourceError::MissingKey));

        // Abandoned work still ends and frees its capacity.
        let (dropped, parts) = client.submit(search(Sources::All, Scope::Global)).unwrap();
        drop(parts);
        assert_eq!(dropped.report().unwrap().outcome, Outcome::Failed);
        assert!(client.submit(search(Sources::All, Scope::Global)).is_ok());
    }
}
