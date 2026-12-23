use super::*;
use std::sync::mpsc::{Sender, channel};

const DENIED: Option<Refusal> = Some(Refusal::Denied);

fn loaded(spy: &Spy, running: usize) -> (Coordinator, Client) {
    library(spy);
    let coordinator = spy.coordinator(running, 16);
    let window = coordinator.owner("window");
    window.load_library().unwrap();
    spy.run_all();
    spy.ran();
    (coordinator, window)
}

fn versions() -> Grants {
    Grants {
        versions: true,
        ..only(&[2])
    }
}

/// The state of each task of `client`, as the owner sees it.
fn seen(owner: &Client, client: &Client) -> Vec<State> {
    let tasks = owner.tasks().into_iter();
    let theirs = tasks.filter(|t| t.client == client.id());
    theirs.map(|t| t.state).collect()
}

/// The states of every Play, without the library work it needed.
fn played(owner: &Client) -> Vec<State> {
    plays(owner).into_iter().map(|t| t.state).collect()
}

fn give(owner: &Client, client: &Client, permission: Permission) {
    let request = client.request_access(permission).unwrap();
    owner.decide_access(request, true).unwrap();
}

#[test]
fn only_the_owner_decides() {
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy, 1);
    let client = coordinator.client("test", Grants::default());
    // Every permission, but not the owner.
    let full = coordinator.client("window", Grants::owner());

    let request = client.request_access(Permission::Versions).unwrap();
    assert_eq!(client.request_access(Permission::Versions), Some(request));
    let expected = AccessRequest {
        id: request,
        client: client.id(),
        caller: "test".into(),
        permission: Permission::Versions,
    };
    let expected = [expected];
    assert_eq!(owner.access_requests(), expected);
    assert_eq!(client.access_requests(), expected);
    assert!(full.access_requests().is_empty());
    for other in [&client, &full] {
        assert_eq!(other.decide_access(request, true).err(), DENIED);
        let revoked = other.revoke_access(client.id(), Permission::Versions);
        assert_eq!(revoked.err(), DENIED);
    }
    assert_eq!(client.load_versions(Explicit).err(), DENIED);
    assert!(spy.started() == 0 && seen(&owner, &client).is_empty());

    owner.decide_access(request, false).unwrap();
    assert!(!client.has(Permission::Versions) && owner.access_requests().is_empty());
    let again = owner.decide_access(request, true).err();
    assert_eq!(again, Some(Refusal::MissingRequest));
    assert!(!client.has(Permission::Versions));

    let second = client.request_access(Permission::Versions).unwrap();
    assert_ne!(second, request);
    owner.decide_access(second, true).unwrap();
    assert!(client.clone().load_versions(Explicit).is_ok());
    assert_eq!(client.request_access(Permission::Versions), None);

    assert_eq!(owner.request_access(Permission::Edit), None);
    let own = owner.revoke_access(owner.id(), Permission::Edit).err();
    assert_eq!(own, Some(Refusal::OwnerAccess));
    assert!(owner.has(Permission::Edit));

    client.request_access(Permission::Edit).unwrap();
    let gone = client.id();
    spy.run_all();
    drop(client);
    assert!(owner.access_requests().is_empty());
    let revoked = owner.revoke_access(gone, Permission::Versions);
    assert_eq!(revoked, Ok(false));
}

#[test]
fn each_permission_changes_alone() {
    use Permission::*;
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy, 1);
    let all = [
        Search,
        Versions,
        Play,
        Read,
        Edit,
        Create,
        Select,
        Java,
        Window,
        Instance(2),
        Instance(9),
        AllInstances,
    ];
    for permission in all {
        let client = coordinator.client("test", Grants::default());
        assert_eq!(owner.revoke_access(client.id(), permission), Ok(false));
        give(&owner, &client, permission);
        let has: Vec<_> = all.into_iter().filter(|p| client.has(*p)).collect();
        match permission {
            AllInstances => assert_eq!(has, [Instance(2), Instance(9), AllInstances]),
            _ => assert_eq!(has, [permission]),
        }
        assert_eq!(owner.revoke_access(client.id(), permission), Ok(true));
        assert!(!all.into_iter().any(|p| client.has(p)));
    }

    // Taking one instance from all of them keeps only the others that exist.
    let full = coordinator.client("test", Grants::owner());
    let load = full.load_library().unwrap();
    assert_eq!(owner.revoke_access(full.id(), Instance(2)), Ok(true));
    assert_eq!(load.reply.wait(), Err(Stop::Canceled));
    assert!(full.library().is_none());
    assert_eq!(
        [1, 2, 3, 4].map(|id| full.has(Instance(id))),
        [true, false, true, false]
    );
    let load = full.load_library().unwrap();
    spy.run_all();
    assert_eq!(load.reply.wait().unwrap().len(), 2);
    assert_eq!(spy.ran(), ["load Some([1, 3])"]);
    assert_eq!(owner.revoke_access(full.id(), AllInstances), Ok(true));
    assert!(!full.has(Instance(1)) && full.has(Edit));
}

#[test]
fn revoked_work_in_a_queue_never_runs() {
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy, 1);
    let client = coordinator.client("test", versions());
    let before = spy.counts();
    // Has its turn, but its thread has not begun.
    let turn = client.check_version("turn", Explicit).unwrap();
    let queued = client.check_version("queued", Explicit).unwrap();
    let (attempt, parts) = client
        .submit(search(Sources::All, Scope::Global), Explicit)
        .unwrap();
    let hold = owner.select_instance(1).unwrap();
    let edit = client
        .edit_instance(target(&owner, 2), draft("B2"))
        .unwrap();
    // The lists of versions were read when both checks were admitted.
    let reads = spy.counts().1;
    assert_eq!(reads, before.1 + 2);

    for permission in [Permission::Versions, Permission::Search, Permission::Edit] {
        assert_eq!(owner.revoke_access(client.id(), permission), Ok(true));
        give(&owner, &client, permission);
    }
    for reply in [turn.reply, queued.reply] {
        assert_eq!(reply.wait(), Err(Stop::Canceled));
    }
    for (_, reply) in parts {
        assert_eq!(reply.wait(), Err(SourceError::Canceled));
    }
    assert_eq!(attempt.report().unwrap().outcome, Outcome::Canceled);
    assert_eq!(edit.reply.wait(), Err(Stop::Canceled));
    assert_eq!(seen(&owner, &client), vec![State::Canceled; 5]);

    spy.run_all();
    assert_eq!(hold.reply.wait(), Ok(()));
    assert_eq!(
        (spy.ran(), spy.counts()),
        (vec!["select 1".into()], (0, reads))
    );
    assert_eq!(seen(&owner, &client), vec![State::Canceled; 5]);
    assert_eq!(coordinator.0.queue.usage(), (0, 0));

    let again = client.check_version("again", Explicit).unwrap();
    spy.run_all();
    assert_eq!(again.reply.wait(), Ok(()));
}

#[test]
fn a_revocation_stops_later_steps_only() {
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy, 1);
    let client = coordinator.client("test", versions());
    let (attempt, mut parts) = client
        .submit(search(Sources::All, Scope::Global), Explicit)
        .unwrap();
    spy.step();
    assert!(parts.remove(0).1.wait().is_ok());
    owner
        .revoke_access(client.id(), Permission::Search)
        .unwrap();
    spy.run_all();
    let second = parts.remove(0).1.wait();
    assert_eq!(second, Err(SourceError::Canceled));
    assert_eq!(attempt.report().unwrap().outcome, Outcome::Partial);
    assert_eq!(spy.counts().0, 1);
    assert_eq!(seen(&owner, &client), [State::Succeeded, State::Canceled]);

    // The list that a check needs is running when it is revoked.
    spy.unlisted.store(true, Ordering::SeqCst);
    let check = client.check_version("1.21", Explicit).unwrap();
    let list = spy.jobs.lock().unwrap().pop_front().unwrap();
    owner
        .revoke_access(client.id(), Permission::Versions)
        .unwrap();
    list();
    spy.run_all();
    assert_eq!(check.reply.wait(), Err(Stop::Canceled));
    assert!(spy.ran().is_empty());
    assert_eq!(
        seen(&owner, &client)[2..],
        [State::Canceled, State::Canceled]
    );
}

#[test]
fn shared_work_continues_for_the_others() {
    for running in [false, true] {
        let usage = Usage::default();
        let (_, coordinator, owner) = scripted(Full(usage.clone()), |_, _| Ok(()));
        let a = coordinator.client("a", versions());
        let b = coordinator.client("b", versions());
        let held: Vec<_> = (0..if running { 0 } else { 4 })
            .map(|n| owner.check_version(&n.to_string(), Explicit).unwrap())
            .collect();
        let first = a.check_version("1.21", Explicit).unwrap();
        let second = b.check_version("1.21", Explicit).unwrap();
        let expected = [match running {
            true => State::Running,
            false => State::Queued,
        }];
        assert_eq!(seen(&owner, &a), expected);
        assert_eq!(owner.revoke_access(a.id(), Permission::Versions), Ok(true));
        assert_eq!(first.reply.wait(), Err(Stop::Canceled));
        assert_eq!(seen(&owner, &a), [State::Canceled]);
        assert_eq!(seen(&owner, &b), expected);
        assert!(a.tasks().is_empty() && !a.cancel(second.task));
        usage.open.store(true, Ordering::SeqCst);
        assert_eq!(second.reply.wait(), Ok(()));
        held.into_iter().for_each(|h| h.reply.wait().unwrap());
        assert_eq!(seen(&owner, &b), [State::Succeeded]);
        assert_eq!(seen(&owner, &a), [State::Canceled]);
    }
}

#[test]
fn a_started_write_finishes_undelivered() {
    let (spy, coordinator, owner) = scripted(Spy::default(), |_, _| Ok(()));
    let client = coordinator.client("test", only(&[2]));
    let b = target(&owner, 2);
    // The store waits for this lock in the middle of the edit.
    let items = spy.items.lock().unwrap();
    let edit = client.edit_instance(b, draft("B2")).unwrap();
    let next = client.edit_instance(b, draft("B3")).unwrap();
    eventually(|| !spy.ran.lock().unwrap().is_empty());
    owner.revoke_access(client.id(), Permission::Edit).unwrap();
    assert_eq!(edit.reply.wait(), Err(Stop::Canceled));
    assert_eq!(next.reply.wait(), Err(Stop::Canceled));
    coordinator.close();
    assert!(!coordinator.stopped());
    drop(items);
    eventually(|| coordinator.stopped());
    assert_eq!(spy.ran(), ["resolve 2 false", "edit 2"]);
    assert_eq!(owner.library().unwrap()[1].name, "B2");
    assert_eq!(seen(&owner, &client), [State::Canceled, State::Canceled]);
}

/// A game that takes one message per step, and counts the steps it began and the launches.
fn stepped() -> (Sender<Result<(), Stop>>, Arc<[AtomicUsize; 2]>, Script) {
    let (step, wait) = channel();
    let wait = Mutex::new(wait);
    let counts: Arc<[AtomicUsize; 2]> = Arc::default();
    let count = counts.clone();
    let script: Script = Box::new(move |_, session| {
        let hold = || wait.lock().unwrap().recv().unwrap();
        for n in 0..2 {
            let slot = session.enter().ok_or(Stop::Canceled)?;
            count[0].fetch_add(1, Ordering::SeqCst);
            session.report(Progress::Preparing("Files", n, 2));
            let result = hold();
            session.report(Progress::Preparing("Files", n + 1, 2));
            drop(slot);
            result?;
        }
        while !session.launch() {
            drop(session.enter().ok_or(Stop::Canceled)?);
        }
        count[1].fetch_add(1, Ordering::SeqCst);
        session.report(Progress::Running);
        hold()
    });
    (step, counts, script)
}

fn player(coordinator: &Coordinator) -> Client {
    coordinator.client("test", only(&[2]))
}

#[test]
fn a_revoked_preparation_ends_canceled() {
    // Running, failing after the revocation, and paused.
    for (paused, last) in [
        (false, Ok(())),
        (false, Err(Stop::Failed("secret".into()))),
        (true, Ok(())),
    ] {
        let (step, counts, script) = stepped();
        let (_, coordinator, owner) = scripted(Spy::default(), script);
        let client = player(&coordinator);
        let (task, reports) = start(&client, target(&owner, 2));
        assert_eq!(reports.recv(), Ok(Progress::Preparing("Files", 0, 2)));
        if paused {
            assert!(client.pause(task));
            step.send(Ok(())).unwrap();
            assert_eq!(reports.recv(), Ok(Progress::Preparing("Files", 1, 2)));
            eventually(|| played(&owner) == [State::Paused]);
        }
        owner.revoke_access(client.id(), Permission::Play).unwrap();
        assert!(!client.resume(task) && client.last_play().is_none());
        // Allowed again before the work notices.
        give(&owner, &client, Permission::Play);
        if !paused {
            step.send(last).unwrap();
        }
        assert_eq!(reports.iter().collect::<Vec<_>>(), [Progress::Canceled]);
        assert_eq!(played(&owner), [State::Canceled]);
        assert_eq!(owner.last_play().unwrap().progress, Progress::Canceled);
        assert_eq!([0, 1].map(|n| counts[n].load(Ordering::SeqCst)), [1, 0]);
        eventually(|| coordinator.0.queue.usage() == (0, 0));

        let (_, reports) = start(&client, target(&owner, 2));
        (0..3).for_each(|_| step.send(Ok(())).unwrap());
        assert_eq!(reports.iter().last(), Some(Progress::Finished));
    }
}

#[test]
fn a_play_waiting_for_the_library_never_starts() {
    let (_, counts, script) = stepped();
    let (spy, coordinator, owner) = scripted(Spy::default(), script);
    let client = player(&coordinator);
    let b = target(&owner, 2);
    let items = spy.items.lock().unwrap();
    let hold = owner.edit_instance(target(&owner, 1), draft("A2")).unwrap();
    let (_, reports) = start(&client, b);
    eventually(|| seen(&owner, &client).len() == 2);
    owner
        .revoke_access(client.id(), Permission::Instance(2))
        .unwrap();
    drop(items);
    hold.reply.wait().unwrap();
    assert_eq!(reports.iter().collect::<Vec<_>>(), [Progress::Canceled]);
    assert_eq!(seen(&owner, &client), [State::Canceled, State::Canceled]);
    assert_eq!(counts[0].load(Ordering::SeqCst), 0);
    assert_eq!(spy.ran(), ["resolve 1 false", "edit 1"]);
}

#[test]
fn an_open_game_stays_open_and_silent() {
    for end in [Ok(()), Err(Stop::Failed("exit 1".into()))] {
        let (step, counts, script) = stepped();
        let (_, coordinator, owner) = scripted(Spy::default(), script);
        let client = player(&coordinator);
        let (_, reports) = start(&client, target(&owner, 2));
        (0..2).for_each(|_| step.send(Ok(())).unwrap());
        while reports.recv().unwrap() != Progress::Running {}
        owner.revoke_access(client.id(), Permission::Play).unwrap();
        assert!(coordinator.activity().game);
        assert_eq!(owner.last_play().unwrap().progress, Progress::Running);
        assert!(client.tasks().is_empty() && client.last_play().is_none());
        give(&owner, &client, Permission::Play);
        step.send(end.clone()).unwrap();
        assert_eq!(reports.iter().count(), 0);
        let failed = State::Failed("exit 1".into());
        let (states, last) = match end {
            Ok(()) => (vec![State::Succeeded], Progress::Finished),
            Err(_) => (
                vec![State::Succeeded, failed],
                Progress::Failed("exit 1".into()),
            ),
        };
        assert_eq!(played(&owner), states);
        assert_eq!(owner.last_play().unwrap().progress, last);
        assert_eq!(counts[1].load(Ordering::SeqCst), 1);
    }
}

#[test]
fn other_permissions_do_not_stop_a_play() {
    let (step, _, script) = stepped();
    let (spy, coordinator, owner) = scripted(Spy::default(), script);
    let grants = Grants {
        select: true,
        ..only(&[2, 3])
    };
    let client = coordinator.client("test", grants);
    let b = target(&owner, 2);
    let items = spy.items.lock().unwrap();
    let hold = owner.edit_instance(target(&owner, 1), draft("A2")).unwrap();
    let (_, reports) = start(&client, b);
    eventually(|| seen(&owner, &client).len() == 2);
    for permission in [
        Permission::Select,
        Permission::Read,
        Permission::Instance(3),
    ] {
        assert_eq!(owner.revoke_access(client.id(), permission), Ok(true));
    }
    drop(items);
    hold.reply.wait().unwrap();
    (0..3).for_each(|_| step.send(Ok(())).unwrap());
    assert_eq!(reports.iter().last(), Some(Progress::Finished));
    // The selection does not move without its permission.
    assert_eq!(spy.ran().last().unwrap(), "resolve 2 false");
}

#[test]
fn a_full_queue_still_obeys_a_revocation() {
    let spy = Spy::default();
    let coordinator = spy.coordinator(1, 1);
    let owner = coordinator.owner("window");
    let client = coordinator.client("test", versions());
    client.check_version("1", Explicit).unwrap();
    client.check_version("2", Explicit).unwrap();
    assert_eq!(owner.load_versions(Explicit).err(), Some(Refusal::Busy));
    let request = client.request_access(Permission::Create).unwrap();
    owner.decide_access(request, true).unwrap();
    owner
        .revoke_access(client.id(), Permission::Versions)
        .unwrap();
    owner.load_versions(Explicit).unwrap();
    spy.run_all();
    assert_eq!(spy.ran(), ["list"]);
}

#[test]
fn access_changes_wake_only_those_concerned() {
    let spy = Spy::default();
    let coordinator = spy.coordinator(1, 16);
    let owner = coordinator.owner("window");
    let client = coordinator.client("a", versions());
    let other = coordinator.client("b", versions());
    let mut changes = [&owner, &client, &other].map(Client::changes);
    let mut woken = || {
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        changes
            .each_mut()
            .map(|c| std::pin::pin!(c.next()).poll(&mut cx).is_ready())
    };
    assert_eq!(woken(), [false; 3]);
    let request = client.request_access(Permission::Create).unwrap();
    assert_eq!(woken(), [true, true, false]);
    client.request_access(Permission::Create).unwrap();
    assert_eq!(woken(), [false; 3]);
    owner.decide_access(request, true).unwrap();
    assert_eq!(woken(), [true, true, false]);
    owner
        .revoke_access(client.id(), Permission::Versions)
        .unwrap();
    assert_eq!(woken(), [true, true, false]);
    // Nothing about the work it can no longer see.
    owner.load_versions(Explicit).unwrap();
    assert_eq!(woken(), [true, false, true]);
}

#[test]
fn revoking_races_with_starting_and_delivering() {
    let (_, coordinator, owner) = scripted(Usage::default(), |_, _| Ok(()));
    let b = target(&owner, 2);
    for n in 0..300 {
        let client = coordinator.client("test", versions());
        let (check, load) = std::thread::scope(|scope| {
            let work = scope.spawn(|| {
                let check = client.check_version(&format!("{n}"), Explicit);
                (check, client.load_library())
            });
            if n % 3 > 0 {
                std::thread::sleep(std::time::Duration::from_micros(n % 100 * 4));
            }
            owner
                .revoke_access(client.id(), Permission::Versions)
                .unwrap();
            owner
                .revoke_access(client.id(), Permission::Instance(2))
                .unwrap();
            // Loading none of the instances is still allowed.
            let none = Work::LoadLibrary(Instances::Only(vec![]));
            let left = |t: &Task| t.client == client.id() && t.state.active() && t.work != none;
            assert!(!owner.tasks().iter().any(left));
            // Nothing canceled comes back.
            give(&owner, &client, Permission::Versions);
            work.join().unwrap()
        });
        let state = |id| {
            owner
                .tasks()
                .into_iter()
                .find(|t| t.id == id)
                .unwrap()
                .state
        };
        if let Ok(check) = check {
            let expected = match check.reply.wait() {
                Ok(()) => State::Succeeded,
                Err(stop) => {
                    assert_eq!(stop, Stop::Canceled);
                    State::Canceled
                }
            };
            assert_eq!(state(check.task), expected);
        }
        if let Ok(load) = load {
            let expected = match load.reply.wait() {
                Ok(_) => State::Succeeded,
                Err(stop) => {
                    assert_eq!(stop, Stop::Canceled);
                    State::Canceled
                }
            };
            assert_eq!(state(load.task), expected);
        }
        assert_eq!(client.edit_instance(b, draft("X")).err(), DENIED);
    }
    eventually(|| coordinator.0.queue.usage() == (0, 0));
}

#[test]
fn revoking_races_with_launching_and_reporting() {
    let revoked = Arc::new(AtomicBool::new(false));
    let (after, launches) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (done, late, count) = (revoked.clone(), after.clone(), launches.clone());
    let (_, coordinator, owner) = scripted(Spy::default(), move |_, session| {
        for n in 0..20 {
            let _slot = session.enter().ok_or(Stop::Canceled)?;
            let step = if done.load(Ordering::SeqCst) {
                "Late"
            } else {
                "Files"
            };
            session.report(Progress::Preparing(step, n, 20));
        }
        if !session.launch() {
            return Err(Stop::Canceled);
        }
        count.fetch_add(1, Ordering::SeqCst);
        session.report(Progress::Running);
        while !done.load(Ordering::SeqCst) {
            std::thread::yield_now();
        }
        Ok(())
    });
    let b = target(&owner, 2);
    let mut opened = 0;
    for n in 0..300 {
        revoked.store(false, Ordering::SeqCst);
        let client = player(&coordinator);
        let (tx, reports) = channel();
        let late = late.clone();
        let send = move |progress: Progress| {
            if matches!(progress, Progress::Preparing("Late", ..)) {
                late.fetch_add(1, Ordering::SeqCst);
            }
            drop(tx.send(progress));
        };
        client.play(b, send).unwrap();
        std::thread::sleep(std::time::Duration::from_micros(n % 100 * 5));
        owner.revoke_access(client.id(), Permission::Play).unwrap();
        revoked.store(true, Ordering::SeqCst);
        let reports: Vec<_> = reports.iter().collect();
        eventually(|| !owner.last_play().unwrap().active());
        let launched = launches.swap(0, Ordering::SeqCst);
        opened += launched;
        let prepared = owner
            .tasks()
            .into_iter()
            .rfind(|t| t.client == client.id() && matches!(t.work, Work::Prepare { .. }));
        let (state, last) = match launched {
            0 => (State::Canceled, Progress::Canceled),
            _ => (State::Succeeded, Progress::Finished),
        };
        assert_eq!(prepared.unwrap().state, state);
        assert_eq!(owner.last_play().unwrap().progress, last);
        let ends = reports.iter().filter(|p| **p == Progress::Canceled).count();
        assert_eq!(ends, usize::from(launched == 0));
        assert!(!reports.contains(&Progress::Finished));
    }
    assert_eq!(after.load(Ordering::SeqCst), 0);
    println!("{opened} of 300 opened");
}
