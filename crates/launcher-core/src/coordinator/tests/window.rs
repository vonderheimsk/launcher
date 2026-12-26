use super::*;
use crate::tasks::TaskId;
use WindowAction::*;

fn actions(task: TaskId) -> Vec<(WindowAction, Option<Permission>)> {
    let area = WindowArea {
        x: 0.,
        y: 0.,
        width: 700.,
        height: 600.,
    };
    let project = OpenProject {
        source: Source::Modrinth,
        id: "a".into(),
    };
    let search = Some(Permission::Search);
    let versions = Some(Permission::Versions);
    vec![
        (FilterLibrary("a".into()), None),
        (ArrangeLibrary(Layout::List), None),
        (OpenDraft(None), None),
        (OpenDraft(Some(2)), Some(Permission::Instance(2))),
        (SetDraft(Field::Pack(true)), None),
        (ReloadDraft, None),
        (DiscardDraft, None),
        (OpenFolder(2), Some(Permission::Instance(2))),
        (AnswerDelete(true), Some(Permission::Delete)),
        (AnswerDelete(false), None),
        (AnswerLeave(LeaveAnswer::Back), None),
        (AnswerLeave(LeaveAnswer::Discard), None),
        (AnswerLeave(LeaveAnswer::Save), Some(Permission::Edit)),
        (Show(View::Discover), None),
        (Show(View::Accounts), None),
        (Show(View::Settings), None),
        (SetSettings(JvmField::Maximum("1".into())), None),
        (ReloadSettings, None),
        (DiscardSettings, None),
        (SetAccountName("a".into()), None),
        (AnswerAccount(false), None),
        (AnswerJava(JavaAnswer::Back), None),
        (AnswerJava(JavaAnswer::Anyway), Some(Permission::Play)),
        (OpenVersions, None),
        (CloseVersions, None),
        (LoadVersions, versions),
        (FilterVersions(VersionFilter::Kind(None)), None),
        (PageVersions(Turn::Next), None),
        (ChooseVersion("1.21".into()), versions),
        (SearchCatalog("a".into()), search),
        (RetrySource(Source::Modrinth), search),
        (FilterCatalog(CatalogFilter::Downloads(true)), None),
        (PageCatalog(Turn::Next), search),
        (project, None),
        (RetryTask(task), None),
        (ShowTasks(true), None),
        (ExpandTasks(true), None),
        (ClearTasks(None), None),
        (ClearTasks(Some(task)), None),
        (CloseNotice, None),
        (CloseWindow, None),
        (Minimize, None),
        (Maximize, None),
        (Restore, None),
        (SetBounds(area), None),
        (ShowWindow, None),
    ]
}

#[test]
fn window_actions_need_their_permissions() {
    let spy = Spy::default();
    library(&spy);
    let coordinator = spy.coordinator(1, 16);
    let owner = coordinator.owner("window");
    let task = owner.load_library().unwrap().task;
    spy.run_all();
    let actions = actions(task);
    let window = Grants {
        window: true,
        ..Grants::default()
    };
    let mut full = Grants::owner();
    full.window = false;
    let blind = coordinator.client("blind", full);

    // Without a process that owns a window.
    for (action, _) in &actions {
        let reply = owner.act(action.clone()).wait();
        assert_eq!(reply, Err(Refusal::WindowRequired));
    }
    let ran = Arc::new(Mutex::new(vec![]));
    let log = ran.clone();
    coordinator.attach(move |order| {
        let log = log.clone();
        let _ = order.run(move |_, action| {
            log.lock().unwrap().push(action);
            Ok(())
        });
    });
    let ran = || std::mem::take(&mut *ran.lock().unwrap());
    for (action, needs) in actions {
        assert_eq!(
            blind.act(action.clone()).wait(),
            Err(Refusal::Denied),
            "{action:?}"
        );
        let client = coordinator.client("test", window.clone());
        if let Some(needs) = needs {
            assert_eq!(client.act(action.clone()).wait(), Err(Refusal::Denied));
            assert!(ran().is_empty());
            let request = client.request_access(needs).unwrap();
            owner.decide_access(request, true).unwrap();
        }
        assert_eq!(client.act(action.clone()).wait(), Ok(()), "{action:?}");
        assert_eq!(ran(), [action]);
    }

    // Going back to the automatic Java plays and changes the instance.
    let automatic = AnswerJava(JavaAnswer::Automatic);
    let client = coordinator.client("automatic", window);
    for needs in [Permission::Play, Permission::Edit, Permission::Java] {
        let denied = client.act(automatic.clone()).wait();
        assert_eq!(denied, Err(Refusal::Denied), "{needs:?}");
        let request = client.request_access(needs).unwrap();
        owner.decide_access(request, true).unwrap();
    }
    assert_eq!(client.act(automatic.clone()).wait(), Ok(()));
    assert_eq!(ran(), [automatic]);

    let answer = AnswerClose(CloseAnswer::Cancel);
    let copy = coordinator.client("window", Grants::owner());
    assert_eq!(copy.act(answer.clone()).wait(), Err(Refusal::Denied));
    assert_eq!(owner.act(answer.clone()).wait(), Ok(()));
    assert_eq!(ran(), [answer]);

    coordinator.close();
    assert_eq!(owner.act(ShowWindow).wait(), Err(Refusal::Closing));
    assert!(ran().is_empty());
}

#[test]
fn a_window_action_is_checked_on_the_way() {
    let spy = Spy::default();
    let coordinator = spy.coordinator(1, 16);
    let owner = coordinator.owner("window");
    let client = coordinator.client("test", Grants::owner());
    let orders = Arc::new(Mutex::new(vec![]));
    let sent = orders.clone();
    coordinator.attach(move |order| sent.lock().unwrap().push(order));
    let next = || orders.lock().unwrap().remove(0);
    let set = |allow: bool| match allow {
        true => {
            let request = client.request_access(Permission::Window).unwrap();
            owner.decide_access(request, true).unwrap();
        }
        false => {
            let revoked = owner.revoke_access(client.id(), Permission::Window);
            assert_eq!(revoked, Ok(true));
        }
    };

    // Revoked before it runs.
    let reply = client.act(Minimize);
    set(false);
    assert_eq!(next().run(|_, _| unreachable!()), Err(Refusal::Denied));
    assert_eq!(reply.wait(), Err(Refusal::Denied));

    // Revoked while it runs: the result is not delivered.
    set(true);
    let reply = client.act(Minimize);
    let _ = next().run(|_, _| {
        set(false);
        Ok(())
    });
    assert_eq!(reply.wait(), Err(Refusal::Denied));

    // Lost on the way.
    set(true);
    let reply = client.act(Minimize);
    drop(next());
    assert_eq!(reply.wait(), Err(Refusal::WindowRequired));

    let reply = client.act(Minimize);
    coordinator.close();
    let _ = next().run(|_, _| unreachable!());
    assert_eq!(reply.wait(), Err(Refusal::Closing));
}

#[test]
fn the_library_folder_and_the_view_need_their_permissions() {
    let spy = Spy::default();
    library(&spy);
    let coordinator = spy.coordinator(1, 16);
    let grants = |window, instances| Grants {
        window,
        instances,
        ..Grants::default()
    };
    let denied = Some(Refusal::Denied);
    let one = coordinator.client("one", grants(true, Instances::Only(vec![1])));
    assert_eq!(one.open_library_folder().err(), denied);
    let folder = one.act(OpenLibraryFolder).wait();
    assert_eq!(folder, Err(Refusal::Denied));
    let blind = coordinator.client("blind", grants(false, Instances::All));
    assert_eq!(blind.open_library_folder().err(), denied);
    assert_eq!(blind.keep_layout(Layout::List).err(), denied);
    assert_eq!(blind.layout(), None);

    // The folder opens before the library does.
    let all = coordinator.client("all", grants(true, Instances::All));
    let opened = all.open_library_folder().unwrap();
    spy.run_all();
    assert_eq!(opened.reply.wait(), Ok(()));
    assert_eq!(all.layout(), None);
    coordinator.owner("window").load_library().unwrap();
    spy.run_all();
    assert_eq!(all.layout(), Some(Layout::Grid));
    let kept = one.keep_layout(Layout::List).unwrap();
    spy.run_all();
    assert_eq!(kept.reply.wait(), Ok(()));
    assert_eq!(all.layout(), Some(Layout::List));
}
