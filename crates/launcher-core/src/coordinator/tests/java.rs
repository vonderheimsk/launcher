use super::*;
use crate::java::TEMURIN;

const ASKED: Mismatch = Mismatch {
    needed: 21,
    found: 25,
};

/// Opens an instance once its Java was accepted.
struct Picky;

impl Games for Picky {
    fn play(&self, item: &Instance, _: &JvmSettings, _: &Session) -> Result<(), Stop> {
        let own = &item.config.overrides;
        match own.java.is_none() || own.java_accepted == Some(ASKED) {
            true => Ok(()),
            false => Err(Stop::Java(ASKED)),
        }
    }
}

/// B uses Temurin 25.
fn loaded(spy: &Spy) -> (Coordinator, Client) {
    library(spy);
    spy.items.lock().unwrap()[1].config.overrides.java = Some(temurin("25.0.1+8"));
    let jobs = spy.jobs.clone();
    let coordinator = Coordinator::new(
        spy.clone(),
        spy.clone(),
        spy.clone(),
        spy.clone(),
        Picky,
        LIMITS,
        Box::new(move |job| jobs.lock().unwrap().push_back(job)),
    );
    let owner = coordinator.owner("window");
    owner.load_library().unwrap();
    spy.run_all();
    spy.ran();
    (coordinator, owner)
}

fn temurin(version: &str) -> Java {
    Java::Distribution {
        name: TEMURIN.into(),
        version: version.into(),
    }
}

fn local(folder: &str) -> Java {
    Java::Local(format!("C:\\{folder}\\bin\\java.exe"))
}

fn with(java: Option<Java>, java_accepted: Option<Mismatch>) -> Draft {
    let mut draft = draft("New");
    draft.config.overrides.java = java;
    draft.config.overrides.java_accepted = java_accepted;
    draft
}

fn b(client: &Client) -> Instance {
    let mut items = client.library().unwrap().into_iter();
    items.find(|item| item.id == 2).unwrap()
}

fn accepted(client: &Client) -> Option<Mismatch> {
    b(client).config.overrides.java_accepted
}

/// The last report of a Play of B.
fn play(spy: &Spy, clients: [&Client; 2], accepted: Option<Mismatch>) -> Progress {
    let [owner, client] = clients;
    let target = b(owner).target();
    match accepted {
        Some(mismatch) => client.play_anyway(target, mismatch, |_| {}),
        None => client.play(target, |_| {}),
    }
    .unwrap();
    eventually(|| {
        spy.run_all();
        !client.last_play().unwrap().active()
    });
    client.last_play().unwrap().progress
}

#[test]
fn an_accepted_java_is_asked_once_per_choice() {
    let spy = Spy::default();
    let (_, owner) = loaded(&spy);
    let edit = |draft| {
        let edit = owner.edit_instance(b(&owner).target(), draft).unwrap();
        spy.run_all();
        edit.reply.wait().unwrap();
    };
    assert_eq!(play(&spy, [&owner, &owner], None), Progress::AskJava(ASKED));
    let tasks = owner.tasks();
    let prepared = |task: &&crate::tasks::Task| matches!(task.work, Work::Prepare { .. });
    let last = tasks.iter().rfind(prepared).unwrap();
    assert_eq!(last.state, State::Canceled);
    assert_eq!(accepted(&owner), None);

    // Another difference than the one that was shown.
    let other = Mismatch {
        needed: 17,
        found: 25,
    };
    let asked = play(&spy, [&owner, &owner], Some(other));
    assert_eq!(asked, Progress::AskJava(ASKED));
    assert_eq!(
        play(&spy, [&owner, &owner], Some(ASKED)),
        Progress::Finished
    );
    assert_eq!(accepted(&owner), Some(ASKED));
    assert_eq!(play(&spy, [&owner, &owner], None), Progress::Finished);

    // A draft neither gives nor takes the answer. Another Java forgets it.
    let same = || Some(temurin("25.0.1+8"));
    edit(with(same(), None));
    assert_eq!(accepted(&owner), Some(ASKED));
    let mut newer = with(same(), Some(ASKED));
    newer.config.minecraft = "1.20.1".into();
    edit(newer);
    assert_eq!(accepted(&owner), None);
    edit(with(Some(temurin("25.0.2+10")), Some(ASKED)));
    assert_eq!(accepted(&owner), None);
    let new = owner
        .create_instance("k", with(same(), Some(ASKED)))
        .unwrap();
    spy.run_all();
    let id = new.reply.wait().unwrap();
    let items = owner.library().unwrap();
    let new = items.iter().find(|item| item.id == id).unwrap();
    assert_eq!(new.config.overrides.java_accepted, None);
}

#[test]
fn accepting_without_the_java_permission_counts_once() {
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy);
    let client = coordinator.client("test", only(&[2]));
    spy.ran();
    let revision = b(&owner).revision();
    assert_eq!(
        play(&spy, [&owner, &client], Some(ASKED)),
        Progress::Finished
    );
    assert_eq!(b(&owner).revision(), revision);
    assert_eq!(spy.ran(), ["resolve 2 false"]);
    assert_eq!(
        play(&spy, [&owner, &client], None),
        Progress::AskJava(ASKED)
    );

    let mut blind = only(&[1]);
    blind.java = true;
    let blind = coordinator.client("test", blind);
    let refused = blind.play_anyway(b(&owner).target(), ASKED, |_| {});
    assert_eq!(refused.err(), Some(Refusal::Denied));
}

#[test]
fn a_local_java_runs_only_for_who_may_choose_it() {
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy);
    let client = coordinator.client("test", only(&[2]));
    let old = b(&owner).target();
    let denied = Some(Refusal::Denied);
    let draft = with(Some(local("a")), None);
    assert_eq!(client.edit_instance(old, draft.clone()).err(), denied);
    // It cannot store the answer either.
    let answer = with(Some(temurin("25.0.1+8")), Some(ASKED));
    assert_eq!(client.edit_instance(old, answer).err(), denied);
    assert!(spy.ran().is_empty() && spy.started() == 0);

    let edit = |target, draft| {
        let edit = owner.edit_instance(target, draft).unwrap();
        spy.run_all();
        edit.reply.wait()
    };
    let broken = with(Some(local("broken")), None);
    let failed = Err(Stop::Failed("not Java".into()));
    assert_eq!(edit(old, broken), failed);
    assert_eq!(spy.ran(), ["run"]);
    // Never the path, which is private.
    assert!(!format!("{:?}", owner.tasks()).contains("broken"));
    let loose = Java::Local("java.exe".into());
    let failed = Err(Stop::Failed(i18n::JAVA_PATH.into()));
    assert_eq!(edit(old, with(Some(loose), None)), failed);
    assert!(spy.ran().is_empty());

    assert!(edit(old, draft.clone()).is_ok());
    assert_eq!(spy.ran(), ["run", "resolve 2 false", "edit 2"]);
    // The same path is not run again, and nothing runs for an older version.
    assert!(edit(b(&owner).target(), draft).is_ok());
    assert_eq!(edit(old, with(Some(local("c")), None)), Err(Stop::Stale));
    assert_eq!(spy.ran(), ["resolve 2 false", "edit 2"]);

    // Revoked while the work waited.
    let client = coordinator.client("late", Grants::owner());
    let edit = client.edit_instance(b(&owner).target(), with(Some(local("d")), None));
    owner.revoke_access(client.id(), Permission::Java).unwrap();
    spy.run_all();
    let denied = Err(Stop::Failed(i18n::ACTION_DENIED.into()));
    assert_eq!(edit.unwrap().reply.wait(), denied);
    assert!(spy.ran().is_empty());
}

#[test]
fn the_java_list_needs_the_versions_permission() {
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy);
    let client = coordinator.client("test", only(&[2]));
    let denied = Some(Refusal::Denied);
    assert_eq!(client.load_java(Explicit).err(), denied);
    assert_eq!(client.needed_java("1.21.1"), None);
    assert!(spy.ran().is_empty() && spy.started() == 0);
    assert_eq!(owner.needed_java("1.21.1"), Some(21));
    let list = owner.load_java(Explicit).unwrap();
    spy.run_all();
    assert_eq!(list.reply.wait().unwrap(), ["21.0.5+11"]);
    assert_eq!(spy.ran(), ["java"]);
}
