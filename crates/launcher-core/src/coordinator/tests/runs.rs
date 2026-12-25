use super::*;
use crate::runs::{End, Run};
use std::sync::atomic::AtomicI64;
use std::time::Duration;

/// The instance, its exit code, and whether the game reports success.
type Ending = (i64, Option<i32>, bool);

/// Games that stay open until told how to end, with a clock that only the test moves.
#[derive(Clone, Default)]
struct Timed {
    ends: Arc<Mutex<Vec<Ending>>>,
    date: Arc<AtomicI64>,
    awake: Arc<AtomicU64>,
}

impl Games for Timed {
    fn play(&self, item: &Instance, _: &JvmSettings, session: &Session) -> Result<(), Stop> {
        if item.id == 3 {
            return Err(Stop::Failed("no files".into()));
        }
        assert!(session.launch());
        session.report(Progress::Running);
        loop {
            let mut ends = self.ends.lock().unwrap();
            if let Some(at) = ends.iter().position(|(id, ..)| *id == item.id) {
                let (_, code, good) = ends.remove(at);
                code.into_iter().for_each(|code| session.exited(code));
                return good.then_some(()).ok_or(Stop::Failed("exit".into()));
            }
            drop(ends);
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    fn date(&self) -> i64 {
        self.date.load(Ordering::SeqCst)
    }
    fn awake(&self) -> Duration {
        Duration::from_secs(self.awake.load(Ordering::SeqCst))
    }
}

impl Timed {
    fn new() -> (Self, Spy, Coordinator, Client) {
        let (timed, spy) = (Self::default(), Spy::default());
        timed.date.store(1000, Ordering::SeqCst);
        library(&spy);
        let coordinator = Coordinator::new(
            spy.clone(),
            spy.clone(),
            spy.clone(),
            spy.clone(),
            timed.clone(),
            LIMITS,
            Box::new(|job| drop(std::thread::spawn(job))),
        );
        let window = coordinator.owner("window");
        window.load_library().unwrap().reply.wait().unwrap();
        (timed, spy, coordinator, window)
    }

    fn pass(&self, date: i64, awake: u64) {
        self.date.fetch_add(date, Ordering::SeqCst);
        self.awake.fetch_add(awake, Ordering::SeqCst);
    }

    fn end(&self, id: i64, code: Option<i32>, good: bool) {
        self.ends.lock().unwrap().push((id, code, good));
    }
}

fn open(client: &Client, id: i64) -> Reports {
    open_at(client, target(client, id))
}

fn open_at(client: &Client, target: Target) -> Reports {
    let (_, reports) = start(client, target);
    assert_eq!(reports.recv(), Ok(Progress::Running));
    reports
}

fn listed(client: &Client, id: i64) -> Vec<Run> {
    client.runs(id).unwrap().0
}

#[test]
fn each_end_is_recorded_once() {
    let (timed, spy, _, window) = Timed::new();
    let before = target(&window, 1);
    let first = open(&window, 1);
    let second = open(&window, 2);
    eventually(|| listed(&window, 1).len() == 1 && listed(&window, 2).len() == 1);
    assert_eq!(listed(&window, 1)[0].end, None);
    assert_eq!(window.runs(1).unwrap().last_played(), None);

    // An hour passed, half of it asleep.
    timed.pass(3600, 1800);
    timed.end(1, Some(0), true);
    assert_eq!(first.iter().last(), Some(Progress::Finished));
    let runs = window.runs(1).unwrap();
    assert_eq!(
        (runs.last_played(), runs.total_seconds()),
        (Some(4600), 1800)
    );
    assert_eq!(runs.0[0].end, Some(End::Closed));
    assert_eq!(listed(&window, 2)[0].end, None);
    // An edit in progress is still valid.
    assert_eq!(target(&window, 1), before);

    // The date goes back during the game.
    let first = open(&window, 1);
    timed.pass(-4000, 60);
    timed.end(1, Some(-1), false);
    assert!(matches!(first.iter().last(), Some(Progress::Failed(_))));
    let runs = window.runs(1).unwrap();
    assert_eq!(
        (runs.last_played(), runs.total_seconds()),
        (Some(600), 1860)
    );
    assert_eq!(runs.0[1].end, Some(End::Error(-1)));

    timed.end(2, None, false);
    second.iter().last();
    assert_eq!(listed(&window, 2)[0].end, Some(End::Unknown));
    // It never opened.
    let (_, third) = start(&window, target(&window, 3));
    assert!(matches!(third.iter().last(), Some(Progress::Failed(_))));
    assert!(listed(&window, 3).is_empty());

    // What is stored is what is shown, also after another load.
    window.load_library().unwrap().reply.wait().unwrap();
    let stored = spy.runs().unwrap();
    assert_eq!(stored.len(), 3);
    for id in [1, 2] {
        let theirs = stored.iter().filter(|run| run.instance == id).cloned();
        assert_eq!(listed(&window, id), theirs.collect::<Vec<_>>());
    }
    let delete = window.delete_instance(target(&window, 1)).unwrap();
    delete.reply.wait().unwrap();
    assert!(window.runs(1).is_none());
    assert!(!listed(&window, 2).is_empty());
}

#[test]
fn a_run_that_cannot_be_saved_does_not_stop_the_game() {
    let (timed, spy, _, window) = Timed::new();
    let play = || window.last_play().unwrap();
    // The start fails and a later save has all of it.
    spy.full.store(true, Ordering::SeqCst);
    let reports = open(&window, 1);
    timed.pass(120, 120);
    std::thread::sleep(Duration::from_millis(60));
    assert!(listed(&window, 1).is_empty() && play().active());
    spy.full.store(false, Ordering::SeqCst);
    eventually(|| listed(&window, 1).len() == 1);
    let run = listed(&window, 1).remove(0);
    assert_eq!((run.started, run.seconds, run.end), (1000, 120, None));

    // The end fails, so it stays as the last save left it.
    spy.full.store(true, Ordering::SeqCst);
    timed.pass(60, 60);
    timed.end(1, Some(0), true);
    assert_eq!(reports.iter().last(), Some(Progress::Finished));
    assert_eq!(play().unrecorded.as_deref(), Some("full"));
    let run = listed(&window, 1).remove(0);
    assert_eq!((run.seconds, run.end), (120, Some(End::Unknown)));

    spy.full.store(false, Ordering::SeqCst);
    let reports = open(&window, 1);
    timed.end(1, Some(0), true);
    reports.iter().last();
    assert_eq!(play().unrecorded, None);
    assert_eq!(listed(&window, 1).len(), 2);
}

#[test]
fn only_who_may_read_an_instance_sees_its_runs() {
    let (timed, _, coordinator, window) = Timed::new();
    let reader = coordinator.client(
        "reader",
        Grants {
            play: false,
            ..only(&[1])
        },
    );
    let blind = coordinator.client(
        "blind",
        Grants {
            read: false,
            ..only(&[1])
        },
    );
    // Its permission to play goes away with the game open, and the run is still recorded.
    let player = coordinator.client("player", only(&[1]));
    let reports = open_at(&player, target(&window, 1));
    let revoked = window.revoke_access(player.id(), Permission::Play);
    assert_eq!(revoked, Ok(true));
    timed.pass(60, 60);
    // Closing cancels other work and keeps this.
    coordinator.close();
    timed.end(1, Some(0), true);
    eventually(|| !window.last_play().unwrap().active());
    assert_eq!(reports.iter().last(), None);
    let runs = window.runs(1).unwrap();
    assert_eq!((runs.total_seconds(), runs.0.len()), (60, 1));
    assert_eq!(runs.0[0].end, Some(End::Closed));
    assert_eq!(reader.runs(1), Some(runs));
    assert!(blind.runs(1).is_none());
    assert!(reader.runs(2).is_none() && window.runs(9).is_none());
}
