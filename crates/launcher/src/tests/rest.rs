use super::{parity::host, *};
use crate::{
    closing::tests::{act, shown},
    islands::Islands,
};
use gpui::{PlatformInput, ScrollDelta, ScrollEvent, point, px, size};

#[test]
#[ignore = "Opens a visible window for a few seconds"]
fn only_the_islands_on_the_screen_move() {
    host("rest", async |shared, _, cx| {
        let shown = shown(cx).await;
        let client = shared.client("test", Grants::owner());
        until(shown.0, &shown.1, cx, |app| app.ready()).await;
        let made = async |n: i32| {
            let draft = Draft {
                name: format!("Instance {n}"),
                account: None,
                place: None,
                config: Configuration::reference(false),
            };
            let created = client.create_instance(&n.to_string(), draft).unwrap();
            created.reply.await.unwrap();
        };
        let wait = async |ms, cx: &mut AsyncApp| {
            let pause = Duration::from_millis(ms);
            cx.background_executor().timer(pause).await;
        };
        let read = |cx: &mut AsyncApp, value: fn(&Islands) -> usize| {
            shown.1.read_with(cx, |app, cx| value(app.islands.read(cx)))
        };
        let clear = |cx: &mut AsyncApp| {
            let hidden = shown
                .1
                .read_with(cx, |app, cx| app.islands.read(cx).covered());
            assert!(!hidden, "another window covers the test");
        };
        // The empty library has an island of its own.
        for _ in 0..100 {
            if read(cx, Islands::ready) == 0 {
                wait(100, cx).await;
            }
        }
        assert_eq!(read(cx, Islands::ready), 1);
        let account = client.create_account("First").unwrap();
        account.reply.await.unwrap();
        for n in 0..14 {
            made(n).await;
        }
        assert_eq!(client.act(WindowAction::Restore).await, Ok(()));
        let front = |cx: &mut AsyncApp| {
            act(&shown, cx, |_, window, _| {
                window.resize(size(px(1060.), px(700.)));
                window.activate_window();
            });
        };
        front(cx);
        wait(1500, cx).await;
        // Still without a client, and only what is in view was made.
        let mut first = 0;
        for _ in 0..50 {
            if read(cx, Islands::ready) == 0 {
                wait(100, cx).await;
            }
        }
        while first < read(cx, Islands::ready) {
            first = read(cx, Islands::ready);
            wait(1000, cx).await;
        }
        assert!((1..14).contains(&first), "{first}");
        assert_eq!(read(cx, Islands::moving), 0);

        act(&shown, cx, |app, _, cx| {
            app.islands.update(cx, |islands, cx| islands.color(cx))
        });
        wait(2000, cx).await;
        clear(cx);
        let moving = read(cx, Islands::moving);
        assert!(moving > 0 && moving <= first, "{moving} of {first}");

        // What leaves the screen stops, and what enters starts.
        let _ = shown.0.update(cx, |_, window, cx| {
            let wheel = ScrollEvent {
                position: point(px(500.), px(500.)),
                delta: ScrollDelta::Pixels(point(px(0.), px(-5000.))),
                ..Default::default()
            };
            window.dispatch_event(PlatformInput::Scroll(wheel), cx);
        });
        wait(1500, cx).await;
        clear(cx);
        let (after, ready) = (read(cx, Islands::moving), read(cx, Islands::ready));
        assert!(after > 0 && after < ready, "{after} of {ready}");
        assert!(ready > first, "{ready}");

        cx.update(|cx| cx.set_reduce_motion(true));
        wait(400, cx).await;
        assert_eq!(read(cx, Islands::moving), 0);
        cx.update(|cx| cx.set_reduce_motion(false));
        act(&shown, cx, |_, _, cx| cx.notify());
        wait(400, cx).await;
        assert!(read(cx, Islands::moving) > 0);

        assert_eq!(client.act(WindowAction::Minimize).await, Ok(()));
        wait(700, cx).await;
        assert_eq!(read(cx, Islands::moving), 0);
        assert_eq!(client.act(WindowAction::Restore).await, Ok(()));
        wait(700, cx).await;
        assert!(read(cx, Islands::moving) > 0);

        // Another screen covers them, and deleted instances leave nothing behind.
        let settings = WindowAction::Show(View::Settings);
        assert_eq!(client.act(settings).await, Ok(()));
        wait(400, cx).await;
        assert_eq!(read(cx, Islands::moving), 0);
        for item in client.library().unwrap() {
            let deleted = client.delete_instance(item.target()).unwrap();
            deleted.reply.await.unwrap();
        }
        wait(400, cx).await;
        let left = [Islands::ready, Islands::grounds].map(|value| read(cx, value));
        assert_eq!(left, [0, 0]);
        assert_eq!(client.act(WindowAction::CloseWindow).await, Ok(()));
    });
}

#[test]
#[ignore = "Opens a visible window for a few seconds"]
fn an_island_comes_together_with_its_download() {
    host("assembly", async |shared, fake, cx| {
        let shown = shown(cx).await;
        let client = shared.client("test", Grants::owner());
        until(shown.0, &shown.1, cx, |app| app.ready()).await;
        let account = client.create_account("First").unwrap();
        account.reply.await.unwrap();
        for name in ["Winter", "B", "C", "D"] {
            let draft = Draft {
                name: name.into(),
                account: None,
                place: None,
                config: Configuration::reference(false),
            };
            let created = client.create_instance(name, draft).unwrap();
            created.reply.await.unwrap();
        }
        // Its card has the smallest island, the only one quick enough in a test build.
        let find = WindowAction::FilterLibrary("winter".into());
        assert_eq!(client.act(find).await, Ok(()));
        assert_eq!(client.act(WindowAction::Restore).await, Ok(()));
        act(&shown, cx, |_, window, _| {
            window.resize(size(px(1060.), px(700.)));
            window.activate_window();
        });
        let item = client.library().unwrap();
        let item = item.into_iter().find(|item| item.id == 1).unwrap();
        let wait = async |wanted: fn(usize, usize) -> bool, cx: &mut AsyncApp| {
            let mut last = None;
            for _ in 0..100 {
                let pause = Duration::from_millis(100);
                cx.background_executor().timer(pause).await;
                last = shown
                    .1
                    .read_with(cx, |app, cx| app.islands.read(cx).built(item.id));
                if last.is_some_and(|(now, all)| wanted(now, all)) {
                    return;
                }
            }
            panic!("{last:?}");
        };
        wait(|now, _| now == 0, cx).await;

        // Blocks come home as files arrive, and the color waits.
        fake.hold_setup.store(true, Ordering::Relaxed);
        let task = client.play(item.target(), |_| {}).unwrap();
        wait(|now, all| now > 0 && now < all / 2 + 1, cx).await;
        fake.files.store(80, Ordering::Relaxed);
        wait(|now, all| now > all / 2 && now < all, cx).await;
        let holds = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.monitor.preparing());
        assert!(holds(cx));

        // The loose ones float while files arrive, and rest in a pause.
        let moves = async |wanted: usize, cx: &mut AsyncApp| {
            for _ in 0..60 {
                let pause = Duration::from_millis(100);
                cx.background_executor().timer(pause).await;
                let moving = shown
                    .1
                    .read_with(cx, |app, cx| app.islands.read(cx).moving());
                if moving == wanted {
                    return;
                }
            }
            panic!("not {wanted}");
        };
        moves(1, cx).await;
        assert!(client.pause(task));
        moves(0, cx).await;
        assert!(client.resume(task));
        moves(1, cx).await;

        // Canceled, they are loose again.
        assert!(client.cancel(task));
        wait(|now, _| now == 0, cx).await;
        assert!(!holds(cx));
        moves(0, cx).await;

        fake.hold_setup.store(false, Ordering::Relaxed);
        fake.hold_game.store(true, Ordering::Relaxed);
        client.play(item.target(), |_| {}).unwrap();
        wait(|now, all| now == all, cx).await;
        fake.hold_game.store(false, Ordering::Relaxed);
        until(shown.0, &shown.1, cx, |app| app.active_play(1).is_none()).await;
        assert_eq!(client.act(WindowAction::CloseWindow).await, Ok(()));
    });
}
