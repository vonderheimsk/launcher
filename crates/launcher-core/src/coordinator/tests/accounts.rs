use super::*;
use AccountChange::{Rename, SetDefault};

/// A keeps the account Alex and C keeps Steve. B follows the default, which is Alex.
fn loaded(spy: &Spy) -> (Coordinator, Client) {
    let coordinator = library(spy);
    let roster = Roster {
        accounts: vec![(1, "Alex".into()), (2, "Steve".into())],
        default: Some(1),
    };
    for (item, account) in spy
        .items
        .lock()
        .unwrap()
        .iter_mut()
        .zip([Some(1), None, Some(2)])
    {
        item.account = account;
        item.player = roster.player(account).unwrap().into();
    }
    *spy.roster.lock().unwrap() = roster;
    let owner = coordinator.owner("window");
    owner.load_library().unwrap();
    spy.run_all();
    spy.ran();
    (coordinator, owner)
}

fn manager(instances: Instances) -> Grants {
    Grants {
        accounts: true,
        read: true,
        window: true,
        instances,
        ..Grants::default()
    }
}

fn failed(reason: &str) -> Result<(), Stop> {
    Err(Stop::Failed(reason.into()))
}

#[test]
fn managing_accounts_needs_every_instance() {
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy);
    coordinator.attach(|order| {
        let _ = order.run(|_, _| Ok(()));
    });
    let seen = owner.accounts().unwrap().revision;
    let mut blind = Grants::owner();
    blind.accounts = false;
    let some = manager(Instances::Only(vec![1, 2, 3]));
    let ask = WindowAction::AskAccount(AccountQuestion::Remove(2));
    let answer = WindowAction::AnswerAccount(true);
    for grants in [blind, some, Grants::default()] {
        let client = coordinator.client("test", grants);
        let denied = Some(Refusal::Denied);
        assert_eq!(client.create_account("New").err(), denied);
        assert_eq!(client.change_account(SetDefault(2), seen).err(), denied);
        for action in [&ask, &answer] {
            assert_eq!(client.act(action.clone()).wait().err(), denied);
        }
    }
    assert!(spy.ran().is_empty() && spy.started() == 0);

    let client = coordinator.client("test", manager(Instances::All));
    for action in [ask, answer] {
        assert_eq!(client.act(action).wait(), Ok(()));
    }
    let change = client
        .change_account(Rename(1, "Max".into()), seen)
        .unwrap();
    spy.run_all();
    assert_eq!(change.reply.wait(), Ok(()));
    let players = owner.library().unwrap().into_iter().map(|item| item.player);
    assert_eq!(players.collect::<Vec<_>>(), ["Max", "Max", "Steve"]);
}

#[test]
fn a_client_sees_only_the_accounts_of_its_instances() {
    let spy = Spy::default();
    let (coordinator, owner) = loaded(&spy);
    let all = owner.accounts().unwrap();
    let users: Vec<_> = all
        .list
        .iter()
        .map(|a| (a.id, &a.own[..], &a.followers[..]))
        .collect();
    assert_eq!(users, [(1, &[1][..], &[2][..]), (2, &[3][..], &[][..])]);
    assert_eq!(
        coordinator.client("none", Grants::default()).accounts(),
        None
    );

    for (instance, account, hidden) in [(2, 1, 2), (3, 2, 1)] {
        let client = coordinator.client("test", only(&[instance]));
        let seen = client.accounts().unwrap();
        let [one] = &seen.list[..] else {
            panic!("{seen:?}")
        };
        assert_eq!(one.id, account);
        assert_eq!([&one.own[..], &one.followers[..]].concat(), [instance]);
        let edit = |account| {
            let item = &client.library().unwrap_or(owner.library().unwrap());
            let item = item.iter().find(|item| item.id == instance).unwrap();
            let draft = Draft {
                account,
                ..draft("New")
            };
            let edit = client.edit_instance(item.target(), draft).unwrap();
            spy.run_all();
            edit.reply.wait().map(drop)
        };
        for account in [hidden, 9] {
            assert_eq!(edit(Some(account)), failed(i18n::ACCOUNT_MISSING));
        }
        assert_eq!(edit(Some(account)), Ok(()));
    }
    // C keeps Steve, so following the default would tell its client who that is.
    let client = coordinator.client("test", only(&[3]));
    let c = owner.library().unwrap()[2].target();
    let edit = client.edit_instance(c, draft("C")).unwrap();
    spy.run_all();
    assert_eq!(edit.reply.wait().map(drop), failed(i18n::ACCOUNT_MISSING));
}

#[test]
fn a_change_uses_the_accounts_that_were_seen() {
    let spy = Spy::default();
    let (_, owner) = loaded(&spy);
    let seen = owner.accounts().unwrap().revision;
    let first = owner.change_account(SetDefault(2), seen).unwrap();
    let second = owner.change_account(Rename(2, "Max".into()), seen).unwrap();
    spy.run_all();
    assert_eq!(first.reply.wait(), Ok(()));
    assert_eq!(second.reply.wait(), failed(i18n::STALE_ACCOUNTS));
    assert_eq!(spy.ran(), ["SetDefault(2)"]);
    assert_eq!(owner.library().unwrap()[1].player, "Steve");
}

#[test]
fn the_player_of_an_open_game_stays() {
    let spy = Spy::default();
    let (_, owner) = loaded(&spy);
    let seen = owner.accounts().unwrap().revision;
    let b = owner.library().unwrap()[1].target();
    let waited = owner.change_account(SetDefault(2), seen).unwrap();
    owner.play(b, |_| {}).unwrap();
    let in_use = Some(Refusal::AccountInUse);
    assert_eq!(owner.change_account(SetDefault(2), seen).err(), in_use);
    let rename = |id| owner.change_account(Rename(id, "Max".into()), seen);
    assert_eq!(rename(1).err(), in_use);
    let other = rename(2).unwrap();
    spy.run_all();
    assert_eq!(waited.reply.wait(), failed(i18n::ACCOUNT_IN_USE));
    assert_eq!(other.reply.wait(), Ok(()));
    eventually(|| {
        spy.run_all();
        !owner.last_play().unwrap().active()
    });
}
