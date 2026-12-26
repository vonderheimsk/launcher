use super::{
    demonstration::{Counted, World},
    parity::pause,
    *,
};
use crate::{
    closing::tests::{Shown, act, shown},
    monitor::Lane,
};
use launcher_core::tasks::Task;
use std::sync::mpsc::channel;

/// Enter on the focused control, which acts when the key goes up.
async fn enter(shown: &Shown, cx: &mut AsyncApp) {
    let _ = shown.0.update(cx, |_, window, cx| {
        let keystroke = Keystroke::parse("enter").unwrap();
        window.dispatch_keystroke(keystroke.clone(), cx);
        let up = gpui::PlatformInput::KeyUp(gpui::KeyUpEvent { keystroke });
        window.dispatch_event(up, cx);
    });
    settle(shown.0, cx).await;
}

fn counts(shown: &Shown, cx: &mut AsyncApp) -> String {
    shown.1.read_with(cx, |app, _| app.counts())
}

/// Two open games and fourteen waiting tasks, used only with the keyboard.
async fn long_queue(world: World, shared: Coordinator, cx: &mut AsyncApp) {
    let shown = shown(cx).await;
    let owner = shown.1.read_with(cx, |app, _| app.client.clone());
    let client = shared.client("client", Grants::owner());
    let account = owner.create_account("Player").unwrap();
    account.reply.await.unwrap();
    for name in ["A", "B"] {
        let draft = Draft {
            name: name.into(),
            account: None,
            place: None,
            config: Configuration::reference(false),
        };
        let made = owner.create_instance(name, draft).unwrap();
        made.reply.await.unwrap();
    }
    world.hold("game");
    for item in owner.library().unwrap() {
        client.play(item.target(), |_| {}).unwrap();
    }
    until(shown.0, &shown.1, cx, |app| app.counts() == "2 in game").await;

    let mut asked = vec![];
    let names = (0..4).map(|n| format!("held-{n}"));
    for name in names.chain((0..14).map(|n| format!("wait-{n}"))) {
        world.hold(&name);
        asked.push(client.check_version(&name, Priority::Explicit).unwrap());
    }
    let all = "2 in game, 4 running, 14 waiting";
    until(shown.0, &shown.1, cx, |app| app.counts() == all).await;
    press(shown.0, "ctrl-t", cx).await;
    let list = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.monitor.open);
    let on_list = |cx: &mut AsyncApp| {
        let focus = shown.1.read_with(cx, |app, _| app.monitor.focus.clone());
        let focused =
            |_: gpui::AnyView, window: &mut Window, _: &mut gpui::App| focus.is_focused(window);
        shown.0.update(cx, focused).unwrap()
    };
    assert!(list(cx) && on_list(cx));
    let waiting = || -> Vec<Task> {
        let tasks = owner.tasks().into_iter();
        tasks.filter(|task| task.state == State::Queued).collect()
    };
    let before = waiting();

    // `Cancel` of four running tasks and of the first waiting one, then `Move up` of the second.
    let games = 2;
    for _ in 0..games + 4 + 1 + 1 {
        press(shown.0, "tab", cx).await;
    }
    enter(&shown, cx).await;
    let after = waiting();
    assert_eq!((after[0].id, after[1].id), (before[1].id, before[0].id));
    assert_eq!(after[2..], before[2..]);

    // The focus follows it to `Cancel`, and goes to the list when it leaves.
    enter(&shown, cx).await;
    pause(cx).await;
    settle(shown.0, cx).await;
    let left = waiting();
    assert_eq!(left.len(), 13);
    assert!(left.iter().all(|task| task.id != before[1].id));
    assert!(on_list(cx));

    // Every one can be shown, moved and canceled.
    act(&shown, cx, |app, window, cx| {
        app.act(WindowAction::ExpandTasks(true), window, cx)
    });
    settle(shown.0, cx).await;
    for task in waiting() {
        let first = waiting()[0].id == task.id;
        assert_eq!(client.move_up(task.id).is_ok(), !first);
        assert!(client.cancel(task.id));
    }
    until(shown.0, &shown.1, cx, |app| {
        app.counts() == "2 in game, 4 running"
    })
    .await;
    press(shown.0, "escape", cx).await;
    assert!(!list(cx));

    // Nothing that ended well or was canceled among other work stays in the list.
    for n in 0..4 {
        world.free(&format!("held-{n}"));
    }
    until(shown.0, &shown.1, cx, |app| app.counts() == "2 in game").await;
    world.free("game");
    until(shown.0, &shown.1, cx, |app| app.counts() == i18n::NO_TASKS).await;
    shown.1.read_with(cx, |app, _| {
        let entries = app.entries();
        assert_eq!(entries.len(), 2);
        let closed = |entry: &monitor::Entry| {
            entry.lane == Lane::Ended && entry.good && entry.step == i18n::GAME_CLOSED
        };
        assert!(entries.iter().all(closed));
        assert!(entries.iter().all(|entry| entry.ended.is_some()));
    });
    assert_eq!(counts(&shown, cx), i18n::NO_TASKS);
    drop(shown);
    assert_eq!(client.act(WindowAction::CloseWindow).await, Ok(()));
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn the_list_works_with_a_long_queue() {
    let root = std::env::temp_dir().join(format!("launcher-list-{}", std::process::id()));
    let data = root.clone();
    let (done, finished) = channel();
    gpui_platform::application().run(move |cx| {
        gpui_component::init(cx);
        tasks::bind_keys(cx);
        let world = World::default();
        let shared = Coordinator::new(
            world.clone(),
            world.clone(),
            NoProjectReader,
            Counted(LibraryStore::new(Ok(data)), world.clone()),
            world.clone(),
            LIMITS,
            Box::new(|job| drop(std::thread::spawn(job))),
        );
        crate::closing::run(shared.clone(), None, cx);
        cx.spawn(async move |cx| {
            long_queue(world, shared, cx).await;
            done.send(()).unwrap();
        })
        .detach();
    });
    finished.try_recv().unwrap();
    let _ = std::fs::remove_dir_all(root);
}
