mod cost;
mod demonstration;
mod library;
mod list;
mod parity;
mod projects;
mod rest;
mod studio;

use super::*;
use gpui::{AnyWindowHandle, AsyncApp, Keystroke};
use launcher_core::{
    coordinator::{Grants, SourceResult, Versions},
    queue::Cancel,
    tasks::{State, Work},
    versions::{Catalog, Kind, Version},
};
use std::{
    cell::RefCell,
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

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
pub(super) struct Gate {
    open: Arc<AtomicBool>,
}

impl Versions for Gate {
    fn listed(&self, _: &str) -> bool {
        true
    }
    fn load(&self, _: &Cancel) -> Result<Catalog, String> {
        let version = |id: &str| Version {
            id: id.into(),
            kind: Kind::Release,
        };
        Ok(Catalog {
            versions: vec![version("1.20.6"), version("1.21")],
            cached: false,
        })
    }
    fn check(&self, _: &str, _: &Cancel) -> Result<(), String> {
        while !self.open.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    }
}

fn coordinator(versions: Gate, root: Result<PathBuf, String>) -> Coordinator {
    let spawn = Box::new(|job| drop(std::thread::spawn(job)));
    let store = LibraryStore::new(root);
    let games = MinecraftGames {
        root: "unused".into(),
    };
    Coordinator::new(
        NoProviders,
        versions,
        NoProjectReader,
        store,
        games,
        LIMITS,
        spawn,
    )
}

fn client(versions: Gate) -> Client {
    coordinator(versions, Err("no library".into())).owner("window")
}

pub(super) async fn settle(window: AnyWindowHandle, cx: &mut AsyncApp) {
    for _ in 0..2 {
        cx.background_executor()
            .timer(Duration::from_millis(60))
            .await;
        window
            .update(cx, |_, window, cx| window.draw(cx).clear(cx))
            .unwrap();
    }
}

/// Slow disks may need longer than one `settle`.
impl Launcher {
    /// The active Play that started last.
    pub fn job(&self) -> Option<TaskId> {
        self.active().next_back().map(|play| play.task)
    }

    pub fn running(&self) -> bool {
        let last = self.active().next_back();
        last.is_some_and(|play| play.progress == Progress::Running)
    }

    /// What a person reads after a refusal, a form that failed or a Play that stopped.
    pub fn reason(&self) -> String {
        let form = self.form.as_ref().filter(|form| form.item.is_none());
        let form = form.and_then(|form| form.refused.clone());
        let plays = self.entries().into_iter();
        let plays = plays.filter(|entry| entry.lane == monitor::Lane::Failed);
        let plays: Vec<_> = plays.filter_map(|entry| entry.reason).collect();
        let shown = self.refusal.clone().or(form);
        shown.unwrap_or_else(|| plays.join("\n"))
    }

    pub fn counts(&self) -> String {
        self.summary(&self.entries())
    }
}

async fn until(
    window: AnyWindowHandle,
    view: &Entity<Launcher>,
    cx: &mut AsyncApp,
    done: impl Fn(&Launcher) -> bool,
) {
    for _ in 0..50 {
        settle(window, cx).await;
        if view.update(cx, |app, _| {
            app.sync();
            done(app)
        }) {
            return;
        }
    }
    panic!("the window never reached the expected state");
}

pub(super) async fn press(window: AnyWindowHandle, key: &'static str, cx: &mut AsyncApp) {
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
        account: None,
        place: None,
        config: Configuration::reference(false),
    };

    act(window, view, cx, |app, window, cx| {
        app.client = client(Gate::default());
        app.items.clear();
        app.form = None;
        let client = app.client.clone();
        app.load_library(&client, window, cx).unwrap();
        assert!(matches!(app.library, LibraryState::Loading));
    });
    until(window, view, cx, |app| {
        !matches!(app.library, LibraryState::Loading)
    })
    .await;
    view.read_with(cx, |app, cx| {
        assert!(matches!(&app.library, LibraryState::Failed(Lost::Other, e) if e == "no library"));
        assert!(app.form.is_none());
        assert!(app.can_retry(&app.client.tasks()[0].work, cx));
    });

    let root = std::env::temp_dir().join(format!("launcher-window-{}", std::process::id()));
    let shared = coordinator(Gate::default(), Ok(root.clone()));
    let other = shared.client("other", Grants::owner());
    act(window, view, cx, |app, window, cx| {
        app.client = shared.owner("window");
        let client = app.client.clone();
        app.load_library(&client, window, cx).unwrap();
    });
    until(window, view, cx, |app| app.ready()).await;
    // The empty library asks for an account before anything else.
    let account = |text: &str| WindowAction::SetAccountName(text.into());
    act(window, view, cx, |app, window, cx| {
        app.act(WindowAction::OpenDraft(None), window, cx);
        assert!(app.no_account() && app.form.is_none());
        app.act(account("no spaces"), window, cx);
        app.accounts.focus_name(window, cx);
    });
    press(window, "enter", cx).await;
    until(window, view, cx, |app| !app.accounts.saving).await;
    view.read_with(cx, |app, cx| {
        assert!(app.no_account());
        let shown = app.accounts.describe(cx);
        assert!(shown.contains(i18n::INVALID_NICKNAME), "{shown}");
    });
    act(window, view, cx, |app, window, cx| {
        app.act(account("Player"), window, cx)
    });
    press(window, "enter", cx).await;
    until(window, view, cx, |app| !app.no_account()).await;
    for name in ["A", "B"] {
        act(window, view, cx, |app, window, cx| {
            app.act(WindowAction::OpenDraft(None), window, cx);
            let input = app.form.as_ref().unwrap().name.clone();
            input.update(cx, |input, cx| input.set_value(name, window, cx));
            app.save(window, cx);
            assert!(app.form.as_ref().unwrap().saving);
            app.save(window, cx);
        });
        until(window, view, cx, |app| app.form.is_none()).await;
    }
    view.read_with(cx, |app, _| {
        assert_eq!(ids(app), [2, 1]);
        assert!(app.form.is_none());
    });

    act(window, view, cx, |app, window, cx| {
        app.act(WindowAction::OpenDraft(None), window, cx);
        let input = app.form.as_ref().unwrap().name.clone();
        input.update(cx, |input, cx| input.set_value("a", window, cx));
        app.save(window, cx);
    });
    until(window, view, cx, |app| !app.reason().is_empty()).await;
    act(window, view, cx, |app, window, cx| {
        assert_eq!(app.reason(), i18n::DUPLICATE_NAME);
        let name = app.form.as_ref().unwrap().name.clone();
        name.update(cx, |input, cx| input.focus(window, cx));
    });
    press(window, "backspace", cx).await;
    act(window, view, cx, |app, window, cx| {
        assert_eq!(app.reason(), "");
        app.act(WindowAction::DiscardDraft, window, cx);
    });

    // Another client saves A while its form is open here.
    let seen = other.library().unwrap()[1].clone();
    act(window, view, cx, |app, window, cx| {
        app.act(WindowAction::OpenDraft(Some(seen.id)), window, cx);
        let name = app.form.as_ref().unwrap().name.clone();
        name.update(cx, |input, cx| input.set_value("Mine", window, cx));
    });
    let theirs = other.edit_instance(seen.target(), draft("Theirs")).unwrap();
    theirs.reply.wait().unwrap();
    act(window, view, cx, |app, window, cx| app.save(window, cx));
    until(window, view, cx, |app| {
        app.form.as_ref().is_some_and(|f| !f.saving)
    })
    .await;
    view.read_with(cx, |app, cx| {
        let form = app.form.as_ref().unwrap();
        assert!(form.stale && !form.saving);
        assert_eq!(form.name.read(cx).value(), "Mine");
        assert_eq!(app.items[1].name, "Theirs");
    });
    act(window, view, cx, |app, window, cx| {
        app.act(WindowAction::ReloadDraft, window, cx);
        let form = app.form.as_ref().unwrap();
        assert_eq!(form.name.read(cx).value(), "Theirs");
        let name = form.name.clone();
        name.update(cx, |input, cx| input.set_value("Mine", window, cx));
        app.save(window, cx);
    });
    until(window, view, cx, |app| app.items[1].name == "Mine").await;
    act(window, view, cx, |app, window, cx| {
        // The screen stays, and B is still the active instance.
        assert_eq!(ids(app), [2, 1]);
        let form = app.form.as_ref().unwrap();
        assert!(form.untouched(cx) && form.item.as_ref() == Some(&app.items[1]));
        app.act(WindowAction::Show(View::Home), window, cx);
        assert!(app.form.is_none());
        app.client.select_instance(1).unwrap();
    });
    until(window, view, cx, |app| ids(app) == [1, 2]).await;

    let mut unsupported = draft("Old");
    unsupported.config.minecraft = "1.20.1".into();
    unsupported.config.loader = Some(launcher_core::config::Loader {
        family: "Fabric".into(),
        build: "0.16.10".into(),
    });
    let old = view.read_with(cx, |app, _| app.items[0].target());
    let edit = other.edit_instance(old, unsupported).unwrap();
    edit.reply.wait().unwrap();
    act(window, view, cx, |app, _, cx| {
        app.sync();
        let (client, item) = (app.client.clone(), app.items[0].clone());
        app.start(&client, &item, cx).unwrap();
        assert!(app.job().is_some() && app.in_use(1));
    });
    until(window, view, cx, |app| app.job().is_none()).await;
    view.read_with(cx, |app, _| {
        assert!(app.job().is_none() && app.active().next().is_none() && app.monitor.missed);
        assert_eq!(app.reason(), i18n::UNSUPPORTED_CONFIG);
    });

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
                    app.act(WindowAction::OpenVersions, window, cx);
                    app.act(WindowAction::ChooseVersion(id.into()), window, cx);
                })
            })
            .unwrap()
    };
    window
        .update(cx, |_, window, cx| {
            view.update(cx, |app, cx| {
                app.client = client(gate.clone());
                app.discover.open = false;
                app.act(WindowAction::OpenDraft(None), window, cx);
                app.act(WindowAction::OpenVersions, window, cx);
            })
        })
        .unwrap();
    settle(window, cx).await;

    select("1.20.6", cx);
    window
        .update(cx, |_, window, cx| {
            view.update(cx, |app, cx| {
                app.act(WindowAction::CloseVersions, window, cx)
            })
        })
        .unwrap();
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
            let shared = coordinator(Gate::default(), Err("no library".into()));
            let view = cx.new(|cx| Launcher::new(shared, vec![], window, cx));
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
                        app.act(WindowAction::OpenDraft(None), window, cx);
                        assert!(!app.can_retry(&retry, cx));
                        let name = app.form.as_ref().unwrap().name.clone();
                        name.update(cx, |input, cx| input.focus(window, cx));
                    })
                })
                .unwrap();
            settle(window, cx).await;

            view.update(cx, |app, cx| {
                app.form = None;
                assert!(app.can_retry(&retry, cx));
                cx.notify();
            });
            settle(window, cx).await;
            press(window, "ctrl-t", cx).await;
            assert!(view.read_with(cx, |app, _| app.monitor.open));
            press(window, "escape", cx).await;
            assert!(!view.read_with(cx, |app, _| app.monitor.open));

            window
                .update(cx, |_, window, cx| {
                    view.update(cx, |app, cx| app.check_source_switch(window, cx))
                })
                .unwrap();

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
            assert!(view.read_with(cx, |app, _| app.discover.open));
            press(window, "escape", cx).await;
            assert!(!view.read_with(cx, |app, _| app.discover.open));

            check_versions(window, &view, cx).await;

            *finished.borrow_mut() = true;
            cx.update(|cx| cx.quit());
        })
        .detach();
    });
    assert!(*done.borrow());
}
