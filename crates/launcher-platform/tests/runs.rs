use anyhow::Result;
use launcher_core::{
    accounts::AccountChange,
    config::Configuration,
    library::{Draft, Store},
    runs::{End, Run},
};
use launcher_platform::{Library, LibraryStore};
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
};

struct Data(PathBuf);

impl Drop for Data {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn data(name: &str) -> Data {
    let root = std::env::temp_dir().join(format!("launcher-runs-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    Data(root)
}

fn filled(root: &Path) -> Result<Library> {
    let mut library = Library::open(root)?;
    library.change_accounts(&AccountChange::Create("Player".into()))?;
    for name in ["A", "B"] {
        let draft = Draft {
            name: name.into(),
            account: None,
            place: None,
            config: Configuration::reference(name == "B"),
        };
        library.create(&draft, true)?;
    }
    Ok(library)
}

fn database(root: &Path) -> Result<Connection> {
    Ok(Connection::open(root.join("library.sqlite3"))?)
}

fn run(instance: i64, seconds: i64, end: Option<End>) -> Run {
    Run {
        id: 0,
        instance,
        started: 1000,
        ended: 1000 + seconds,
        seconds,
        end,
    }
}

#[test]
fn a_run_without_its_end_becomes_unknown_and_stays_so() -> Result<()> {
    let data = data("unknown");
    let library = filled(&data.0)?;
    let mut expected = vec![];
    for end in [End::Closed, End::Error(-1073741819), End::Error(1)] {
        let mut whole = run(1, 5, None);
        whole.id = library.save_run(&whole)?;
        whole.end = Some(end);
        assert_eq!(library.save_run(&whole)?, whole.id);
        expected.push(whole);
    }
    // The launcher ends after the second save.
    let mut lost = run(2, 0, None);
    lost.id = library.save_run(&lost)?;
    (lost.seconds, lost.ended) = (120, 1120);
    library.save_run(&lost)?;
    drop(library);
    lost.end = Some(End::Unknown);
    expected.push(lost);
    for _ in 0..2 {
        assert_eq!(Library::open(&data.0)?.runs()?, expected);
    }
    Ok(())
}

#[test]
fn dev_13_libraries_gain_the_runs_and_keep_a_copy() -> Result<()> {
    let data = data("migration");
    drop(filled(&data.0)?);
    // The only differences to version 4.
    let db = database(&data.0)?;
    db.execute_batch(
        "DROP TABLE runs; DROP TABLE preferences; ALTER TABLE instances DROP COLUMN place;
            PRAGMA user_version=4;",
    )?;
    let dump = |db: &Connection| -> Result<Vec<String>> {
        let mut rows = vec![];
        for sql in [
            "SELECT id||'|'||name||'|'||ifnull(account,'-')||'|'||config FROM instances ORDER BY id",
            "SELECT slot||'|'||instance FROM selection",
            "SELECT id||'|'||name FROM accounts ORDER BY id",
            "SELECT slot||'|'||account||'|'||overrides FROM settings",
            "SELECT sql FROM sqlite_schema WHERE sql NOT LIKE '%runs%' AND name NOT IN ('instances','preferences') ORDER BY name",
        ] {
            let mut query = db.prepare(sql)?;
            let found = query.query_map([], |row| row.get(0))?;
            rows.extend(found.collect::<rusqlite::Result<Vec<String>>>()?);
        }
        Ok(rows)
    };
    let before = dump(&db)?;

    // A failure in the middle changes nothing.
    db.execute_batch("CREATE TABLE runs(x);")?;
    assert!(Library::open(&data.0).is_err());
    let version = |db: &Connection| db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    assert_eq!(version(&db)?, 4);
    db.execute_batch("DROP TABLE runs;")?;
    let copies = || -> Result<Vec<PathBuf>> {
        let files = fs::read_dir(&data.0)?.flatten().map(|file| file.path());
        let copy = |path: &PathBuf| path.to_string_lossy().contains("library-v4-");
        Ok(files.filter(copy).collect())
    };
    for copy in copies()? {
        fs::remove_file(copy)?;
    }

    for _ in 0..2 {
        let library = Library::open(&data.0)?;
        assert!(library.runs()?.is_empty());
        assert_eq!(library.list()?.len(), 2);
    }
    assert_eq!((dump(&db)?, version(&db)?), (before.clone(), 7));
    let copies = copies()?;
    assert_eq!(copies.len(), 1);
    let copy = Connection::open(&copies[0])?;
    assert_eq!((dump(&copy)?, version(&copy)?), (before, 4));
    Ok(())
}

#[test]
fn deleting_takes_only_its_own_runs() -> Result<()> {
    let data = data("deletion");
    let mut library = filled(&data.0)?;
    for instance in [1, 2, 1] {
        library.save_run(&run(instance, 5, Some(End::Closed)))?;
    }
    let owners = |library: &Library| -> Result<Vec<i64>> {
        Ok(library.runs()?.iter().map(|run| run.instance).collect())
    };
    let a = library.list()?.into_iter().find(|item| item.id == 1);
    // Without a folder, nothing goes to the Recycle Bin.
    let shell = launcher_platform::shell::Explorer;
    library.delete(a.unwrap().target(), &shell).unwrap();
    assert_eq!(owners(&library)?, [2]);

    // Interrupted after the folder was taken.
    let instances = data.0.join("instances");
    fs::create_dir_all(&instances)?;
    fs::write(instances.join("2.deleting"), "B (2)")?;
    drop(library);
    let library = Library::open(&data.0)?;
    assert!(library.list()?.is_empty() && library.runs()?.is_empty());
    assert!(library.save_run(&run(2, 5, None)).is_err());
    Ok(())
}

#[test]
fn a_database_that_refuses_a_run_says_why() -> Result<()> {
    let data = data("refused");
    drop(filled(&data.0)?);
    let store = LibraryStore::new(Ok(data.0.clone()));
    store.load(None).unwrap();
    let db = database(&data.0)?;
    let refuse = |when: &str| {
        db.execute_batch(&format!(
            "CREATE TRIGGER refuse BEFORE {when} ON runs BEGIN SELECT RAISE(ABORT,'disk full'); END;"
        ))
    };
    refuse("INSERT")?;
    let mut open = run(1, 0, None);
    assert!(store.save_run(&open).unwrap_err().contains("disk full"));
    db.execute_batch("DROP TRIGGER refuse;")?;
    open.id = store.save_run(&open).unwrap();
    refuse("UPDATE")?;
    (open.seconds, open.end) = (90, Some(End::Closed));
    assert!(store.save_run(&open).unwrap_err().contains("disk full"));
    let kept = store.runs().unwrap().remove(0);
    assert_eq!((kept.seconds, kept.end), (0, Some(End::Unknown)));
    Ok(())
}

/// Close or end the games from outside, or end this process to lose their end.
#[test]
#[ignore = "Opens Minecraft. Requires a disposable copy of the reference cache in C01_TEST_ROOT and instance numbers in C01_PLAY"]
fn real_games_match_a_clock() -> Result<()> {
    use launcher_core::{
        Progress,
        coordinator::{Coordinator, Grants, ProjectContext, Projects},
        queue::Limits,
    };
    use launcher_platform::{MinecraftGames, catalog::PublicCatalogs, versions::MojangVersions};
    use std::{sync::mpsc::channel, time::Instant};

    struct NoProjects;
    impl Projects for NoProjects {
        fn search_context(&self, _: i64) -> Option<ProjectContext> {
            None
        }
    }
    let root = PathBuf::from(std::env::var("C01_TEST_ROOT")?);
    let coordinator = Coordinator::new(
        PublicCatalogs::default(),
        MojangVersions { root: root.clone() },
        NoProjects,
        LibraryStore::new(Ok(root.clone())),
        MinecraftGames { root },
        Limits {
            running: 4,
            waiting: 16,
            passes: 4,
            play: 3,
        },
        Box::new(|job| drop(std::thread::spawn(job))),
    );
    let window = coordinator.client("window", Grants::owner());
    window.load_library().unwrap().reply.wait().unwrap();
    for id in 1..50 {
        for run in window.runs(id).unwrap_or_default().0 {
            println!("before {run:?}");
        }
    }
    window.accept_memory().unwrap();
    std::thread::scope(|scope| {
        for id in std::env::var("C01_PLAY").unwrap().split(',') {
            let id: i64 = id.parse().unwrap();
            let items = window.library().unwrap();
            let target = items.iter().find(|item| item.id == id).unwrap().target();
            let (tx, rx) = channel();
            window
                .play(target, move |progress| drop(tx.send(progress)))
                .unwrap();
            let window = window.clone();
            scope.spawn(move || {
                let mut clock = None;
                for progress in rx {
                    match progress {
                        Progress::Running => {
                            println!("{id} open");
                            clock = Some(Instant::now());
                        }
                        Progress::Preparing(..) => {}
                        last => println!("{id} {last:?}"),
                    }
                }
                let clock = clock.expect("the game did not open").elapsed();
                let run = window.runs(id).unwrap().0.pop().unwrap();
                println!("{id} clock {clock:?} {run:?}");
                let seconds = clock.as_secs() as i64;
                assert!((run.seconds - seconds).abs() <= 1);
                assert!((run.ended - run.started - seconds).abs() <= 2);
            });
        }
    });
    Ok(())
}
