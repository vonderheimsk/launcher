use super::*;
use crate::closing::{
    Closing,
    tests::{Shown, act, gone, shown},
};
use launcher_core::{
    accounts::{AccountChange, Roster},
    catalog::{Listing, Page, Query, Source, SourceError},
    coordinator::{Permission, Providers, Scope, Search, Sources},
    jvm::JvmSettings,
    library::{Contents, Layout, Revision, Store, Target},
    play::{Games, Session},
    runs::Run,
    tasks::Task,
};
use std::{
    collections::{BTreeMap, HashSet},
    sync::{Mutex, atomic::AtomicUsize, mpsc::channel},
};

#[derive(Default)]
pub(super) struct Held {
    held: Mutex<HashSet<String>>,
    failing: AtomicBool,
    busy: AtomicUsize,
    peak: AtomicUsize,
    reads: AtomicUsize,
    calls: Mutex<Vec<String>>,
    games: Mutex<Vec<(i64, Revision)>>,
}

/// Every server and game. A held name waits until it is released.
#[derive(Clone, Default)]
pub(super) struct World(Arc<Held>);

impl World {
    pub(super) fn hold(&self, name: &str) {
        self.0.held.lock().unwrap().insert(name.into());
    }
    pub(super) fn free(&self, name: &str) {
        self.0.held.lock().unwrap().remove(name);
    }
    fn is_held(&self, name: &str) -> bool {
        self.0.held.lock().unwrap().contains(name)
    }
    fn work(&self, name: &str, stop: impl Fn() -> bool) {
        let busy = self.0.busy.fetch_add(1, Ordering::SeqCst) + 1;
        self.0.peak.fetch_max(busy, Ordering::SeqCst);
        while self.is_held(name) && !stop() {
            std::thread::sleep(Duration::from_millis(5));
        }
        self.0.busy.fetch_sub(1, Ordering::SeqCst);
    }
    pub(super) fn called(&self, name: &str) -> usize {
        let calls = self.0.calls.lock().unwrap();
        calls.iter().filter(|call| *call == name).count()
    }
    fn total(&self) -> usize {
        self.0.calls.lock().unwrap().len() + self.0.reads.load(Ordering::SeqCst)
    }
}

impl Providers for World {
    fn search(&self, source: Source, query: &Query) -> SourceResult {
        self.0.calls.lock().unwrap().push(source.name().into());
        self.work(source.name(), || false);
        if source == Source::CurseForge && self.0.failing.load(Ordering::SeqCst) {
            return Err(SourceError::Unreachable);
        }
        let item = Listing {
            source,
            id: "a".into(),
            slug: "mod-a".into(),
            title: format!("{} {}", source.name(), query.text),
            summary: String::new(),
            author: String::new(),
            downloads: 0,
        };
        Ok(Page {
            items: vec![item],
            more: false,
        })
    }
}

impl Versions for World {
    fn listed(&self, _: &str) -> bool {
        true
    }
    fn load(&self, _: &Cancel) -> Result<Catalog, String> {
        let version = |id: &str| Version {
            id: id.into(),
            kind: Kind::Release,
        };
        Ok(Catalog {
            versions: vec![version("1.21.1"), version("1.20.6")],
            cached: false,
        })
    }
    fn check(&self, id: &str, _: &Cancel) -> Result<(), String> {
        self.0.calls.lock().unwrap().push(id.into());
        self.work(id, || false);
        Ok(())
    }
}

impl Games for World {
    fn play(&self, item: &Instance, _: &JvmSettings, session: &Session) -> Result<(), Stop> {
        let files = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..session.workers() {
                scope.spawn(|| {
                    while files.fetch_add(1, Ordering::SeqCst) < 9 {
                        let Some(_slot) = session.enter() else { return };
                        self.work("setup", || session.cancel().stopped());
                        session.report(Progress::Preparing("Files", 1, 9));
                    }
                });
            }
        });
        if !session.launch() {
            return Err(Stop::Canceled);
        }
        let started = (item.id, item.revision());
        self.0.games.lock().unwrap().push(started);
        session.report(Progress::Running);
        while self.is_held("game") {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

pub(super) struct Counted(pub LibraryStore, pub World);

impl Counted {
    fn count(&self) -> &LibraryStore {
        self.1.0.reads.fetch_add(1, Ordering::SeqCst);
        &self.0
    }
}

impl Store for Counted {
    fn load(&self, only: Option<&[i64]>) -> Result<Vec<Instance>, Stop> {
        self.count().load(only)
    }
    fn create(&self, draft: &Draft, select: bool) -> Result<Instance, String> {
        self.count().create(draft, select)
    }
    fn edit(&self, target: Target, draft: &Draft) -> Result<Instance, Stop> {
        self.count().edit(target, draft)
    }
    fn resolve(&self, target: Target, select: bool) -> Result<Instance, Stop> {
        self.count().resolve(target, select)
    }
    fn delete(&self, target: Target) -> Result<(), Stop> {
        self.count().delete(target)
    }
    fn contents(&self, instance: i64) -> Result<Contents, Stop> {
        self.count().contents(instance)
    }
    fn open_folder(&self, instance: i64) -> Result<(), Stop> {
        self.count().open_folder(instance)
    }
    fn open_library_folder(&self) -> Result<(), String> {
        self.count().open_library_folder()
    }
    fn layout(&self) -> Result<Layout, String> {
        self.count().layout()
    }
    fn keep_layout(&self, layout: Layout) -> Result<(), String> {
        self.count().keep_layout(layout)
    }
    fn select(&self, instance: i64) -> Result<(), String> {
        self.count().select(instance)
    }
    fn accounts(&self) -> Result<Roster, String> {
        self.count().accounts()
    }
    fn change_accounts(&self, change: &AccountChange) -> Result<(Vec<Instance>, Roster), String> {
        self.count().change_accounts(change)
    }
    fn defaults(&self) -> Result<JvmSettings, String> {
        self.count().defaults()
    }
    fn edit_defaults(&self, values: &JvmSettings) -> Result<(), String> {
        self.count().edit_defaults(values)
    }
    fn runs(&self) -> Result<Vec<Run>, String> {
        self.count().runs()
    }
    fn save_run(&self, run: &Run) -> Result<i64, String> {
        self.0.save_run(run)
    }
}

/// The last state and every state seen.
pub(super) type Seen = (Task, Vec<String>);

#[derive(Clone, Default)]
pub(super) struct Trace {
    actions: Arc<Mutex<Vec<String>>>,
    pub(super) tasks: Arc<Mutex<BTreeMap<u64, Seen>>>,
}

impl Trace {
    pub(super) fn note(&self, step: usize, actor: &str, action: &str, target: &str, effect: &str) {
        let mut rows = self.actions.lock().unwrap();
        let n = rows.len() + 1;
        rows.push(format!(
            "| {n} | {step} | {actor} | `{action}` | {target} | {effect} |"
        ));
    }
    pub(super) fn watch(&self, owner: &Client) {
        let mut tasks = self.tasks.lock().unwrap();
        for task in owner.tasks() {
            let state = format!("{:?}", task.state);
            let (last, states) = tasks
                .entry(task.id.get())
                .or_insert_with(|| (task.clone(), vec![]));
            if states.last() != Some(&state) {
                states.push(state);
            }
            *last = task;
        }
    }
    pub(super) fn write(&self, variable: &str, note: &str) {
        let Ok(path) = std::env::var(variable) else {
            return;
        };
        let mut text = format!(
            "Build {}{note}\n\n| Order | Step | Actor | Action | Target | Observed |\n| --- | --- | --- | --- | --- | --- |\n",
            metadata::VERSION
        );
        text += &self.actions.lock().unwrap().join("\n");
        text += "\n\n| Task | Attempt | Actor | Work | States seen |\n| --- | --- | --- | --- | --- |\n";
        for (id, (task, states)) in &*self.tasks.lock().unwrap() {
            let attempt = task.attempt.map_or("—".into(), |a| digits(&a));
            let work = tasks::title(&task.work, &[]);
            text += &format!(
                "| {id} | {attempt} | {} | {work} | {} |\n",
                task.caller,
                states.join(" → ")
            );
        }
        std::fs::write(path, text).unwrap();
    }
}

fn digits(value: &impl std::fmt::Debug) -> String {
    let text = format!("{value:?}");
    text.chars().filter(char::is_ascii_digit).collect()
}

pub(super) fn place(target: Target) -> String {
    let revision = digits(&target.revision);
    format!("{} @ {}", target.instance, &revision[..6])
}

fn window_act(shown: &Shown, action: WindowAction, cx: &mut AsyncApp) {
    act(shown, cx, |app, window, cx| app.act(action, window, cx));
}

fn summary(shown: &Shown, cx: &mut AsyncApp) -> String {
    shown.1.read_with(cx, |app, _| app.counts())
}

fn play(shown: &Shown, id: i64, cx: &mut AsyncApp) -> Target {
    let mut target = None;
    act(shown, cx, |app, _, cx| {
        app.sync();
        let item = app.items.iter().find(|i| i.id == id).unwrap().clone();
        let client = app.client.clone();
        app.start(&client, &item, cx).unwrap();
        target = Some(item.target());
    });
    target.unwrap()
}

async fn wait(cx: &mut AsyncApp, done: impl Fn() -> bool) {
    for _ in 0..200 {
        if done() {
            return;
        }
        let pause = Duration::from_millis(20);
        cx.background_executor().timer(pause).await;
    }
    panic!("never happened");
}

struct Demo {
    world: World,
    trace: Trace,
    owner: Client,
    client: Client,
    shared: Coordinator,
}

/// The table in the M001 specification.
async fn demonstrate(demo: &Demo, cx: &mut AsyncApp) -> Vec<Instance> {
    let Demo {
        world,
        trace,
        owner,
        client,
        shared,
    } = demo;
    let first = shown(cx).await;
    until(first.0, &first.1, cx, |app| app.ready()).await;
    let account = owner.create_account("Player_01").unwrap();
    account.reply.await.unwrap();
    for (name, pack) in [("Vanilla", false), ("Pack", true)] {
        let draft = Draft {
            name: name.into(),
            account: None,
            place: None,
            config: Configuration::reference(pack),
        };
        let created = owner.create_instance(name, draft).unwrap();
        created.reply.await.unwrap();
    }
    act(&first, cx, |app, _, _| {
        app.sync();
        app.form = None;
    });
    let mut profiles = owner.library().unwrap();
    profiles.sort_by_key(|item| item.id);
    let (modrinth, curseforge) = (Source::Modrinth.name(), Source::CurseForge.name());

    // 1
    assert_eq!(summary(&first, cx), i18n::NO_TASKS);
    world.hold(modrinth);
    window_act(&first, WindowAction::Show(View::Discover), cx);
    let active = summary(&first, cx);
    assert_ne!(active, i18n::NO_TASKS);
    let of_user = owner.tasks().pop().unwrap();
    let Work::Search { query, .. } = of_user.work else {
        panic!("not a search")
    };
    trace.note(1, "window", "view.show", "—", &active);
    let search = Search {
        sources: Sources::All,
        query,
        scope: Scope::Global,
    };
    let (attempt, parts) = client.submit(search.clone(), Priority::Explicit).unwrap();
    let mut parts = parts.into_iter();
    let (slow, quick) = (parts.next().unwrap(), parts.next().unwrap());
    let theirs = quick.1.await.unwrap();
    until(first.0, &first.1, cx, |app| {
        app.discover.found(Source::CurseForge).is_some()
    })
    .await;
    let mine = |source, cx: &mut AsyncApp| {
        let found = first.1.read_with(cx, |app, _| app.discover.found(source));
        found.unwrap()
    };
    assert_eq!(mine(Source::CurseForge, cx), theirs.items);
    assert!(attempt.report().is_none());
    let effect = "same CurseForge result in both clients, Modrinth still waiting";
    trace.note(1, "client", "catalog.search", "—", effect);

    // 2
    world.hold("1.20.6");
    window_act(&first, WindowAction::Show(View::Home), cx);
    window_act(&first, WindowAction::OpenDraft(None), cx);
    window_act(&first, WindowAction::OpenVersions, cx);
    window_act(&first, WindowAction::ChooseVersion("1.20.6".into()), cx);
    wait(cx, || world.called("1.20.6") == 1).await;
    window_act(&first, WindowAction::CloseVersions, cx);
    world.free("1.20.6");
    settle(first.0, cx).await;
    first.1.read_with(cx, |app, _| {
        let config = &app.form.as_ref().unwrap().config;
        assert_eq!(config.minecraft, metadata::GAME_VERSION);
    });
    window_act(&first, WindowAction::DiscardDraft, cx);
    let effect = "check canceled by Back, draft unchanged";
    trace.note(2, "window", "versions.choose", "1.20.6", effect);
    let mut checks = vec![];
    for id in ["1.19", "1.18", "1.17"] {
        world.hold(id);
        checks.push(client.check_version(id, Priority::Explicit).unwrap());
    }
    world.hold("game");
    let played = play(&first, 2, cx);
    settle(first.0, cx).await;
    let waiting = summary(&first, cx);
    assert!(
        waiting.contains("running") && waiting.contains("waiting"),
        "{waiting}"
    );
    for view in [View::Discover, View::Home] {
        window_act(&first, WindowAction::Show(view), cx);
        settle(first.0, cx).await;
        assert_eq!(summary(&first, cx), waiting);
    }
    owner.select_instance(1).unwrap();
    until(first.0, &first.1, cx, |app| app.items[0].id == 1).await;
    trace.note(2, "window", "game.play", &place(played), &waiting);
    for id in ["1.19", "1.18", "1.17"] {
        world.free(id);
    }
    world.free(modrinth);
    for check in checks {
        assert_eq!(check.reply.await, Ok(()));
    }
    let theirs = slow.1.await.unwrap();
    until(first.0, &first.1, cx, |app| {
        app.running() && app.discover.found(Source::Modrinth).is_some()
    })
    .await;
    assert_eq!(mine(Source::Modrinth, cx), theirs.items);
    let games = vec![(played.instance, played.revision)];
    assert_eq!(*world.0.games.lock().unwrap(), games);
    let effect = "the game opened with the requested instance and revision";
    trace.note(2, "owner", "library.select", "1", effect);

    // 3
    world.hold("1.16");
    let ours = owner.check_version("1.16", Priority::Explicit).unwrap();
    let theirs = client.check_version("1.16", Priority::Explicit).unwrap();
    wait(cx, || world.called("1.16") == 1).await;
    assert!(owner.cancel(ours.task));
    world.free("1.16");
    assert_eq!(theirs.reply.await, Ok(()));
    assert_eq!(ours.reply.await, Err(Stop::Canceled));
    assert_eq!(world.called("1.16"), 1);
    let effect = "one check served the other client";
    trace.note(3, "window", "task.cancel", "1.16", effect);
    world.0.failing.store(true, Ordering::SeqCst);
    window_act(&first, WindowAction::Show(View::Discover), cx);
    window_act(&first, WindowAction::SearchCatalog("demo".into()), cx);
    let last = |source: Source| {
        let tasks = owner.tasks().into_iter().rev();
        let mut found =
            tasks.filter(|t| matches!(&t.work, Work::Search { source: s, .. } if *s == source));
        found.next().unwrap()
    };
    wait(cx, || {
        let ended = |source| !last(source).state.active();
        ended(Source::CurseForge) && ended(Source::Modrinth)
    })
    .await;
    settle(first.0, cx).await;
    let (failed, kept) = (last(Source::CurseForge), mine(Source::Modrinth, cx));
    assert!(matches!(failed.state, State::Failed(_)));
    trace.note(3, "window", "catalog.search", "demo", "CurseForge failed");
    world.0.failing.store(false, Ordering::SeqCst);
    let calls = world.called(modrinth);
    window_act(&first, WindowAction::RetryTask(failed.id), cx);
    wait(cx, || last(Source::CurseForge).state == State::Succeeded).await;
    let retried = last(Source::CurseForge);
    assert!(retried.id != failed.id && retried.attempt != failed.attempt);
    assert!(owner.tasks().contains(&failed));
    assert_eq!(
        (world.called(modrinth), mine(Source::Modrinth, cx)),
        (calls, kept)
    );
    let effect = "new attempt succeeded, the failure and the Modrinth result were kept";
    trace.note(3, "window", "task.retry", curseforge, effect);
    world.free("game");
    until(first.0, &first.1, cx, |app| app.job().is_none()).await;

    // 4
    let outsider = shared.client("outsider", Grants::default());
    let refused = |outsider: &Client| {
        let before = world.total();
        assert_eq!(outsider.load_library().err(), Some(Refusal::Denied));
        assert_eq!(outsider.play(played, |_| {}).err(), Some(Refusal::Denied));
        let search = outsider.submit(search.clone(), Priority::Explicit);
        assert_eq!(search.err(), Some(Refusal::Denied));
        assert!(outsider.library().is_none_or(|items| items.is_empty()));
        assert!(outsider.tasks().is_empty() && outsider.last_play().is_none());
        assert_eq!(world.total(), before);
    };
    refused(&outsider);
    let guest = Grants {
        versions: true,
        ..Grants::default()
    };
    let guest = shared.client("guest", guest);
    let mut held = vec![];
    for n in 0..4 {
        world.hold(&format!("held-{n}"));
        let id = format!("held-{n}");
        held.push(owner.check_version(&id, Priority::Explicit).unwrap());
    }
    wait(cx, || world.called("held-3") == 1).await;
    let revoked = guest.check_version("secret", Priority::Explicit).unwrap();
    for n in 0..LIMITS.waiting - 1 {
        let id = format!("wait-{n}");
        held.push(owner.check_version(&id, Priority::Explicit).unwrap());
    }
    let full = owner.check_version("more", Priority::Explicit);
    assert_eq!(full.err(), Some(Refusal::Busy));
    refused(&outsider);
    let effect = "denied with an idle and a full queue: no read, no task shown";
    trace.note(4, "outsider", "library.load, game.play", "2", effect);
    let revoke = owner.revoke_access(guest.id(), Permission::Versions);
    assert_eq!(revoke, Ok(true));
    assert_eq!(revoked.reply.await, Err(Stop::Canceled));
    for n in 0..4 {
        world.free(&format!("held-{n}"));
    }
    for check in held {
        assert_eq!(check.reply.await, Ok(()));
    }
    assert_eq!((world.called("secret"), world.called("more")), (0, 0));
    assert!(guest.tasks().is_empty());
    let effect = "queued check of the guest canceled, never requested";
    trace.note(4, "window", "access.revoke", "guest", effect);

    // 5
    world.hold("setup");
    let target = play(&first, 1, cx);
    window_act(&first, WindowAction::CloseWindow, cx);
    assert!(
        first
            .1
            .read_with(cx, |app, _| app.closing == Some(Closing::Asking))
    );
    window_act(&first, WindowAction::AnswerClose(CloseAnswer::Keep), cx);
    drop(first);
    gone(cx).await;
    world.hold("game");
    world.free("setup");
    wait(cx, || world.0.games.lock().unwrap().len() == 2).await;
    assert_eq!(client.act(WindowAction::ShowWindow).await, Ok(()));
    let second = shown(cx).await;
    until(second.0, &second.1, cx, |app| app.running()).await;
    let effect = "finished in background, the game opened once, the window returned";
    trace.note(5, "window", "window.close.answer", &place(target), effect);
    world.free("game");
    until(second.0, &second.1, cx, |app| app.job().is_none()).await;
    assert_eq!(world.0.games.lock().unwrap()[1], (1, target.revision));
    let failures = second.1.read_with(cx, |app, _| {
        let failed = |t: &Task| matches!(t.state, State::Failed(_));
        app.client.tasks().iter().any(failed)
    });
    let idle = summary(&second, cx);
    let rest = idle.replace(i18n::NO_TASKS, "");
    assert!(!rest.contains("running") && !rest.contains("waiting"));
    assert!(failures || idle == i18n::NO_TASKS);
    trace.note(5, "window", "—", "—", &format!("at rest: {idle}"));

    world.hold("setup");
    let target = play(&second, 2, cx);
    settle(second.0, cx).await;
    window_act(&second, WindowAction::CloseWindow, cx);
    trace.watch(owner);
    let effect = "canceled, no game opened, the process ended";
    trace.note(5, "window", "window.close.answer", &place(target), effect);
    window_act(&second, WindowAction::AnswerClose(CloseAnswer::Cancel), cx);
    profiles
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn the_integrated_demonstration() {
    let root = std::env::temp_dir().join(format!("launcher-demo-{}", std::process::id()));
    let data = root.clone();
    let (world, trace) = (World::default(), Trace::default());
    let (fake, log) = (world.clone(), trace.clone());
    let (done, finished) = channel();
    gpui_platform::application().run(move |cx| {
        gpui_component::init(cx);
        tasks::bind_keys(cx);
        let shared = Coordinator::new(
            fake.clone(),
            fake.clone(),
            NoProjectReader,
            Counted(LibraryStore::new(Ok(data)), fake.clone()),
            fake.clone(),
            LIMITS,
            Box::new(|job| drop(std::thread::spawn(job))),
        );
        crate::closing::run(shared.clone(), None, cx);
        let demo = Demo {
            world: fake,
            trace: log,
            owner: shared.owner("window"),
            client: shared.client("client", Grants::owner()),
            shared,
        };
        let (watched, watcher) = (demo.owner.clone(), demo.trace.clone());
        std::thread::spawn(move || {
            loop {
                watcher.watch(&watched);
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        cx.spawn(async move |cx| {
            let profiles = demonstrate(&demo, cx).await;
            done.send((demo.owner, profiles)).unwrap();
        })
        .detach();
    });
    let (owner, profiles) = finished.try_recv().unwrap();
    trace.watch(&owner);
    let mut kept = owner.library().unwrap();
    kept.sort_by_key(|item| item.id);
    assert_eq!(kept, profiles);
    assert_eq!(world.0.games.lock().unwrap().len(), 2);
    let peak = world.0.peak.load(Ordering::SeqCst);
    assert_eq!(peak, LIMITS.running);
    let tasks = trace.tasks.lock().unwrap();
    assert!(tasks.values().all(|(task, _)| !task.state.active()));
    let mut setups = tasks.values().map(|(task, _)| task).rev();
    let last = setups.find(|task| matches!(task.work, Work::Prepare { .. }));
    assert_eq!(last.unwrap().state, State::Canceled);
    // No identifier was skipped, so every admitted task is listed.
    assert!(tasks.keys().copied().eq(1..=tasks.len() as u64));
    drop(tasks);
    let note = format!(" · peak {peak} of {} slots", LIMITS.running);
    trace.write("LAUNCHER_TRACE", &note);
    let _ = std::fs::remove_dir_all(root);
}
