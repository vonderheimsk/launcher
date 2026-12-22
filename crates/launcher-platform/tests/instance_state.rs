use anyhow::Result;
use launcher_core::{
    Progress,
    config::{Configuration, Java, Loader, Overrides, Preset},
    coordinator::{
        Client, Coordinator, Grants, Instances, ProjectContext, Projects, Providers, Refusal,
        SourceResult,
    },
    library::Draft,
    queue::{Limits, Stop},
};
use launcher_platform::{Library, LibraryStore, MinecraftGames, versions::MojangVersions};
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

fn fixture(root: &Path, version: i64) -> Result<()> {
    let db = Connection::open(root.join("library.sqlite3"))?;
    db.execute_batch("
        CREATE TABLE instances(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, player TEXT NOT NULL);
        CREATE TABLE selection(slot INTEGER PRIMARY KEY CHECK(slot=1), instance INTEGER NOT NULL REFERENCES instances(id));
        INSERT INTO instances VALUES(4,'Forest','Alex'),(17,'Sky','Steve');
        INSERT INTO selection VALUES(1,4);")?;
    if version == 2 {
        db.execute_batch("ALTER TABLE instances ADD COLUMN waystones INTEGER NOT NULL DEFAULT 0 CHECK(waystones IN (0,1));
            UPDATE instances SET waystones=1 WHERE id=17;")?;
    }
    db.pragma_update(None, "user_version", version)?;
    Ok(())
}

/// Written out so a change to the default factory cannot hide a broken migration.
fn historical(pack: bool) -> Configuration {
    let overrides = Overrides {
        java: None,
        min_mib: None,
        max_mib: None,
        jvm_args: None,
    };
    let minecraft = "1.21.1".into();
    if pack {
        Configuration {
            minecraft,
            loader: Some(Loader {
                family: "NeoForge".into(),
                build: "21.1.172".into(),
            }),
            preset: Some(Preset::WaystonesV1),
            overrides,
        }
    } else {
        Configuration {
            minecraft,
            loader: None,
            preset: None,
            overrides,
        }
    }
}

fn draft(name: &str, player: &str, config: &Configuration) -> Draft {
    Draft {
        name: name.into(),
        player: player.into(),
        config: config.clone(),
    }
}

fn temp() -> Result<PathBuf> {
    static NEXT_ID: AtomicUsize = AtomicUsize::new(0);
    loop {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("launcher-state-{}-{id}", std::process::id()));
        match fs::create_dir(&root) {
            Ok(()) => return Ok(root),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
}

#[test]
fn migrate_and_reopen_twice() -> Result<()> {
    for version in [1, 2] {
        let root = temp()?;
        fixture(&root, version)?;
        let files = [
            "instances/4/saves/Test/level.dat",
            "instances/17/options.txt",
            "instances/17/mods/test.jar",
            "store/test.jar",
        ];
        for file in files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(path, file)?;
        }
        for _ in 0..3 {
            let items = Library::open(&root)?.list()?;
            assert_eq!(items.len(), 2);
            for (item, (id, name, player)) in items
                .iter()
                .zip([(4, "Forest", "Alex"), (17, "Sky", "Steve")])
            {
                assert_eq!(
                    (item.id, item.name.as_str(), item.player.as_str()),
                    (id, name, player)
                );
                assert_eq!(item.config, historical(version == 2 && id == 17));
                assert!(item.config.playable());
            }
            for file in files {
                assert_eq!(fs::read_to_string(root.join(file))?, file);
            }
        }
        let backups: Vec<_> = fs::read_dir(&root)?
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().starts_with("library-v"))
            .collect();
        assert_eq!(backups.len(), 1);
        let backup = Connection::open(backups[0].path())?;
        assert_eq!(
            backup.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
            version
        );
        assert_eq!(
            backup.query_row("SELECT count(*) FROM instances", [], |r| r.get::<_, i64>(0))?,
            2
        );
        drop(backup);
        fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[test]
fn failed_conversion_rolls_back_and_can_retry() -> Result<()> {
    let root = temp()?;
    fixture(&root, 2)?;
    let db = Connection::open(root.join("library.sqlite3"))?;
    db.execute_batch("CREATE TRIGGER inject AFTER UPDATE ON instances BEGIN UPDATE instances SET player='!' WHERE id=4; END;")?;
    assert!(Library::open(&root).is_err());
    assert_eq!(
        db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
        2
    );
    assert!(db.prepare("SELECT config FROM instances").is_err());
    assert_eq!(
        db.query_row("SELECT player FROM instances WHERE id=4", [], |r| r
            .get::<_, String>(0))?,
        "Alex"
    );
    db.execute_batch("DROP TRIGGER inject;")?;
    for _ in 0..3 {
        let items = Library::open(&root)?.list()?;
        let stored: Vec<_> = items.iter().map(|i| (i.id, i.config.clone())).collect();
        assert_eq!(stored, [(4, historical(false)), (17, historical(true))]);
    }
    for v in [0, 4, -1] {
        db.pragma_update(None, "user_version", v)?;
        assert!(Library::open(&root).is_err());
    }
    drop(db);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn independent_settings_and_launch_guard() -> Result<()> {
    let root = temp()?;
    fs::create_dir(root.join("store"))?;
    fs::write(root.join("store/test.jar"), b"original")?;
    let mut db = Library::open(&root)?;
    let mut config = Configuration::reference(false);
    let mut a = db.create(&draft("A", "Alex", &config), true)?;
    db.create(&draft("B", "Steve", &config), true)?;
    let other = db.list()?.remove(0);
    assert!(db.select(99).is_err());
    drop(db);
    for game in ["1.20.1", "1.21.1"] {
        config.minecraft = game.into();
        config.overrides.java = Some(Java::Automatic);
        config.overrides.min_mib = Some(512);
        config.overrides.max_mib = Some(4096);
        config.overrides.jvm_args = Some(vec!["-Da=1".into(), "-Db=2".into()]);
        let edit = Library::open(&root)?.edit(a.target(), &draft("A", "Alex", &config));
        a = edit.unwrap();
        let items = Library::open(&root)?.list()?;
        assert_eq!(items, [other.clone(), a.clone()]);
        assert_eq!(items[1].config, config);
        let grants = Grants {
            select: false,
            ..Grants::owner()
        };
        let window = library(&root).client("window", grants);
        load(&window).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let send = move |progress| drop(tx.send(progress));
        window.play(a.target(), send).unwrap();
        drop(window);
        let last = rx.iter().last();
        assert!(matches!(last, Some(Progress::Failed(e)) if e.contains("not supported")));
        assert!(!root.join("instances").exists());
        assert_eq!(fs::read(root.join("store/test.jar"))?, b"original");
    }
    config.overrides.min_mib = Some(5000);
    assert!(
        Library::open(&root)?
            .edit(a.target(), &draft("A", "Alex", &config))
            .is_err()
    );
    let mut invalid = Configuration::reference(true);
    invalid.minecraft = "1.20.1".into();
    assert!(
        Library::open(&root)?
            .edit(a.target(), &draft("A", "Alex", &invalid))
            .is_err()
    );
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn invalid_stored_configuration_does_not_fall_back_to_vanilla() -> Result<()> {
    let root = temp()?;
    fixture(&root, 2)?;
    let library = Library::open(&root)?;
    let db = Connection::open(root.join("library.sqlite3"))?;
    db.execute(
        "UPDATE instances SET config=replace(config, ?1, ?2) WHERE id=17",
        ["21.1.172", "21.1.173"],
    )?;
    assert!(library.list().is_err());
    db.execute("UPDATE instances SET config=?1 WHERE id=17", ["{}"])?;
    assert!(library.list().is_err());
    drop(db);
    drop(library);
    fs::remove_dir_all(root)?;
    Ok(())
}

struct Unused;

impl Providers for Unused {
    fn search(
        &self,
        _: launcher_core::catalog::Source,
        _: &launcher_core::catalog::Query,
    ) -> SourceResult {
        unreachable!()
    }
}

impl Projects for Unused {
    fn search_context(&self, _: i64) -> Option<ProjectContext> {
        unreachable!()
    }
}

fn library(root: &Path) -> Coordinator {
    let limits = Limits {
        running: 4,
        waiting: 16,
        passes: 4,
        play: 3,
    };
    Coordinator::new(
        Unused,
        MojangVersions { root: root.into() },
        Unused,
        LibraryStore::new(Ok(root.into())),
        MinecraftGames { root: root.into() },
        limits,
        Box::new(|job| drop(std::thread::spawn(job))),
    )
}

fn load(client: &Client) -> Result<Vec<launcher_core::Instance>, Stop> {
    client.load_library().unwrap().reply.wait()
}

#[test]
fn a_client_for_b_edits_the_file_without_moving_the_selection() -> Result<()> {
    let root = temp()?;
    fixture(&root, 2)?;
    let coordinator = library(&root);
    let window = coordinator.client("window", Grants::owner());
    let b_only = coordinator.client(
        "test",
        Grants {
            read: true,
            edit: true,
            instances: Instances::Only(vec![17]),
            ..Grants::default()
        },
    );
    let seen = load(&window).unwrap();
    assert_eq!(seen[0].id, 4);

    // Broken contents in A prove that B's client never reads that row.
    let db = Connection::open(root.join("library.sqlite3"))?;
    db.execute("UPDATE instances SET config='{}' WHERE id=4", [])?;
    let b = load(&b_only).unwrap().remove(0);
    let sky = |player| draft("Sky", player, &historical(true));
    let edit = b_only.edit_instance(b.target(), sky("Alex")).unwrap();
    assert_eq!(edit.reply.wait().unwrap().player, "Alex");
    let refused = b_only.edit_instance(seen[0].target(), sky("Alex")).err();
    assert_eq!(refused, Some(Refusal::Denied));
    db.execute(
        "UPDATE instances SET config=?1 WHERE id=4",
        [serde_json::to_string(&historical(false))?],
    )?;

    let old = window.edit_instance(b.target(), sky("Player_1")).unwrap();
    assert_eq!(old.reply.wait(), Err(Stop::Stale));
    let shown = window.library().unwrap();
    assert_eq!((shown[0].id, shown[1].player.as_str()), (4, "Alex"));

    let new = || draft("New", "Alex", &historical(false));
    let first = window.create_instance("form-1", new()).unwrap();
    let second = window.create_instance("form-1", new()).unwrap();
    let id = first.reply.wait().unwrap();
    assert_eq!(second.reply.wait(), Ok(id));
    assert_eq!(window.library().unwrap(), load(&window).unwrap());
    let rows: i64 = db.query_row("SELECT count(*) FROM instances", [], |r| r.get(0))?;
    assert_eq!(rows, 3);
    drop((db, window, b_only, coordinator));
    let items = Library::open(&root)?.list()?;
    assert_eq!((items[0].id, items[1].player.as_str()), (id, "Alex"));
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn a_failed_load_reports_its_reason_and_can_retry() -> Result<()> {
    let root = temp()?;
    fixture(&root, 1)?;
    let coordinator = library(&root);
    let window = coordinator.client("window", Grants::owner());
    let held = Library::open(&root)?;
    let failed = load(&window);
    assert!(matches!(failed, Err(Stop::Failed(reason)) if reason.contains("using the library")));
    assert!(window.library().is_none());
    drop(held);
    assert_eq!(load(&window).unwrap().len(), 2);
    drop((window, coordinator));
    fs::remove_dir_all(root)?;

    let empty = temp()?;
    let coordinator = library(&empty);
    let window = coordinator.client("window", Grants::owner());
    assert_eq!(load(&window), Ok(vec![]));
    assert_eq!(window.library(), Some(vec![]));
    drop((window, coordinator));
    fs::remove_dir_all(empty)?;
    Ok(())
}
