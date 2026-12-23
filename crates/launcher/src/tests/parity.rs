use super::*;
use crate::closing::{
    Closing,
    tests::{Shown, act, gone, shown},
};
use launcher_core::{
    catalog::{Category, Listing, Loader, Page, Query, Source, SourceError},
    coordinator::{
        CatalogFilter, Done, Layout, Permission, Providers, Side, Turn, VersionFilter, View,
        WindowArea,
    },
    play::{Games, Session},
};
use std::sync::mpsc::channel;

/// Every server and game of the test. The flags hold a request until they change.
#[derive(Clone, Default)]
struct Fake {
    hold_search: Arc<AtomicBool>,
    hold_check: Arc<AtomicBool>,
}

fn hold(flag: &AtomicBool) {
    while flag.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(5));
    }
}

impl Providers for Fake {
    fn search(&self, source: Source, _: &Query) -> SourceResult {
        hold(&self.hold_search);
        if source == Source::CurseForge {
            return Err(SourceError::Unreachable);
        }
        let item = Listing {
            source,
            id: "a".into(),
            slug: "mod-a".into(),
            title: "A".into(),
            summary: String::new(),
            author: String::new(),
            downloads: 0,
        };
        Ok(Page {
            items: vec![item],
            more: true,
        })
    }
}

impl Versions for Fake {
    fn listed(&self, _: &str) -> bool {
        true
    }
    fn load(&self, _: &Cancel) -> Result<Catalog, String> {
        let version = |n| Version {
            id: format!("1.{n}"),
            kind: Kind::Release,
        };
        Ok(Catalog {
            versions: (10..22).map(version).collect(),
            cached: false,
        })
    }
    fn check(&self, id: &str, _: &Cancel) -> Result<(), String> {
        hold(&self.hold_check);
        match id {
            "bad" => Err("bad version".into()),
            _ => Ok(()),
        }
    }
}

impl Games for Fake {
    fn play(&self, _: &Instance, _: &Session) -> Result<(), Stop> {
        Err(Stop::Failed("no game".into()))
    }
}

fn describe(app: &Launcher, cx: &gpui::App) -> String {
    let form = app.form.as_ref().map(|form| {
        let (name, player) = (form.name.read(cx).value(), form.player.read(cx).value());
        let target = form.target.map(|target| target.instance);
        let label = form.config.label();
        let (saving, stale) = (form.saving, form.stale);
        format!("{name} {player} {label} {target:?} {saving} {stale}")
    });
    let library = app.search.read(cx).value();
    let (discover, versions) = (app.discover.describe(cx), app.versions.describe(cx));
    let (list, tasks, top) = (app.list_view, app.tasks_open, app.tasks_top);
    let (asking, message) = (app.closing.is_some(), &app.message);
    format!(
        "{library} {list} {form:?} | {versions} | {discover} | {tasks} {top} {asking} {message}"
    )
}

fn seen(shown: &Shown, cx: &mut AsyncApp) -> String {
    shown.1.read_with(cx, describe)
}

enum Step {
    Do(WindowAction, Done),
    /// The last failed task of this kind.
    Retry(fn(&Work) -> bool),
    /// Someone else saves the instance while its form is open here.
    Outdate,
    Play,
}

/// One session that reaches every action, with the controls that are hidden or disabled.
fn session() -> Vec<Step> {
    use Refusal::{InvalidArea, MissingProject, NotListed, Unavailable};
    use Step::*;
    use WindowAction::*;
    let ok = |action| Do(action, Ok(()));
    let no = |action| Do(action, Err(Unavailable));
    let name = |text: &str| SetDraft(Field::Name(text.into()));
    let pack = |on| SetDraft(Field::Pack(on));
    let project = |id: &str| OpenProject {
        source: Source::Modrinth,
        id: id.into(),
    };
    let area = |x, width| {
        SetBounds(WindowArea {
            x,
            y: 0.,
            width,
            height: 600.,
        })
    };
    vec![
        ok(ArrangeLibrary(Layout::List)),
        ok(FilterLibrary("a".into())),
        no(ReloadDraft),
        no(DiscardDraft),
        no(name("B")),
        no(OpenVersions),
        Do(OpenDraft(Some(9)), Err(MissingProject)),
        ok(OpenDraft(Some(1))),
        no(OpenVersions),
        no(pack(true)),
        ok(name("B")),
        no(ReloadDraft),
        Outdate,
        ok(ReloadDraft),
        ok(DiscardDraft),
        ok(OpenDraft(None)),
        ok(SetDraft(Field::Player("Someone".into()))),
        ok(pack(true)),
        no(OpenVersions),
        ok(pack(false)),
        no(FilterVersions(VersionFilter::Kind(None))),
        no(PageVersions(Turn::Next)),
        no(LoadVersions),
        no(CloseVersions),
        no(ChooseVersion("1.20".into())),
        ok(OpenVersions),
        no(PageVersions(Turn::Previous)),
        ok(PageVersions(Turn::Next)),
        no(PageVersions(Turn::Next)),
        ok(PageVersions(Turn::Previous)),
        ok(FilterVersions(VersionFilter::Kind(None))),
        ok(FilterVersions(VersionFilter::Text("1.2".into()))),
        ok(LoadVersions),
        ok(ChooseVersion("bad".into())),
        Retry(|work| matches!(work, Work::CheckVersion(_))),
        ok(CloseVersions),
        ok(OpenVersions),
        ok(ChooseVersion("1.20".into())),
        ok(DiscardDraft),
        no(SearchCatalog("way".into())),
        no(FilterCatalog(CatalogFilter::Downloads(true))),
        no(PageCatalog(Turn::Next)),
        no(project("a")),
        ok(Show(View::Discover)),
        no(RetrySource(Source::Modrinth)),
        ok(RetrySource(Source::CurseForge)),
        no(PageCatalog(Turn::Previous)),
        ok(PageCatalog(Turn::Next)),
        ok(PageCatalog(Turn::Previous)),
        ok(SearchCatalog("way".into())),
        ok(FilterCatalog(CatalogFilter::Source(Some(Source::Modrinth)))),
        ok(FilterCatalog(CatalogFilter::Version(None))),
        no(FilterCatalog(CatalogFilter::Version(Some("9".into())))),
        ok(FilterCatalog(CatalogFilter::Loader(Some(Loader::Fabric)))),
        ok(FilterCatalog(CatalogFilter::Category(Some(
            Category::Magic,
        )))),
        ok(FilterCatalog(CatalogFilter::Downloads(true))),
        ok(project("a")),
        Do(project("b"), Err(NotListed)),
        ok(FilterCatalog(CatalogFilter::Source(None))),
        Retry(|work| matches!(work, Work::Search { .. })),
        ok(ShowTasks(true)),
        ok(PlaceTasks(Side::Top)),
        ok(Show(View::Home)),
        ok(ShowTasks(false)),
        Play,
        Retry(|work| matches!(work, Work::Prepare { .. })),
        Do(area(0., 100.), Err(InvalidArea)),
        Do(area(f32::NAN, 700.), Err(InvalidArea)),
        Do(area(-1e6, 700.), Err(InvalidArea)),
    ]
}

async fn pause(cx: &mut AsyncApp) {
    // The window shows changes up to 100 ms late.
    cx.background_executor()
        .timer(Duration::from_millis(130))
        .await;
}

/// `None` uses the controls of the window.
async fn run(
    shown: &Shown,
    client: Option<&Client>,
    action: WindowAction,
    cx: &mut AsyncApp,
) -> Done {
    let done = match client {
        Some(client) => client.act(action).await,
        None => {
            let mut done = Ok(());
            act(shown, cx, |app, window, cx| {
                let order = app.client.order(action);
                done = order.run(|by, action| app.perform(by, action, window, cx));
            });
            done
        }
    };
    pause(cx).await;
    done
}

async fn play_session(
    shown: &Shown,
    client: Option<&Client>,
    owner: &Client,
    cx: &mut AsyncApp,
) -> Vec<String> {
    // The same start for both clients.
    act(shown, cx, |app, window, cx| {
        *app = Launcher::new(app.coordinator.clone(), app.client.last_play(), window, cx);
        app.browse = |url, cx| cx.set_global(Opened(url.into()));
        cx.set_global(Opened::default());
    });
    pause(cx).await;
    let mut log = vec![];
    for step in session() {
        let entry = match step {
            Step::Do(action, expected) => {
                let entry = action.id().to_string();
                let label = format!("{action:?}");
                assert_eq!(run(shown, client, action, cx).await, expected, "{label}");
                entry
            }
            Step::Retry(of) => {
                let failed = |t: &launcher_core::tasks::Task| matches!(t.state, State::Failed(_));
                let tasks = owner.tasks();
                let task = tasks.iter().rev().find(|t| failed(t) && of(&t.work));
                let task = task.unwrap().clone();
                let action = WindowAction::RetryTask(task.id);
                let done = run(shown, client, action, cx).await;
                assert_eq!(done, Ok(()), "{:?} {}", task.work, seen(shown, cx));
                let new = owner.tasks().into_iter().rev().find(|t| of(&t.work));
                let new = new.filter(|new| new.id.get() > task.id.get());
                // The work belongs to whoever asked for it.
                let caller = client.map_or("window", |_| "test");
                assert_eq!(new.unwrap().caller, caller, "{:?}", task.work);
                "task.retry".into()
            }
            Step::Outdate => {
                let item = owner.library().unwrap()[0].clone();
                let player = if item.player == "First" {
                    "Other"
                } else {
                    "First"
                };
                let draft = Draft {
                    name: item.name.clone(),
                    player: player.into(),
                    config: item.config.clone(),
                };
                let edit = owner.edit_instance(item.target(), draft).unwrap();
                edit.reply.await.unwrap();
                act(shown, cx, |app, window, cx| app.save(window, cx));
                pause(cx).await;
                shown.1.read_with(cx, |app, _| {
                    assert!(app.form.as_ref().unwrap().stale);
                });
                "outdated".into()
            }
            Step::Play => {
                act(shown, cx, |app, _, cx| {
                    let (client, item) = (app.client.clone(), app.items[0].clone());
                    app.start(&client, &item, cx).unwrap();
                });
                pause(cx).await;
                "play".into()
            }
        };
        let opened = cx.update(|cx| cx.global::<Opened>().0.clone());
        let state = seen(shown, cx).replace("Other", "First");
        log.push(format!("{entry}: {state} {opened}"));
    }
    log
}

#[derive(Default)]
struct Opened(String);

impl gpui::Global for Opened {}

async fn type_in(shown: &Shown, key: &'static str, cx: &mut AsyncApp) {
    act(shown, cx, |app, window, cx| {
        let name = app.form.as_ref().unwrap().name.clone();
        name.update(cx, |input, cx| input.focus(window, cx));
    });
    settle(shown.0, cx).await;
    press(shown.0, key, cx).await;
}

/// The form that opens by itself is free until the user changes it.
async fn first_form(shown: &Shown, client: &Client, cx: &mut AsyncApp) {
    let name = |text: &str| WindowAction::SetDraft(Field::Name(text.into()));
    assert_eq!(run(shown, Some(client), name("Free"), cx).await, Ok(()));
    let discard = run(shown, Some(client), WindowAction::DiscardDraft, cx).await;
    assert_eq!(discard, Err(Refusal::Unavailable));
    type_in(shown, "x", cx).await;
    let before = seen(shown, cx);
    assert!(before.contains("Freex"));
    let taken = run(shown, Some(client), name("Mine"), cx).await;
    assert_eq!(taken, Err(Refusal::FormInUse));
    assert_eq!(seen(shown, cx), before);
}

async fn forms(shown: &Shown, fake: &Fake, clients: [&Client; 2], cx: &mut AsyncApp) {
    use WindowAction::*;
    let [client, other] = clients;
    let name = |text: &str| SetDraft(Field::Name(text.into()));
    let in_use = Err(Refusal::FormInUse);

    // Started by the user, with a version being checked.
    for action in [OpenDraft(None), name("Mine"), OpenVersions] {
        assert_eq!(run(shown, None, action, cx).await, Ok(()));
    }
    fake.hold_check.store(true, Ordering::Relaxed);
    let choose = ChooseVersion("1.20".into());
    assert_eq!(run(shown, None, choose.clone(), cx).await, Ok(()));
    let before = seen(shown, cx);
    for action in [
        name("Theirs"),
        OpenDraft(None),
        OpenDraft(Some(1)),
        DiscardDraft,
        ReloadDraft,
        ChooseVersion("1.21".into()),
        FilterVersions(VersionFilter::Text("1".into())),
        CloseVersions,
        CloseWindow,
    ] {
        let label = format!("{action:?}");
        assert_eq!(
            run(shown, Some(client), action, cx).await,
            in_use,
            "{label}"
        );
        assert_eq!(seen(shown, cx), before, "{label}");
    }
    // The screen is not the form, and the instance can still be edited by its ID.
    let show = |view| Show(view);
    assert_eq!(run(shown, Some(client), show(View::Home), cx).await, Ok(()));
    let item = client.library().unwrap()[0].clone();
    let draft = Draft {
        name: item.name.clone(),
        player: "Direct".into(),
        config: item.config.clone(),
    };
    let edit = client.edit_instance(item.target(), draft).unwrap();
    assert_eq!(edit.reply.await.unwrap().player, "Direct");
    fake.hold_check.store(false, Ordering::Relaxed);
    pause(cx).await;
    assert!(seen(shown, cx).contains("Mine"));
    assert_eq!(run(shown, None, DiscardDraft, cx).await, Ok(()));

    // Started by a client: it stays with that client after the user types.
    assert_eq!(run(shown, Some(client), OpenDraft(None), cx).await, Ok(()));
    type_in(shown, "x", cx).await;
    assert_eq!(run(shown, Some(other), name("C"), cx).await, in_use);
    assert_eq!(run(shown, Some(client), name("B"), cx).await, Ok(()));
    assert_eq!(run(shown, None, name("User"), cx).await, Ok(()));

    // Losing the window permission during a check leaves the form as it was.
    assert_eq!(run(shown, Some(client), OpenVersions, cx).await, Ok(()));
    fake.hold_check.store(true, Ordering::Relaxed);
    assert_eq!(run(shown, Some(client), choose, cx).await, Ok(()));
    let owner = shown.1.read_with(cx, |app, _| app.client.clone());
    let config = |cx: &mut AsyncApp| {
        shown.1.read_with(cx, |app, _| {
            app.form.as_ref().unwrap().config.minecraft.clone()
        })
    };
    let before = config(cx);
    owner
        .revoke_access(client.id(), Permission::Window)
        .unwrap();
    fake.hold_check.store(false, Ordering::Relaxed);
    pause(cx).await;
    assert_eq!(config(cx), before);
    let request = client.request_access(Permission::Window).unwrap();
    owner.decide_access(request, true).unwrap();
    assert_eq!(run(shown, None, DiscardDraft, cx).await, Ok(()));
}

/// A refusal for a missing permission changes nothing.
async fn permissions(shown: &Shown, coordinator: &Coordinator, cx: &mut AsyncApp) {
    use WindowAction::*;
    act(shown, cx, |app, window, cx| {
        *app = Launcher::new(app.coordinator.clone(), app.client.last_play(), window, cx);
    });
    let limited = Grants {
        window: true,
        ..Grants::default()
    };
    let limited = coordinator.client("limited", limited);
    let denied = Err(Refusal::Denied);
    let expect = async |action: WindowAction, expected: Done, cx: &mut AsyncApp| {
        let before = seen(shown, cx);
        let label = format!("{action:?}");
        let done = run(shown, Some(&limited), action, cx).await;
        assert_eq!(done, expected, "{label}");
        if expected.is_err() {
            assert_eq!(seen(shown, cx), before, "{label}");
        }
    };
    let discover = || Show(View::Discover);
    expect(discover(), denied, cx).await;
    expect(OpenDraft(Some(1)), denied, cx).await;
    expect(OpenDraft(None), Ok(()), cx).await;
    expect(OpenVersions, denied, cx).await;
    expect(DiscardDraft, Ok(()), cx).await;
    // With the results already there, no search starts.
    assert_eq!(run(shown, None, discover(), cx).await, Ok(()));
    expect(Show(View::Home), Ok(()), cx).await;
    expect(discover(), Ok(()), cx).await;
    let only = |source| FilterCatalog(CatalogFilter::Source(source));
    expect(only(Some(Source::Modrinth)), Ok(()), cx).await;
    expect(FilterCatalog(CatalogFilter::Downloads(true)), denied, cx).await;
    expect(PageCatalog(Turn::Next), denied, cx).await;
    let tasks = shown.1.read_with(cx, |app, _| app.client.tasks());
    let failed = tasks
        .iter()
        .rev()
        .find(|t| matches!(t.state, State::Failed(_)));
    // It cannot see that task.
    let hidden = Err(Refusal::Unavailable);
    expect(RetryTask(failed.unwrap().id), hidden, cx).await;
    assert!(limited.tasks().is_empty());
    assert_eq!(run(shown, None, Show(View::Home), cx).await, Ok(()));
}

async fn closing(first: Shown, fake: &Fake, client: &Client, cx: &mut AsyncApp) {
    use WindowAction::*;
    fake.hold_search.store(true, Ordering::Relaxed);
    let show = Show(View::Discover);
    act(&first, cx, |app, window, cx| {
        *app = Launcher::new(app.coordinator.clone(), app.client.last_play(), window, cx);
    });
    assert_eq!(run(&first, None, show, cx).await, Ok(()));
    assert_eq!(run(&first, Some(client), CloseWindow, cx).await, Ok(()));
    let asking = |cx: &mut AsyncApp| {
        let asking = Some(Closing::Asking);
        first.1.read_with(cx, |app, _| app.closing == asking)
    };
    assert!(asking(cx));
    for answer in [CloseAnswer::Keep, CloseAnswer::Cancel, CloseAnswer::Back] {
        let done = run(&first, Some(client), AnswerClose(answer), cx).await;
        assert_eq!(done, Err(Refusal::Denied));
    }
    let behind = ArrangeLibrary(Layout::List);
    for who in [None, Some(client)] {
        let done = run(&first, who, behind.clone(), cx).await;
        assert_eq!(done, Err(Refusal::Unavailable));
    }
    assert!(asking(cx));
    let back = AnswerClose(CloseAnswer::Back);
    assert_eq!(run(&first, None, back.clone(), cx).await, Ok(()));
    let again = run(&first, None, back, cx).await;
    assert_eq!(again, Err(Refusal::Unavailable));
    act(&first, cx, |app, window, cx| {
        app.act(CloseWindow, window, cx);
        app.act(AnswerClose(CloseAnswer::Keep), window, cx);
    });
    drop(first);
    gone(cx).await;

    // Without a window.
    let tasks = client.tasks();
    for step in session() {
        if let Step::Do(action, _) = step {
            let label = format!("{action:?}");
            let done = client.act(action).await;
            assert_eq!(done, Err(Refusal::WindowRequired), "{label}");
        }
    }
    for action in [CloseWindow, Minimize, Maximize, Restore] {
        assert_eq!(client.act(action).await, Err(Refusal::WindowRequired));
    }
    assert_eq!(client.tasks(), tasks);
    // The next action waits for the window that was just asked for.
    assert_eq!(client.act(ShowWindow).await, Ok(()));
    assert_eq!(client.act(behind).await, Ok(()));
    let second = shown(cx).await;
    assert!(second.1.read_with(cx, |app, _| app.list_view));
    fake.hold_search.store(false, Ordering::Relaxed);
    pause(cx).await;
    // Nothing is active, so this ends the process.
    assert_eq!(client.act(CloseWindow).await, Ok(()));
}

fn host(name: &str, test: impl AsyncFnOnce(Coordinator, Fake, &mut AsyncApp) + 'static) {
    let root = std::env::temp_dir().join(format!("launcher-{name}-{}", std::process::id()));
    let data = root.clone();
    let (done, finished) = channel();
    gpui_platform::application().run(move |cx| {
        gpui_component::init(cx);
        tasks::bind_keys(cx);
        let fake = Fake::default();
        let shared = Coordinator::new(
            fake.clone(),
            fake.clone(),
            NoProjectReader,
            LibraryStore::new(Ok(data)),
            fake.clone(),
            LIMITS,
            Box::new(|job| drop(std::thread::spawn(job))),
        );
        crate::closing::run(shared.clone(), None, cx);
        cx.spawn(async move |cx| {
            test(shared, fake, cx).await;
            done.send(()).unwrap();
        })
        .detach();
    });
    assert_eq!(finished.try_recv(), Ok(()));
    // The library stays open until the process exits.
    let _ = std::fs::remove_dir_all(root);
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn both_clients_use_the_same_window_actions() {
    host("parity", async |shared, fake, cx| {
        let first = shown(cx).await;
        let client = shared.client("test", Grants::owner());
        let other = shared.client("other", Grants::owner());
        let owner = first.1.read_with(cx, |app, _| app.client.clone());
        until(first.0, &first.1, cx, |app| app.form.is_some()).await;
        first_form(&first, &client, cx).await;

        let draft = Draft {
            name: "A".into(),
            player: "First".into(),
            config: Configuration::reference(false),
        };
        let created = client.create_instance("a", draft).unwrap();
        created.reply.await.unwrap();
        let user = play_session(&first, None, &owner, cx).await;
        let second = play_session(&first, Some(&client), &owner, cx).await;
        for (user, second) in user.iter().zip(&second) {
            assert_eq!(user, second);
        }
        assert!(
            user.iter()
                .any(|s| s.ends_with("https://modrinth.com/mod/mod-a"))
        );

        forms(&first, &fake, [&client, &other], cx).await;
        permissions(&first, &shared, cx).await;
        closing(first, &fake, &client, cx).await;
    });
}

#[test]
#[ignore = "Opens a visible window for a few seconds"]
fn a_second_client_moves_the_window() {
    use WindowAction::*;
    host("placement", async |shared, _, cx| {
        let shown = shown(cx).await;
        let client = shared.client("test", Grants::owner());
        let state = |cx: &mut AsyncApp| {
            let read = |_, window: &mut Window, _: &mut gpui::App| {
                let normal = actions::is_normal(window);
                (normal, window.is_maximized(), window.bounds())
            };
            shown.0.update(cx, read).unwrap()
        };
        let go = async |action: WindowAction, cx: &mut AsyncApp| {
            let done = client.act(action).await;
            cx.background_executor()
                .timer(Duration::from_millis(400))
                .await;
            done
        };
        assert_eq!(go(Restore, cx).await, Ok(()));
        let area = |x, y, width, height| {
            SetBounds(WindowArea {
                x,
                y,
                width,
                height,
            })
        };
        assert_eq!(go(area(80., 60., 800., 620.), cx).await, Ok(()));
        let (normal, maximized, placed) = state(cx);
        assert!(normal && !maximized);
        assert!((f32::from(placed.size.width) - 800.).abs() < 20.);
        assert!((f32::from(placed.origin.x) - 80.).abs() < 20.);

        for _ in 0..2 {
            assert_eq!(go(Maximize, cx).await, Ok(()));
            assert!(state(cx).1);
        }
        let refused = go(area(0., 0., 800., 620.), cx).await;
        assert_eq!(refused, Err(Refusal::Unavailable));
        assert_eq!(go(Restore, cx).await, Ok(()));
        assert_eq!(state(cx), (true, false, placed));

        assert_eq!(go(Minimize, cx).await, Ok(()));
        assert!(!state(cx).0);
        assert_eq!(go(Restore, cx).await, Ok(()));
        assert_eq!(state(cx), (true, false, placed));
        assert_eq!(go(Minimize, cx).await, Ok(()));
        assert_eq!(go(ShowWindow, cx).await, Ok(()));
        assert!(state(cx).0);
        assert_eq!(client.act(CloseWindow).await, Ok(()));
    });
}
