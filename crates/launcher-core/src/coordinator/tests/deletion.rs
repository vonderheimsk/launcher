use super::*;

fn grants(delete: bool, ids: &[i64]) -> Grants {
    Grants {
        delete,
        read: true,
        edit: true,
        play: true,
        window: ids.contains(&1),
        create: true,
        instances: Instances::Only(ids.to_vec()),
        ..Grants::default()
    }
}

fn loaded(spy: &Spy) -> (Coordinator, Client) {
    let coordinator = library(spy);
    let owner = coordinator.owner("window");
    owner.load_library().unwrap();
    spy.run_all();
    spy.ran();
    (coordinator, owner)
}

#[test]
fn deleting_needs_its_own_permission() {
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy);
    coordinator.attach(|order| {
        let _ = order.run(|_, _| Ok(()));
    });
    let b = target(&owner, 2);
    let denied = Some(Refusal::Denied);
    for grants in [grants(false, &[2]), grants(true, &[1])] {
        let client = coordinator.client("test", grants);
        assert_eq!(client.delete_instance(b).err(), denied);
        assert_eq!(client.instance_contents(2).err(), denied);
        assert_eq!(client.open_folder(2).err(), denied);
        let ask = client.act(WindowAction::AskDelete(2)).wait();
        assert_eq!(ask.err(), denied);
    }
    assert!(spy.ran().is_empty() && spy.started() == 0);

    let asks = coordinator.client("test", grants(true, &[1, 2]));
    assert_eq!(asks.act(WindowAction::AskDelete(2)).wait(), Ok(()));

    let client = coordinator.client("test", grants(true, &[2]));
    let contents = client.instance_contents(2).unwrap();
    let gone = client.delete_instance(b).unwrap();
    spy.run_all();
    assert_eq!(contents.reply.wait().unwrap().worlds, 2);
    assert_eq!(gone.reply.wait(), Ok(()));
    let left: Vec<_> = owner.library().unwrap().iter().map(|i| i.id).collect();
    assert!(!left.contains(&2) && left.contains(&1));
    // The task keeps its name.
    let named =
        |task: &Task| matches!(&task.work, Work::DeleteInstance { name, .. } if !name.is_empty());
    assert!(owner.tasks().iter().any(named));
    assert_eq!(
        client.delete_instance(b).err(),
        Some(Refusal::MissingProject)
    );
}

#[test]
fn a_changed_or_revoked_deletion_removes_nothing() {
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy);
    let old = target(&owner, 2);
    let mut draft = Draft {
        name: "Renamed".into(),
        account: None,
        place: None,
        config: owner.library().unwrap()[0].config.clone(),
    };
    let edit = owner.edit_instance(old, draft.clone()).unwrap();
    let stale = owner.delete_instance(old).unwrap();
    spy.run_all();
    edit.reply.wait().unwrap();
    assert_eq!(stale.reply.wait(), Err(Stop::Stale));

    let client = coordinator.client("test", grants(true, &[2]));
    let now = target(&owner, 2);
    let revoked = client.delete_instance(now).unwrap();
    owner
        .revoke_access(client.id(), Permission::Delete)
        .unwrap();
    spy.run_all();
    assert_eq!(revoked.reply.wait(), Err(Stop::Canceled));
    assert!(owner.library().unwrap().iter().any(|item| item.id == 2));

    // What waits behind the deletion finds it gone.
    draft.name = "Late".into();
    let gone = owner.delete_instance(now).unwrap();
    let again = owner.delete_instance(now).unwrap();
    spy.run_all();
    assert_eq!(gone.reply.wait(), Ok(()));
    assert!(again.reply.wait().is_err());

    // A `Play` that starts before the deletion runs keeps the instance.
    let first = target(&owner, 1);
    let late = owner.delete_instance(first).unwrap();
    owner.play(first, |_| {}).unwrap();
    let kept = Stop::Failed(i18n::INSTANCE_IN_USE.into());
    spy.run_all();
    assert_eq!(late.reply.wait(), Err(kept));
    assert!(owner.library().unwrap().iter().any(|item| item.id == 1));
}

#[test]
fn an_instance_in_use_is_not_deleted() {
    let (_, _, window, end) = open_games();
    let (_, reports) = start(&window, target(&window, 1));
    assert!(matches!(reports.recv(), Ok(Progress::Running)));
    let refused = window.delete_instance(target(&window, 1)).err();
    assert_eq!(refused, Some(Refusal::InUse));
    let other = window.delete_instance(target(&window, 2)).unwrap();
    assert_eq!(other.reply.wait(), Ok(()));
    assert_eq!(window.last_play().unwrap().progress, Progress::Running);
    end(1, Ok(()));
    assert!(matches!(reports.iter().last(), Some(Progress::Finished)));
}
