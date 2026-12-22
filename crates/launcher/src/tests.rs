use super::*;
use gpui::{AnyWindowHandle, AsyncApp, Keystroke};
use launcher_core::{
    coordinator::{SourceResult, Versions},
    tasks::State,
    versions::{Catalog, Kind, Version},
};
use std::{cell::RefCell, rc::Rc, sync::Mutex};

struct NoProviders;

impl launcher_core::coordinator::Providers for NoProviders {
    fn search(
        &self,
        _: launcher_core::catalog::Source,
        _: &launcher_core::catalog::Query,
    ) -> SourceResult {
        unreachable!()
    }
}

#[derive(Clone, Default)]
struct Gate {
    open: Arc<AtomicBool>,
}

impl Versions for Gate {
    fn listed(&self, _: &str) -> bool {
        true
    }
    fn load(&self, _: &AtomicBool) -> Result<Catalog, String> {
        let version = |id: &str| Version {
            id: id.into(),
            kind: Kind::Release,
        };
        Ok(Catalog {
            versions: vec![version("1.20.6"), version("1.21")],
            cached: false,
        })
    }
    fn check(&self, _: &str, _: &AtomicBool) -> Result<(), String> {
        while !self.open.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

fn coordinator(versions: Gate, root: Result<PathBuf, String>) -> Coordinator {
    let spawn = Box::new(|job| drop(std::thread::spawn(job)));
    let store = LibraryStore::new(root);
    Coordinator::new(NoProviders, versions, NoProjectReader, store, LIMITS, spawn)
}

fn client(versions: Gate) -> Client {
    coordinator(versions, Err("no library".into())).client("window", Grants::owner())
}

fn play(started: bool, cancel: bool, result: Result<(), String>) -> (Vec<(Work, State)>, Progress) {
    let client = client(Gate::default());
    let name = String::from("A");
    let prepare = Work::Prepare {
        instance: 1,
        name: name.clone(),
    };
    let game = Work::Game { instance: 1, name };
    let setup = client.track(prepare, None).unwrap();
    let sent = Mutex::new(vec![]);
    tasks::track_play(
        &client,
        game,
        setup,
        &AtomicBool::new(cancel),
        |p| sent.lock().unwrap().push(p),
        |report| {
            report(Progress::Preparing("Assets", 1, 1));
            if started {
                report(Progress::Running);
            }
            result
        },
    );
    let states = client.tasks().into_iter().map(|t| (t.work, t.state));
    (states.collect(), sent.into_inner().unwrap().pop().unwrap())
}

#[test]
fn play_outcomes_do_not_depend_on_the_window() {
    let failed = || Err(String::from("exit 1"));
    let state = |list: &[(Work, State)]| list.iter().map(|(_, s)| s.clone()).collect::<Vec<_>>();
    let error = State::Failed("exit 1".into());

    for cancel in [false, true] {
        let (list, last) = play(true, cancel, failed());
        assert_eq!(state(&list), [State::Succeeded, error.clone()]);
        assert!(matches!(list[1].0, Work::Game { .. }));
        assert!(matches!(last, Progress::Failed(_)));
    }
    assert_eq!(state(&play(false, false, failed()).0), [error]);
    let (list, last) = play(false, true, failed());
    assert_eq!(state(&list), [State::Canceled]);
    assert!(matches!(last, Progress::Canceled));
    assert_eq!(state(&play(true, false, Ok(())).0), [State::Succeeded]);
}

async fn settle(window: AnyWindowHandle, cx: &mut AsyncApp) {
    for _ in 0..2 {
        cx.background_executor()
            .timer(Duration::from_millis(60))
            .await;
        window
            .update(cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }
}

async fn press(window: AnyWindowHandle, key: &'static str, cx: &mut AsyncApp) {
    window
        .update(cx, |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse(key).unwrap(), cx)
        })
        .unwrap();
    settle(window, cx).await;
}

fn focus_in(window: AnyWindowHandle, context: &str, cx: &mut AsyncApp) -> bool {
    window
        .update(cx, |_, window, _| {
            window.context_stack().iter().any(|c| c.contains(context))
        })
        .unwrap()
}

async fn check_library(window: AnyWindowHandle, view: &Entity<Launcher>, cx: &mut AsyncApp) {
    fn act(
        window: AnyWindowHandle,
        view: &Entity<Launcher>,
        cx: &mut AsyncApp,
        run: impl FnOnce(&mut Launcher, &mut Window, &mut Context<Launcher>),
    ) {
        window
            .update(cx, |_, window, cx| {
                view.update(cx, |app, cx| run(app, window, cx))
            })
            .unwrap()
    }
    let ids = |app: &Launcher| app.items.iter().map(|i| i.id).collect::<Vec<_>>();
    let draft = |name: &str| Draft {
        name: name.into(),
        player: "Player".into(),
        config: Configuration::reference(false),
    };

    act(window, view, cx, |app, window, cx| {
        app.client = client(Gate::default());
        app.items.clear();
        app.form = None;
        app.load_library(window, cx);
        assert!(matches!(app.library, LibraryState::Loading));
    });
    settle(window, cx).await;
    view.read_with(cx, |app, _| {
        assert!(matches!(&app.library, LibraryState::Failed(e) if e == "no library"));
        assert!(app.form.is_none());
        assert!(app.can_retry(&app.client.tasks()[0].work));
    });

    let root = std::env::temp_dir().join(format!("launcher-window-{}", std::process::id()));
    let shared = coordinator(Gate::default(), Ok(root.clone()));
    let other = shared.client("other", Grants::owner());
    act(window, view, cx, |app, window, cx| {
        app.client = shared.client("window", Grants::owner());
        app.load_library(window, cx);
    });
    settle(window, cx).await;
    view.read_with(cx, |app, _| assert!(app.ready() && app.form.is_some()));
    for name in ["A", "B"] {
        act(window, view, cx, |app, window, cx| {
            app.edit(None, window, cx);
            let form = app.form.as_ref().unwrap();
            for (input, value) in [(&form.name, name), (&form.player, "Player")] {
                input.update(cx, |input, cx| input.set_value(value, window, cx));
            }
            app.save(window, cx);
            assert!(app.form.as_ref().unwrap().saving);
            app.save(window, cx);
        });
        settle(window, cx).await;
    }
    view.read_with(cx, |app, _| {
        assert_eq!(ids(app), [2, 1]);
        assert!(app.form.is_none());
    });

    // Another client saves A while its form is open here.
    let seen = other.library().unwrap()[1].clone();
    act(window, view, cx, |app, window, cx| {
        app.edit(Some(&seen), window, cx);
        let name = app.form.as_ref().unwrap().name.clone();
        name.update(cx, |input, cx| input.set_value("Mine", window, cx));
    });
    let theirs = other.edit_instance(seen.target(), draft("Theirs")).unwrap();
    theirs.reply.wait().unwrap();
    act(window, view, cx, |app, window, cx| app.save(window, cx));
    settle(window, cx).await;
    view.read_with(cx, |app, cx| {
        let form = app.form.as_ref().unwrap();
        assert!(form.stale && !form.saving);
        assert_eq!(form.name.read(cx).value(), "Mine");
        assert_eq!(app.items[1].name, "Theirs");
    });
    act(window, view, cx, |app, window, cx| {
        app.reload_form(window, cx);
        let form = app.form.as_ref().unwrap();
        assert_eq!(form.name.read(cx).value(), "Theirs");
        let name = form.name.clone();
        name.update(cx, |input, cx| input.set_value("Mine", window, cx));
        app.save(window, cx);
    });
    settle(window, cx).await;
    view.read_with(cx, |app, _| {
        assert_eq!((ids(app), app.items[1].name.as_str()), (vec![2, 1], "Mine"));
        assert!(app.form.is_none());
    });
    act(window, view, cx, |app, _, cx| app.select(1, cx));
    settle(window, cx).await;
    view.read_with(cx, |app, _| assert_eq!(ids(app), [1, 2]));

    act(window, view, cx, |app, _, _| {
        app.client = client(Gate::default())
    });
    drop((other, shared));
    std::fs::remove_dir_all(root).unwrap();
}

async fn check_versions(window: AnyWindowHandle, view: &Entity<Launcher>, cx: &mut AsyncApp) {
    let gate = Gate::default();
    let draft = |app: &Launcher| app.form.as_ref().unwrap().config.minecraft.clone();
    let select = |id: &'static str, cx: &mut AsyncApp| {
        window
            .update(cx, |_, window, cx| {
                view.update(cx, |app, cx| {
                    app.open_versions(cx);
                    app.check_selection(id.into(), window, cx);
                })
            })
            .unwrap()
    };
    window
        .update(cx, |_, window, cx| {
            view.update(cx, |app, cx| {
                app.client = client(gate.clone());
                app.discover.open = false;
                app.edit(None, window, cx);
                app.open_versions(cx);
            })
        })
        .unwrap();
    settle(window, cx).await;

    select("1.20.6", cx);
    view.update(cx, |app, _| {
        app.cancel_check();
        app.versions.open = false;
    });
    select("1.21", cx);
    gate.open.store(true, Ordering::Relaxed);
    settle(window, cx).await;
    view.read_with(cx, |app, _| {
        assert_eq!(draft(app), "1.21");
        assert!(!app.versions.open);
        let states: Vec<_> = app.client.tasks().into_iter().map(|t| t.state).collect();
        let expected = [State::Succeeded, State::Canceled, State::Succeeded];
        assert_eq!(states, expected);
    });

    gate.open.store(false, Ordering::Relaxed);
    select("1.20.6", cx);
    window
        .update(cx, |_, window, cx| {
            let search = view.read(cx).versions.search.clone();
            search.update(cx, |input, cx| input.focus(window, cx));
        })
        .unwrap();
    settle(window, cx).await;
    press(window, "1", cx).await;
    press(window, "backspace", cx).await;
    gate.open.store(true, Ordering::Relaxed);
    settle(window, cx).await;
    view.read_with(cx, |app, cx| {
        assert_eq!(app.versions.search.read(cx).value(), "");
        assert_eq!(draft(app), "1.21");
        assert!(app.versions.open);
        assert_eq!(app.client.tasks().pop().unwrap().state, State::Canceled);
    });
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn keyboard_and_retry_guards() {
    let done = Rc::new(RefCell::new(false));
    let finished = done.clone();
    gpui_platform::application().run(move |cx| {
        gpui_component::init(cx);
        tasks::bind_keys(cx);
        let slot: Rc<RefCell<Option<Entity<Launcher>>>> = Rc::default();
        let created = slot.clone();
        let options = WindowOptions {
            show: false,
            focus: false,
            ..Default::default()
        };
        let window = cx.open_window(options, move |window, cx| {
            let view = cx.new(|cx| Launcher::new(window, cx));
            assert!(matches!(view.read(cx).library, LibraryState::Loading));
            *created.borrow_mut() = Some(view.clone());
            cx.new(|cx| Root::new(view, window, cx))
        });
        cx.spawn(async move |cx| {
            let window: AnyWindowHandle = window.await.unwrap().into();
            let view = slot.borrow().clone().unwrap();
            let retry = Work::Prepare {
                instance: 1,
                name: "A".into(),
            };

            window
                .update(cx, |_, window, _| {
                    // A hidden window has no area until it is resized.
                    window.resize(size(px(1060.), px(700.)))
                })
                .unwrap();
            settle(window, cx).await;
            check_library(window, &view, cx).await;
            window
                .update(cx, |_, window, cx| {
                    view.update(cx, |app, cx| {
                        assert!(app.ready());
                        app.items = vec![Instance::validated(1, "A", "Player").unwrap()];
                        app.edit(None, window, cx);
                        assert!(!app.can_retry(&retry));
                        let name = app.form.as_ref().unwrap().name.clone();
                        name.update(cx, |input, cx| input.focus(window, cx));
                    })
                })
                .unwrap();
            settle(window, cx).await;

            view.update(cx, |app, cx| {
                app.form = None;
                assert!(app.can_retry(&retry));
                cx.notify();
            });
            settle(window, cx).await;
            press(window, "ctrl-t", cx).await;
            assert!(view.read_with(cx, |app, _| app.tasks_open));
            press(window, "escape", cx).await;
            assert!(!view.read_with(cx, |app, _| app.tasks_open));

            view.update(cx, |app, cx| app.check_source_switch(cx));

            view.update(cx, |app, cx| {
                app.discover.open = true;
                cx.notify();
            });
            settle(window, cx).await;
            for _ in 0..20 {
                press(window, "tab", cx).await;
                if focus_in(window, "Popover", cx) {
                    break;
                }
            }
            press(window, "space", cx).await;
            assert!(focus_in(window, "PopupMenu", cx), "no filter menu opened");
            press(window, "escape", cx).await;
            assert!(!focus_in(window, "PopupMenu", cx));

            check_versions(window, &view, cx).await;

            *finished.borrow_mut() = true;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(*done.borrow());
}
