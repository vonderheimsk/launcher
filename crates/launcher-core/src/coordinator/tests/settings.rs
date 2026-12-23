use super::*;
use crate::jvm::Memory;

/// A follows the defaults, B has its own memory and C its own options.
fn loaded(spy: &Spy, games: impl Games + 'static) -> (Coordinator, Client) {
    library(spy);
    let mut items = spy.items.lock().unwrap();
    items[1].config.overrides.max_mib = Some(4096);
    items[2].config.overrides.jvm_args = Some(vec!["-Down=1".into()]);
    drop(items);
    let jobs = spy.jobs.clone();
    let coordinator = Coordinator::new(
        spy.clone(),
        spy.clone(),
        spy.clone(),
        spy.clone(),
        games,
        LIMITS,
        Box::new(move |job| jobs.lock().unwrap().push_back(job)),
    );
    let owner = coordinator.owner("window");
    owner.load_library().unwrap();
    spy.run_all();
    spy.ran();
    (coordinator, owner)
}

fn values(max_mib: u32, options: &[&str]) -> JvmSettings {
    JvmSettings {
        memory: Memory {
            min_mib: None,
            max_mib,
        },
        options: options.iter().map(|option| option.to_string()).collect(),
    }
}

fn failed<T>(reason: &str) -> Result<T, Stop> {
    Err(Stop::Failed(reason.into()))
}

#[test]
fn a_change_of_the_defaults_is_checked_first() {
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy, NoGames);
    let seen = owner.settings().unwrap();
    assert_eq!(seen.values, JvmSettings::default());
    assert_eq!(
        (seen.memory_users, seen.options_users),
        (vec![1, 3], vec![1, 2])
    );

    let edit = |new, seen| {
        let edit = owner.edit_settings(new, seen).unwrap();
        spy.run_all();
        edit.reply.wait()
    };
    let loose = failed(i18n::OPTION_LOOSE);
    assert_eq!(edit(values(2048, &["secret"]), seen.revision), loose);
    let low = failed(i18n::MEMORY_MAXIMUM);
    assert_eq!(edit(values(511, &[]), seen.revision), low);
    assert!(spy.ran().is_empty());
    let new = values(8192, &["-Da=private"]);
    assert_eq!(edit(new.clone(), seen.revision), Ok(()));
    assert_eq!(
        edit(values(1024, &[]), seen.revision),
        failed(i18n::STALE_SETTINGS)
    );
    assert_eq!(spy.ran(), ["settings"]);
    assert_eq!(owner.settings().unwrap().values, new);

    // Neither the options nor the refused word reach the task list.
    let shown = format!("{:?}", owner.tasks());
    assert!(!shown.contains("private") && !shown.contains("secret"));

    // A client sees the values, and only its instances among who uses them.
    let b_only = coordinator.client("test", only(&[2]));
    let theirs = b_only.settings().unwrap();
    assert_eq!(
        (theirs.memory_users, theirs.options_users),
        (vec![], vec![2])
    );
    assert_eq!(theirs.values, new);
    let blind = coordinator.client("test", Grants::default());
    assert_eq!(blind.settings(), None);
}

#[test]
fn changing_java_needs_its_own_permission() {
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy, NoGames);
    let denied = Some(Refusal::Denied);
    let mut most = Grants::owner();
    most.java = false;
    let client = coordinator.client("test", most.clone());
    let seen = owner.settings().unwrap().revision;
    let some = Grants {
        java: true,
        instances: Instances::Only(vec![1, 2, 3]),
        ..most.clone()
    };
    for client in [&client, &coordinator.client("some", some)] {
        assert_eq!(client.edit_settings(values(1024, &[]), seen).err(), denied);
    }

    let own = |max_mib, options: Option<&str>| {
        let mut draft = draft("New");
        draft.config.overrides.max_mib = max_mib;
        draft.config.overrides.jvm_args = options.map(|option| vec![option.into()]);
        draft
    };
    let b = owner.library().unwrap()[1].target();
    for draft in [
        own(None, None),
        own(Some(1024), None),
        own(Some(4096), Some("-Da")),
    ] {
        assert_eq!(client.edit_instance(b, draft).err(), denied);
    }
    for draft in [own(Some(1024), None), own(None, Some("-Da"))] {
        assert_eq!(client.create_instance("k", draft).err(), denied);
    }
    assert!(spy.ran().is_empty() && spy.started() == 0);
    assert!(client.tasks().iter().all(|task| task.client != client.id()));

    // The stored values pass, and so does an instance that follows the defaults.
    let edit = client.edit_instance(b, own(Some(4096), None)).unwrap();
    let create = client.create_instance("k", own(None, None)).unwrap();
    spy.run_all();
    assert_eq!(edit.reply.wait().unwrap().name, "New");
    assert!(create.reply.wait().is_ok());

    // An older version is stale, not denied.
    let edit = client.edit_instance(b, own(None, None)).unwrap();
    spy.run_all();
    assert_eq!(edit.reply.wait(), Err(Stop::Stale));

    // Revoked while the work waited.
    let client = coordinator.client("test", Grants::owner());
    let b = owner.library().unwrap();
    let b = b.iter().find(|item| item.id == 2).unwrap().target();
    let edit = client.edit_instance(b, own(None, None)).unwrap();
    let create = client.create_instance("k2", own(Some(1024), None)).unwrap();
    let settings = client.edit_settings(values(1024, &[]), seen).unwrap();
    spy.ran();
    owner.revoke_access(client.id(), Permission::Java).unwrap();
    spy.run_all();
    assert_eq!(edit.reply.wait(), failed(i18n::ACTION_DENIED));
    assert_eq!(create.reply.wait(), failed(i18n::ACTION_DENIED));
    assert_eq!(settings.reply.wait(), Err(Stop::Canceled));
    assert!(spy.ran().is_empty());
}

#[test]
fn saving_from_the_question_needs_the_permission_of_its_screen() {
    let spy = Spy::default();
    let coordinator = spy.coordinator(1, 16);
    coordinator.attach(|order| {
        let _ = order.run(|_, _| Ok(()));
    });
    let window = |edit, java, instances| Grants {
        window: true,
        edit,
        java,
        instances,
        ..Grants::default()
    };
    for (grants, expected) in [
        (window(true, false, Instances::Only(vec![2])), Ok(())),
        (window(false, true, Instances::All), Ok(())),
        (
            window(false, true, Instances::Only(vec![2])),
            Err(Refusal::Denied),
        ),
        (window(false, false, Instances::All), Err(Refusal::Denied)),
    ] {
        let client = coordinator.client("test", grants);
        let save = WindowAction::AnswerLeave(LeaveAnswer::Save);
        assert_eq!(client.act(save).wait(), expected);
    }
}

struct Recorded(Arc<Mutex<Vec<JvmSettings>>>);

impl Games for Recorded {
    fn play(&self, _: &Instance, jvm: &JvmSettings, _: &Session) -> Result<(), Stop> {
        self.0.lock().unwrap().push(jvm.clone());
        Ok(())
    }
}

#[test]
fn a_play_uses_the_values_of_when_it_was_accepted() {
    let spy = Spy::default();
    let played = Arc::new(Mutex::new(vec![]));
    let (_, owner) = loaded(&spy, Recorded(played.clone()));
    let seen = owner.settings().unwrap().revision;
    let edit = owner.edit_settings(values(1024, &["-Da=1"]), seen).unwrap();
    // Accepted before that change is written.
    let play = |id| {
        let items = owner.library().unwrap();
        let item = items.iter().find(|item| item.id == id).unwrap();
        owner.play(item.target(), |_| {}).unwrap();
        eventually(|| {
            spy.run_all();
            !owner.last_play().unwrap().active()
        });
    };
    play(1);
    assert_eq!(edit.reply.wait(), Ok(()));
    for id in [1, 2, 3] {
        play(id);
    }
    let expected = [
        JvmSettings::default(),
        values(1024, &["-Da=1"]),
        values(4096, &["-Da=1"]),
        values(1024, &["-Down=1"]),
    ];
    assert_eq!(*played.lock().unwrap(), expected);
}
