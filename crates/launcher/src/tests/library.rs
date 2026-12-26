use super::{
    parity::{click, enter, host, named, pause, run},
    *,
};
use crate::closing::tests::{Shown, act, shown};
use launcher_core::runs::{End, Run};

async fn create(client: &Client, name: &str) -> i64 {
    let draft = Draft {
        name: name.into(),
        account: None,
        place: None,
        config: Configuration::reference(false),
    };
    let created = client.create_instance(name, draft).unwrap();
    created.reply.await.unwrap()
}

/// The one of the top panel, and then the others.
fn order(shown: &Shown, cx: &mut AsyncApp) -> Vec<i64> {
    shown.1.read_with(cx, |app, cx| app.shown_order(cx))
}

fn opened(shown: &Shown, cx: &mut AsyncApp) -> Option<i64> {
    shown.1.read_with(cx, |app, _| {
        let item = app.form.as_ref().and_then(|form| form.item.as_ref());
        item.map(|item| item.id)
    })
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn the_library_finds_orders_and_keeps_its_view() {
    use WindowAction::*;
    host("library", async |shared, fake, cx| {
        let shown = shown(cx).await;
        let client = shared.client("test", Grants::owner());
        until(shown.0, &shown.1, cx, |app| app.ready()).await;

        // The first account and the first instance, only with the keyboard.
        assert_eq!(
            run(&shown, None, OpenDraft(None), cx).await,
            Err(Refusal::NoAccount)
        );
        settle(shown.0, cx).await;
        for key in ["a", "enter"] {
            press(shown.0, key, cx).await;
        }
        until(shown.0, &shown.1, cx, |app| !app.accounts.saving).await;
        shown.1.read_with(cx, |app, cx| {
            let screen = app.accounts.describe(cx);
            assert!(app.no_account() && screen.contains(i18n::INVALID_NICKNAME));
            assert!(screen.starts_with("false a "), "{screen}");
        });
        for key in ["b", "c", "enter"] {
            press(shown.0, key, cx).await;
        }
        until(shown.0, &shown.1, cx, |app| !app.no_account()).await;
        settle(shown.0, cx).await;
        enter(&shown, cx);
        settle(shown.0, cx).await;
        assert!(shown.1.read_with(cx, |app, _| app.form.is_some()));
        // An empty library has somewhere to go back to.
        assert_eq!(run(&shown, None, DiscardDraft, cx).await, Ok(()));
        assert!(shown.1.read_with(cx, |app, _| app.form.is_none()));

        for name in ["Alpha", "Beta", "Gamma", "Beta two"] {
            create(&client, name).await;
        }
        pause(cx).await;
        // The one just created is on top, and the others go from the newest.
        assert_eq!(order(&shown, cx), [4, 3, 2, 1]);

        // Play on a card keeps the card under the pointer until the game closes.
        fake.hold_game.store(true, Ordering::Relaxed);
        client.play(named(&client, 1).target(), |_| {}).unwrap();
        pause(cx).await;
        assert_eq!(client.library().unwrap()[0].id, 1);
        assert_eq!(order(&shown, cx), [4, 3, 2, 1]);
        // Opening the library again shows it.
        for view in [View::Discover, View::Home] {
            assert_eq!(run(&shown, None, Show(view), cx).await, Ok(()));
        }
        assert_eq!(order(&shown, cx), [1, 4, 3, 2]);
        client.play(named(&client, 2).target(), |_| {}).unwrap();
        pause(cx).await;
        assert_eq!(order(&shown, cx), [1, 4, 3, 2]);
        fake.hold_game.store(false, Ordering::Relaxed);
        until(shown.0, &shown.1, cx, |app| app.job().is_none()).await;
        pause(cx).await;
        // Both were played, and the last one opened is on top.
        assert_eq!(order(&shown, cx), [2, 1, 4, 3]);
        let runs = client.runs(1).unwrap().0;
        assert!(matches!(
            &runs[..],
            [Run {
                end: Some(End::Closed),
                ..
            }]
        ));

        // Ctrl F, a search, and Enter for the first result.
        act(&shown, cx, |app, window, cx| app.focus.focus(window, cx));
        settle(shown.0, cx).await;
        press(shown.0, "ctrl-f", cx).await;
        for key in ["b", "e", "t"] {
            press(shown.0, key, cx).await;
        }
        assert_eq!(order(&shown, cx), [2, 4]);
        // Another client changes what is found, and the text stays.
        let old = named(&client, 3);
        let draft = Draft {
            name: "Better".into(),
            account: None,
            place: None,
            config: old.config.clone(),
        };
        let edit = client.edit_instance(old.target(), draft).unwrap();
        edit.reply.await.unwrap();
        pause(cx).await;
        assert_eq!(order(&shown, cx), [2, 4, 3]);
        press(shown.0, "enter", cx).await;
        assert_eq!(opened(&shown, cx), Some(2));
        assert_eq!(run(&shown, None, Show(View::Home), cx).await, Ok(()));
        // The bar opens any instance from every screen, and a search does not change it.
        let bar = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.shelf_order());
        assert_eq!(bar(cx), [2, 1, 4, 3]);
        let block = async |n: usize, cx: &mut AsyncApp| {
            click(&shown, 34., 94. + 52. * n as f32, cx);
            settle(shown.0, cx).await;
        };
        block(1, cx).await;
        assert_eq!(opened(&shown, cx), Some(1));
        assert_eq!(run(&shown, None, Show(View::Discover), cx).await, Ok(()));
        block(2, cx).await;
        assert_eq!(opened(&shown, cx), Some(4));
        assert!(shown.1.read_with(cx, |app, _| app.at_home()));
        // An unsaved change is asked about, and its own block keeps it.
        let name = SetDraft(Field::Name("Unsaved".into()));
        assert_eq!(run(&shown, None, name, cx).await, Ok(()));
        let asks = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.asks_to_leave());
        block(2, cx).await;
        assert!(!asks(cx) && opened(&shown, cx) == Some(4));
        block(3, cx).await;
        assert!(asks(cx) && opened(&shown, cx) == Some(4));
        let discard = AnswerLeave(LeaveAnswer::Discard);
        assert_eq!(run(&shown, None, discard, cx).await, Ok(()));
        assert_eq!(opened(&shown, cx), Some(3));
        assert_eq!(run(&shown, None, Show(View::Home), cx).await, Ok(()));
        // The keyboard reaches it last.
        act(&shown, cx, |app, window, cx| app.focus.focus(window, cx));
        settle(shown.0, cx).await;
        press(shown.0, "shift-tab", cx).await;
        press(shown.0, "shift-tab", cx).await;
        enter(&shown, cx);
        settle(shown.0, cx).await;
        assert_eq!(opened(&shown, cx), Some(4));
        assert_eq!(run(&shown, None, Show(View::Home), cx).await, Ok(()));
        // A small window has no room for it.
        for (wide, sided) in [(790., false), (1060., true)] {
            act(&shown, cx, |_, window, _| {
                window.resize(size(px(wide), px(700.)))
            });
            pause(cx).await;
            act(&shown, cx, |app, window, _| {
                assert_eq!(app.sided(window), sided, "{wide}");
            });
        }

        // A version and an account are found too, by any client.
        for (text, found) in [("1.21 abc", 4), ("neoforge", 0), ("van alp", 1)] {
            let filter = FilterLibrary(text.into());
            assert_eq!(run(&shown, Some(&client), filter, cx).await, Ok(()));
            assert_eq!(order(&shown, cx).len(), found, "{text}");
        }
        // Esc clears, and then leaves the field.
        let text = |cx: &mut AsyncApp| {
            shown
                .1
                .read_with(cx, |app, cx| app.search.read(cx).value().to_string())
        };
        settle(shown.0, cx).await;
        press(shown.0, "ctrl-f", cx).await;
        press(shown.0, "escape", cx).await;
        assert_eq!(text(cx), "");
        press(shown.0, "z", cx).await;
        assert_eq!(text(cx), "z");
        for key in ["escape", "escape", "z"] {
            press(shown.0, key, cx).await;
        }
        assert_eq!(text(cx), "");

        // The keyboard brings what it reaches into view.
        act(&shown, cx, |app, window, cx| {
            app.shelf.rewind();
            app.focus.focus(window, cx);
        });
        settle(shown.0, cx).await;
        let down = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.shelf.down());
        assert_eq!(down(cx), 0.);
        for _ in 0..13 {
            press(shown.0, "tab", cx).await;
        }
        pause(cx).await;
        assert!(down(cx) > 0.);

        // Without motion, a search is in its place at once.
        cx.update(|cx| cx.set_reduce_motion(true));
        act(&shown, cx, |app, _, _| app.shelf.rewind());
        assert_eq!(client.act(FilterLibrary("alpha".into())).await, Ok(()));
        settle(shown.0, cx).await;
        let at = down(cx);
        assert!(at > 300., "{at}");
        assert_eq!(client.act(FilterLibrary(String::new())).await, Ok(()));
        cx.update(|cx| cx.set_reduce_motion(false));

        // The view is kept, whoever chose it. One that cannot be kept still changes.
        let list = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.list_view);
        let view = |layout| ArrangeLibrary(layout);
        let done = run(&shown, Some(&client), view(Layout::List), cx).await;
        assert!(done == Ok(()) && list(cx));
        assert_eq!(client.layout(), Some(Layout::List));
        fake.lost.store(true, Ordering::Relaxed);
        assert_eq!(run(&shown, None, view(Layout::Grid), cx).await, Ok(()));
        assert!(!list(cx));
        shown.1.read_with(cx, |app, _| {
            assert_eq!(app.refusal, Some(i18n::layout_lost("full")));
        });
        assert_eq!(client.layout(), Some(Layout::List));
        fake.lost.store(false, Ordering::Relaxed);
        act(&shown, cx, |app, window, cx| {
            *app = Launcher::new(app.coordinator.clone(), app.client.plays(), window, cx);
        });
        pause(cx).await;
        assert!(list(cx));
        assert_eq!(client.act(CloseWindow).await, Ok(()));
    });
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn a_library_that_did_not_open_offers_a_way_out() {
    use WindowAction::*;
    host("lost", async |shared, fake, cx| {
        let shown = shown(cx).await;
        until(shown.0, &shown.1, cx, |app| app.ready()).await;
        let name = format!("launcher-lost-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let store = LibraryStore::with_shell(Ok(root.clone()), fake.clone());
        // Another launcher, with the library that is still open here.
        let second = Coordinator::new(
            fake.clone(),
            fake.clone(),
            NoProjectReader,
            store,
            fake.clone(),
            LIMITS,
            Box::new(|job| drop(std::thread::spawn(job))),
        );
        let other = second.client("other", Grants::owner());
        act(&shown, cx, |app, window, cx| {
            *app = Launcher::new(second.clone(), vec![], window, cx);
        });
        let failed = |app: &Launcher| matches!(app.library, LibraryState::Failed(..));
        until(shown.0, &shown.1, cx, failed).await;
        shown.1.read_with(cx, |app, _| {
            assert!(matches!(app.library, LibraryState::Failed(Lost::Busy, _)));
        });
        for action in [
            OpenDraft(None),
            Show(View::Settings),
            Show(View::Accounts),
            ArrangeLibrary(Layout::List),
        ] {
            let done = run(&shown, None, action, cx).await;
            assert_eq!(done, Err(Refusal::Unavailable));
        }
        assert_eq!(run(&shown, None, OpenLibraryFolder, cx).await, Ok(()));
        // The window belongs to the first one here.
        let folder = other.open_library_folder().unwrap();
        assert_eq!(folder.reply.await, Ok(()));
        assert_eq!(fake.opened.load(Ordering::Relaxed), 2);
        for view in [View::Discover, View::Home] {
            assert_eq!(run(&shown, None, Show(view), cx).await, Ok(()));
        }

        // Reload has the focus. The library is still in use, and then it is not.
        act(&shown, cx, |app, window, cx| {
            app.shelf.reload.focus(window, cx)
        });
        settle(shown.0, cx).await;
        let loads = |cx: &mut AsyncApp| {
            shown.1.read_with(cx, |app, _| {
                let tasks = app.client.tasks().into_iter();
                tasks
                    .filter(|t| matches!(t.work, Work::LoadLibrary(_)))
                    .count()
            })
        };
        assert_eq!(loads(cx), 1);
        enter(&shown, cx);
        until(shown.0, &shown.1, cx, failed).await;
        assert_eq!(loads(cx), 2);
        let file = root.join("library.sqlite3");
        assert!(file.is_file());
        act(&shown, cx, |app, window, cx| {
            *app = Launcher::new(shared.clone(), vec![], window, cx);
        });
        until(shown.0, &shown.1, cx, |app| app.ready()).await;
        let done = run(&shown, None, OpenLibraryFolder, cx).await;
        assert_eq!(done, Err(Refusal::Unavailable));
        act(&shown, cx, |app, window, cx| {
            app.act(CloseWindow, window, cx)
        });
    });
}
