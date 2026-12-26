use super::demonstration::{Trace, place};
use super::parity::{ASKED, Fake, NEWER, ended, host, maximum, named, pause, run, temurin};
use super::*;
use crate::closing::tests::{Shown, act, shown};
use launcher_core::{coordinator::JvmField, library::Target};

struct Demo<'a> {
    shown: &'a Shown,
    fake: &'a Fake,
    trace: &'a Trace,
    owner: &'a Client,
    client: &'a Client,
}

impl Demo<'_> {
    /// `None` uses the controls of the window.
    async fn go(&self, by: Option<&Client>, action: WindowAction, cx: &mut AsyncApp) {
        let label = format!("{action:?}");
        assert_eq!(run(self.shown, by, action, cx).await, Ok(()), "{label}");
    }
    async fn refused(
        &self,
        by: Option<&Client>,
        action: WindowAction,
        why: Refusal,
        cx: &mut AsyncApp,
    ) {
        let label = format!("{action:?}");
        assert_eq!(run(self.shown, by, action, cx).await, Err(why), "{label}");
    }
    fn target(&self, id: i64) -> Target {
        named(self.owner, id).target()
    }
    fn note(&self, step: usize, by: &str, action: &str, target: &str, effect: &str) {
        self.trace.note(step, by, action, target, effect);
    }
    fn keep(&self, ids: &[i64]) {
        *self.fake.keep.lock().unwrap() = ids.into();
    }
    async fn play(&self, by: &Client, id: i64, cx: &mut AsyncApp) -> Result<(), Refusal> {
        let mut done = Ok(());
        act(self.shown, cx, |app, _, cx| {
            app.sync();
            let item = app.item(id).unwrap();
            done = app.start(by, &item, cx);
        });
        pause(cx).await;
        done
    }
    fn active(&self, cx: &mut AsyncApp) -> Vec<i64> {
        let view = &self.shown.1;
        view.read_with(cx, |app, _| {
            app.active().map(|play| play.instance).collect()
        })
    }
    /// The memory that the last game of this instance received.
    fn memory(&self, id: i64) -> u32 {
        let played = self.fake.played.lock().unwrap();
        let mut games = played.iter().rev();
        games
            .find(|(game, _)| *game == id)
            .unwrap()
            .1
            .memory
            .max_mib
    }
}

/// The steps of the M002 specification, except the accounts, which need real libraries.
async fn demonstrate(demo: &Demo<'_>, limited: &Client, cx: &mut AsyncApp) {
    use WindowAction::*;
    let Demo {
        shown,
        fake,
        owner,
        client,
        ..
    } = *demo;
    let by = Some(client);
    let own = |on| SetDraft(Field::OwnMemory(on));
    let typed = |text: &str| SetDraft(Field::Jvm(JvmField::Maximum(text.into())));
    let name = |text: &str| SetDraft(Field::Name(text.into()));
    let save = || AnswerLeave(LeaveAnswer::Save);

    // 1
    demo.go(None, OpenDraft(Some(1)), cx).await;
    demo.go(None, own(true), cx).await;
    demo.go(None, typed("3000"), cx).await;
    demo.go(None, Show(View::Home), cx).await;
    demo.go(None, save(), cx).await;
    let (a, b) = (named(owner, 1), named(owner, 2));
    demo.go(by, Show(View::Settings), cx).await;
    demo.go(by, maximum("2500"), cx).await;
    demo.go(by, Show(View::Home), cx).await;
    demo.go(by, save(), cx).await;
    for id in [1, 2] {
        demo.play(owner, id, cx).await.unwrap();
        ended(shown, cx).await;
    }
    assert_eq!((demo.memory(1), demo.memory(2)), (3000, 2500));
    assert_eq!((named(owner, 1), named(owner, 2)), (a.clone(), b.clone()));
    let effect = "game of A got 3000 MB, game of B got 2500 MB";
    demo.note(1, "client", "settings.edit", "defaults", effect);
    demo.go(None, OpenDraft(Some(1)), cx).await;
    demo.go(None, typed("9000"), cx).await;
    demo.go(None, DiscardDraft, cx).await;
    let draft = |item: &Instance, text: &str| Draft {
        name: text.into(),
        account: item.account,
        place: None,
        config: item.config.clone(),
    };
    let old = b.target();
    let edit = client.edit_instance(old, draft(&b, "Beta")).unwrap();
    edit.reply.await.unwrap();
    let late = owner.edit_instance(old, draft(&b, "Late")).unwrap();
    assert_eq!(late.reply.await, Err(Stop::Stale));
    assert_eq!(named(owner, 1), a);
    assert_eq!(named(owner, 2).name, "Beta");
    let effect = "canceled edit and stale revision changed nothing";
    demo.note(1, "window", "library.edit", &place(old), effect);

    // 2
    demo.go(None, Show(View::Home), cx).await;
    demo.keep(&[1, 2]);
    demo.play(owner, 1, cx).await.unwrap();
    demo.play(client, 2, cx).await.unwrap();
    assert_eq!(demo.active(cx), [1, 2]);
    let effect = "both in game";
    demo.note(2, "client", "game.play", &place(demo.target(2)), effect);
    assert_eq!(demo.play(owner, 1, cx).await, Err(Refusal::Unavailable));
    let again = client.play(demo.target(1), |_| {});
    assert_eq!(again.err(), Some(Refusal::SamePlay));
    let games = fake.played.lock().unwrap().len();
    assert_eq!(games, 4);
    let effect = "second Play of A refused for both, no other game opened";
    demo.note(2, "client", "game.play", &place(demo.target(1)), effect);
    demo.keep(&[]);
    ended(shown, cx).await;

    // 3
    for who in [None, by] {
        demo.go(who, OpenDraft(Some(1)), cx).await;
        demo.go(who, typed("100"), cx).await;
        demo.go(who, Show(View::Home), cx).await;
        demo.go(who, save(), cx).await;
        let reason = shown.1.read_with(cx, |app, _| {
            app.form.as_ref().and_then(|form| form.refused.clone())
        });
        assert_eq!(reason.as_deref(), Some(i18n::MEMORY_MAXIMUM));
        demo.go(who, DiscardDraft, cx).await;
        assert_eq!(named(owner, 1), a);
    }
    let effect = "100 MB refused with the reason, for both";
    demo.note(3, "client", "library.edit", "1", effect);
    demo.go(None, OpenDraft(Some(2)), cx).await;
    demo.go(None, temurin(NEWER), cx).await;
    demo.go(None, Show(View::Home), cx).await;
    demo.go(None, save(), cx).await;
    let asks = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.asks());
    let accepted = || named(owner, 2).config.overrides.java_accepted;
    let games = fake.played.lock().unwrap().len();
    for who in [owner, client] {
        demo.play(who, 2, cx).await.unwrap();
        ended(shown, cx).await;
        assert!(asks(cx));
        let who = (!who.owner()).then_some(who);
        demo.go(who, AnswerJava(JavaAnswer::Back), cx).await;
        assert!(!asks(cx) && accepted().is_none());
    }
    assert_eq!(fake.played.lock().unwrap().len(), games);
    let effect = "Cancel opened no game, for both";
    demo.note(3, "client", "java.answer", "2", effect);
    demo.play(client, 2, cx).await.unwrap();
    ended(shown, cx).await;
    demo.go(by, AnswerJava(JavaAnswer::Anyway), cx).await;
    assert_eq!(accepted(), Some(ASKED));
    assert_eq!(fake.played.lock().unwrap().len(), games + 1);
    let effect = "Play anyway opened the game and was kept";
    demo.note(3, "client", "java.answer", "2", effect);

    // 4
    demo.go(None, Show(View::Home), cx).await;
    demo.keep(&[1, 2]);
    demo.play(owner, 1, cx).await.unwrap();
    let first = |cx: &mut AsyncApp| shown.1.read_with(cx, |app, _| app.items[0].id);
    demo.go(by, OpenDraft(Some(1)), cx).await;
    demo.refused(by, name("X"), Refusal::InUse, cx).await;
    demo.go(by, OpenDraft(Some(2)), cx).await;
    demo.go(by, name("Gamma"), cx).await;
    demo.go(by, Show(View::Home), cx).await;
    assert!(shown.1.read_with(cx, |app, _| app.asks_to_leave()));
    demo.go(by, save(), cx).await;
    assert_eq!((named(owner, 2).name.as_str(), first(cx)), ("Gamma", 1));
    let counts = shown.1.read_with(cx, |app, _| app.counts());
    assert_ne!(counts, i18n::NO_TASKS);
    let effect = "edit reached B, A stayed active, tasks visible";
    demo.note(4, "client", "library.edit", "2", effect);
    demo.play(client, 2, cx).await.unwrap();
    assert_eq!(first(cx), 2);
    demo.note(4, "client", "game.play", "2", "B became active");
    demo.keep(&[]);
    ended(shown, cx).await;
    demo.go(None, OpenDraft(Some(2)), cx).await;
    let b = named(owner, 2);
    let edit = client.edit_instance(b.target(), draft(&b, "Theirs"));
    edit.unwrap().reply.await.unwrap();
    pause(cx).await;
    let text = shown.1.read_with(cx, |app, cx| {
        app.form.as_ref().unwrap().name.read(cx).value().to_string()
    });
    assert_eq!(text, "Theirs");
    let effect = "open screen showed the change made elsewhere";
    demo.note(4, "client", "library.edit", "2", effect);

    // 6
    demo.go(None, OpenFolder(2), cx).await;
    demo.go(None, AskDelete(2), cx).await;
    demo.go(None, AnswerDelete(false), cx).await;
    assert_eq!(owner.library().unwrap().len(), 2);
    demo.note(6, "window", "library.delete", "2", "canceled, B stayed");
    demo.keep(&[2]);
    demo.play(owner, 2, cx).await.unwrap();
    for who in [None, by] {
        demo.refused(who, AskDelete(2), Refusal::InUse, cx).await;
    }
    let direct = client.delete_instance(demo.target(2));
    assert_eq!(direct.err(), Some(Refusal::InUse));
    demo.note(6, "client", "library.delete", "2", "refused while in use");
    demo.keep(&[]);
    ended(shown, cx).await;
    demo.refused(Some(limited), AskDelete(2), Refusal::Denied, cx)
        .await;
    demo.note(6, "limited", "library.delete", "2", "denied");
    demo.go(None, OpenDraft(Some(2)), cx).await;
    let gone = client.delete_instance(demo.target(2)).unwrap();
    gone.reply.await.unwrap();
    pause(cx).await;
    shown.1.read_with(cx, |app, _| {
        assert!(app.form.is_none());
        assert_eq!(app.reason(), i18n::INSTANCE_MISSING);
    });
    let left = owner.library().unwrap();
    assert_eq!(left, [a]);
    let open = OpenDraft(Some(2));
    demo.refused(by, open, Refusal::MissingProject, cx).await;
    let effect = "B gone, its open screen closed with the reason, A equal";
    demo.note(6, "client", "library.delete", "2", effect);
}

#[test]
#[ignore = "Requires a Windows desktop session"]
fn two_projects_demonstration() {
    host("projects", async |shared, fake, cx| {
        let shown = shown(cx).await;
        let client = shared.client("client", Grants::owner());
        let mut grants = Grants::owner();
        grants.delete = false;
        let limited = shared.client("limited", grants);
        let owner = shown.1.read_with(cx, |app, _| app.client.clone());
        let trace = Trace::default();
        let (watched, watcher) = (owner.clone(), trace.clone());
        std::thread::spawn(move || {
            loop {
                watcher.watch(&watched);
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        until(shown.0, &shown.1, cx, |app| app.ready()).await;
        let account = owner.create_account("Player_01").unwrap();
        account.reply.await.unwrap();
        for name in ["A", "B"] {
            let draft = Draft {
                name: name.into(),
                account: None,
                place: None,
                config: Configuration::reference(false),
            };
            let created = owner.create_instance(name, draft).unwrap();
            created.reply.await.unwrap();
        }
        act(&shown, cx, |app, _, _| {
            app.sync();
            app.form = None;
        });
        owner.select_instance(1).unwrap().reply.await.unwrap();
        pause(cx).await;
        let demo = Demo {
            shown: &shown,
            fake: &fake,
            trace: &trace,
            owner: &owner,
            client: &client,
        };
        demonstrate(&demo, &limited, cx).await;
        trace.watch(&owner);
        let tasks = trace.tasks.lock().unwrap();
        assert!(tasks.values().all(|(task, _)| !task.state.active()));
        drop(tasks);
        trace.write("LAUNCHER_PROJECTS_TRACE", "");
        act(&shown, cx, |app, window, cx| {
            app.act(WindowAction::CloseWindow, window, cx)
        });
    });
}
