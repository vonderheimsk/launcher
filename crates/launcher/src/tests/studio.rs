use super::{
    parity::{click, host, named, pause, run},
    *,
};
use crate::{
    closing::tests::{Shown, act, shown},
    islands::Spot,
};
use launcher_core::{
    config::Loader,
    coordinator::{JavaField, JvmField},
    library::Target,
};

fn draft(name: &str, config: Configuration) -> Draft {
    Draft {
        name: name.into(),
        account: None,
        place: None,
        config,
    }
}

async fn create(client: &Client, name: &str, config: Configuration) {
    let created = client.create_instance(name, draft(name, config)).unwrap();
    created.reply.await.unwrap();
}

async fn rename(client: &Client, target: Target, name: &str, config: Configuration) {
    let edit = client.edit_instance(target, draft(name, config)).unwrap();
    edit.reply.await.unwrap();
}

/// The name typed, the island chosen, and whether someone else changed the instance.
fn typed(shown: &Shown, cx: &mut AsyncApp) -> Option<(String, Option<Place>, bool)> {
    shown.1.read_with(cx, |app, cx| {
        let form = app.form.as_ref()?;
        let name = form.name.read(cx).value().to_string();
        Some((name, form.place, form.stale))
    })
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn the_instance_screen_keeps_what_is_typed() {
    use WindowAction::*;
    host("studio", async |shared, _, cx| {
        let shown = shown(cx).await;
        let client = shared.client("test", Grants::owner());
        until(shown.0, &shown.1, cx, |app| app.ready()).await;
        let account = client.create_account("First").unwrap();
        account.reply.await.unwrap();
        let vanilla = || Configuration::reference(false);
        create(&client, "One", vanilla()).await;
        create(&client, "Two", vanilla()).await;
        let unknown = Configuration {
            loader: Some(Loader {
                family: "Fabric".into(),
                build: "0.16".into(),
            }),
            ..vanilla()
        };
        create(&client, "Other", unknown).await;
        pause(cx).await;

        // Esc leaves the screen, and asks first when something is typed.
        let go = async |action: WindowAction, cx: &mut AsyncApp| {
            let label = format!("{action:?}");
            assert_eq!(run(&shown, None, action, cx).await, Ok(()), "{label}");
        };
        let name = |text: &str| SetDraft(Field::Name(text.into()));
        let asks = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.asks_to_leave());
        go(OpenDraft(Some(1)), cx).await;
        settle(shown.0, cx).await;
        press(shown.0, "escape", cx).await;
        assert_eq!(typed(&shown, cx), None);
        go(OpenDraft(Some(1)), cx).await;
        go(name("Mine"), cx).await;
        settle(shown.0, cx).await;
        press(shown.0, "escape", cx).await;
        assert!(asks(cx) && typed(&shown, cx).is_some());
        press(shown.0, "escape", cx).await;
        assert!(!asks(cx));

        // Someone else changes it. What is typed stays, and nothing can be saved over it.
        let place = named(&client, 1).place;
        rename(&client, named(&client, 1).target(), "Theirs", vanilla()).await;
        pause(cx).await;
        assert_eq!(typed(&shown, cx), Some(("Mine".into(), place, true)));
        act(&shown, cx, |app, window, cx| {
            let form = app.form.as_ref().unwrap();
            assert_eq!(app.theirs(form).unwrap().name, "Theirs");
            app.save(window, cx);
        });
        pause(cx).await;
        assert_eq!(named(&client, 1).name, "Theirs");
        let refused = Err(Refusal::Unavailable);
        assert_eq!(run(&shown, None, DiscardDraft, cx).await, refused);
        go(ReloadDraft, cx).await;
        assert_eq!(typed(&shown, cx), Some(("Theirs".into(), place, false)));

        // The island is a change like the others.
        let other = Place::ALL.into_iter().find(|p| Some(*p) != place).unwrap();
        go(SetDraft(Field::Place(other)), cx).await;
        assert_eq!(named(&client, 1).place, place);
        act(&shown, cx, |app, window, cx| app.save(window, cx));
        pause(cx).await;
        assert_eq!(named(&client, 1).place, Some(other));
        assert_eq!(
            typed(&shown, cx),
            Some(("Theirs".into(), Some(other), false))
        );

        // Esc closes the list of Temurin versions, and only the next one leaves the screen.
        // The first read of the list fails.
        for _ in 0..2 {
            go(SetDraft(Field::Java(JavaField::Temurin(None))), cx).await;
            pause(cx).await;
        }
        act(&shown, cx, |app, window, cx| app.focus.focus(window, cx));
        let mut found = 0;
        for _ in 0..40 {
            press(shown.0, "tab", cx).await;
            found += usize::from(focus_in(shown.0, "Popover", cx));
            if found == 3 {
                break;
            }
        }
        press(shown.0, "space", cx).await;
        assert!(focus_in(shown.0, "Input", cx), "no list of versions");
        press(shown.0, "escape", cx).await;
        assert!(!focus_in(shown.0, "Input", cx) && !asks(cx));
        press(shown.0, "escape", cx).await;
        assert!(asks(cx));
        go(AnswerLeave(LeaveAnswer::Discard), cx).await;

        // An instance deleted by someone else can only be left.
        go(OpenDraft(Some(2)), cx).await;
        go(name("Kept"), cx).await;
        let delete = client.delete_instance(named(&client, 2).target()).unwrap();
        delete.reply.await.unwrap();
        pause(cx).await;
        assert_eq!(typed(&shown, cx).unwrap().0, "Kept");
        go(Show(View::Home), cx).await;
        assert!(!asks(cx) && typed(&shown, cx).is_none());

        // One that this build cannot play has a name, but no Java, memory or options.
        go(OpenDraft(Some(3)), cx).await;
        for field in [
            Field::OwnMemory(true),
            Field::OwnOptions(true),
            Field::Java(JavaField::Automatic),
            Field::Jvm(JvmField::Maximum("4096".into())),
        ] {
            assert_eq!(run(&shown, None, SetDraft(field), cx).await, refused);
        }
        go(name("Renamed"), cx).await;
        act(&shown, cx, |app, window, cx| app.save(window, cx));
        pause(cx).await;
        assert_eq!(named(&client, 3).name, "Renamed");
        assert_eq!(client.act(CloseWindow).await, Ok(()));
    });
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn the_island_flies_between_the_library_and_its_instance() {
    use WindowAction::*;
    host("flight", async |shared, _, cx| {
        let shown = shown(cx).await;
        let client = shared.client("test", Grants::owner());
        until(shown.0, &shown.1, cx, |app| app.ready()).await;
        let account = client.create_account("First").unwrap();
        account.reply.await.unwrap();
        for name in ["One", "Two", "Three", "Four"] {
            create(&client, name, Configuration::reference(false)).await;
        }
        act(&shown, cx, |_, window, _| {
            window.resize(size(px(1200.), px(1000.)))
        });
        let shows = |spot, cx: &mut AsyncApp| {
            shown
                .1
                .read_with(cx, |app, cx| app.islands.read(cx).shows(spot))
        };
        let ready = async |spot, cx: &mut AsyncApp| {
            for _ in 0..60 {
                settle(shown.0, cx).await;
                if shows(spot, cx) {
                    return;
                }
            }
            panic!("no island in {spot:?}");
        };
        // Right after the action, drawn once.
        let go = async |action: WindowAction, cx: &mut AsyncApp| {
            act(&shown, cx, |app, window, cx| app.act(action, window, cx));
            draw(&shown, cx);
        };
        let flight = |cx: &mut AsyncApp| {
            shown
                .1
                .read_with(cx, |app, cx| app.islands.read(cx).flight())
        };
        let landed = async |cx: &mut AsyncApp| {
            for _ in 0..8 {
                settle(shown.0, cx).await;
            }
            assert_eq!(flight(cx), None);
        };
        ready(Spot::Card(2), cx).await;
        ready(Spot::Top(Some(4)), cx).await;

        // From a card and back, the same island travels.
        go(OpenDraft(Some(2)), cx).await;
        assert_eq!(flight(cx), Some((Spot::Screen(2), true)));
        assert!(!shows(Spot::Card(2), cx) && shows(Spot::Screen(2), cx));
        landed(cx).await;
        go(Show(View::Home), cx).await;
        assert_eq!(flight(cx), Some((Spot::Card(2), true)));
        // Leaving in the middle turns it around.
        go(OpenDraft(Some(2)), cx).await;
        assert_eq!(flight(cx), Some((Spot::Screen(2), true)));
        act(&shown, cx, |_, window, _| {
            window.resize(size(px(1000.), px(900.)))
        });
        landed(cx).await;
        assert!(shows(Spot::Screen(2), cx));
        go(Show(View::Home), cx).await;
        landed(cx).await;

        // The top panel has an island of another size.
        ready(Spot::Top(Some(4)), cx).await;
        go(OpenDraft(Some(4)), cx).await;
        assert_eq!(flight(cx).map(|(to, _)| to), Some(Spot::Screen(4)));
        ready(Spot::Screen(4), cx).await;
        landed(cx).await;
        go(Show(View::Home), cx).await;
        assert_eq!(flight(cx).map(|(to, _)| to), Some(Spot::Top(Some(4))));
        landed(cx).await;

        // Nothing flies from another screen, the bar, the list or without motion.
        go(Show(View::Discover), cx).await;
        go(OpenDraft(Some(4)), cx).await;
        assert_eq!(flight(cx), None);
        go(Show(View::Home), cx).await;
        landed(cx).await;
        click(&shown, 34., 94. + 52., cx);
        draw(&shown, cx);
        assert!(typed(&shown, cx).is_some());
        assert_eq!(flight(cx), None);
        go(Show(View::Home), cx).await;
        landed(cx).await;
        go(ArrangeLibrary(Layout::List), cx).await;
        go(OpenDraft(Some(2)), cx).await;
        assert_eq!(flight(cx), None);
        go(Show(View::Home), cx).await;
        go(ArrangeLibrary(Layout::Grid), cx).await;
        ready(Spot::Card(2), cx).await;
        cx.update(|cx| cx.set_reduce_motion(true));
        go(OpenDraft(Some(2)), cx).await;
        assert_eq!(flight(cx), None);
        cx.update(|cx| cx.set_reduce_motion(false));
        assert_eq!(client.act(CloseWindow).await, Ok(()));
    });
}

fn draw(shown: &Shown, cx: &mut AsyncApp) {
    let draw = |_, window: &mut Window, cx: &mut gpui::App| window.draw(cx).clear(cx);
    shown.0.update(cx, draw).unwrap();
}
