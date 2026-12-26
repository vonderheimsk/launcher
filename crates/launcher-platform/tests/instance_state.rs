use anyhow::Result;
use launcher_core::{
    Progress,
    accounts::{AccountChange, Roster},
    config::{Configuration, Loader, Overrides, Preset},
    coordinator::{
        Client, Coordinator, Grants, Instances, ProjectContext, Projects, Providers, Refusal,
        SourceResult,
    },
    i18n,
    jvm::{JvmSettings, Memory},
    library::{Draft, Lost},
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
        java_accepted: None,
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

fn draft(name: &str, account: Option<i64>, config: &Configuration) -> Draft {
    Draft {
        name: name.into(),
        account,
        place: None,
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
    assert!(db.prepare("SELECT 1 FROM accounts").is_err());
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
    for v in [0, 8, -1] {
        db.pragma_update(None, "user_version", v)?;
        assert!(Library::open(&root).is_err());
    }
    drop(db);
    fs::remove_dir_all(root)?;
    Ok(())
}

/// The schema of dev.11, with equal nicknames and ones that differ only in capitals.
fn third(root: &Path, selected: Option<i64>) -> Result<Connection> {
    let db = Connection::open(root.join("library.sqlite3"))?;
    db.execute_batch("
        CREATE TABLE instances(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, player TEXT NOT NULL, config TEXT NOT NULL);
        CREATE TABLE selection(slot INTEGER PRIMARY KEY CHECK(slot=1), instance INTEGER NOT NULL REFERENCES instances(id));
        PRAGMA user_version=3;")?;
    let config = serde_json::to_string(&historical(false))?;
    for (id, player) in PLAYERS {
        let name = format!("World {id}");
        db.execute(
            "INSERT INTO instances VALUES(?1,?2,?3,?4)",
            rusqlite::params![id, name, player, config],
        )?;
    }
    if let Some(id) = selected {
        db.execute("INSERT INTO selection VALUES(1,?1)", [id])?;
    }
    Ok(db)
}

const PLAYERS: [(i64, &str); 5] = [
    (2, "Steve"),
    (3, "Alex"),
    (5, "alex"),
    (8, "Alex"),
    (9, "Max_1"),
];

fn players(library: &Library) -> Result<Vec<(i64, String)>> {
    let items = library.list()?.into_iter();
    let mut players: Vec<_> = items.map(|i| (i.id, i.player)).collect();
    players.sort_unstable();
    Ok(players)
}

#[test]
fn nicknames_become_accounts() -> Result<()> {
    let expected = PLAYERS.map(|(id, player)| (id, player.to_string()));
    for (selected, default) in [(Some(5), 3), (None, 4)] {
        let root = temp()?;
        drop(third(&root, selected)?);
        for _ in 0..2 {
            let library = Library::open(&root)?;
            assert_eq!(players(&library)?, expected);
            assert!(library.list()?.iter().all(|item| item.account.is_some()));
            let accounts = ["Steve", "Alex", "alex", "Max_1"];
            let roster = Roster {
                accounts: (1..).zip(accounts.map(String::from)).collect(),
                default: Some(default),
            };
            assert_eq!(library.accounts()?, roster);
        }
        let files = fs::read_dir(&root)?.filter_map(Result::ok);
        let mut copies =
            files.filter(|f| f.file_name().to_string_lossy().starts_with("library-v3"));
        let copy = Connection::open(copies.next().unwrap().path())?;
        assert!(copies.next().is_none());
        let old = {
            let mut rows = copy.prepare("SELECT id,player FROM instances ORDER BY id")?;
            let rows = rows.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
            rows.collect::<rusqlite::Result<Vec<(i64, String)>>>()?
        };
        assert_eq!(old, expected);
        drop(copy);
        fs::remove_dir_all(root)?;
    }
    Ok(())
}

#[test]
fn an_interrupted_account_migration_changes_nothing() -> Result<()> {
    let root = temp()?;
    let db = third(&root, Some(2))?;
    // Fails after the accounts exist.
    db.execute_batch("CREATE TRIGGER stop BEFORE UPDATE ON instances WHEN NEW.id=8 BEGIN SELECT RAISE(ABORT,'stop'); END;")?;
    assert!(Library::open(&root).is_err());
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    assert_eq!(version, 3);
    assert!(db.prepare("SELECT 1 FROM accounts").is_err());
    let count = "SELECT count(player) FROM instances";
    let rows: i64 = db.query_row(count, [], |r| r.get(0))?;
    assert_eq!(rows, 5);
    db.execute_batch("DROP TRIGGER stop;")?;
    drop(db);
    assert_eq!(players(&Library::open(&root)?)?.len(), 5);
    fs::remove_dir_all(root)?;
    Ok(())
}

#[test]
fn an_account_change_reaches_only_its_instances() -> Result<()> {
    use AccountChange::*;
    use launcher_core::i18n;
    let root = temp()?;
    drop(third(&root, Some(2))?);
    let mut db = Library::open(&root)?;
    let refused = |db: &mut Library, change, reason: &str| {
        let before = (db.list().unwrap(), db.accounts().unwrap());
        let error = db.change_accounts(&change).unwrap_err();
        assert_eq!(error.to_string(), reason, "{change:?}");
        assert_eq!((db.list().unwrap(), db.accounts().unwrap()), before);
    };
    let follower = db.create(&draft("New", None, &historical(false)), false)?;
    assert_eq!((follower.id, follower.player.as_str()), (10, "Steve"));

    let changed = |db: &mut Library, change: AccountChange| -> Result<Vec<(i64, String)>> {
        let before = players(db)?;
        let view = db.accounts()?.view(&db.list()?);
        let mut expected = view.affected(&change);
        expected.sort_unstable();
        let (items, roster) = db.change_accounts(&change)?;
        assert_eq!((items, roster), (db.list()?, db.accounts()?));
        let after: Vec<_> = players(db)?;
        let moved = after.into_iter().filter(|player| !before.contains(player));
        let moved: Vec<_> = moved.collect();
        assert_eq!(moved.iter().map(|m| m.0).collect::<Vec<_>>(), expected);
        Ok(moved)
    };
    let player = |id, name: &str| (id, name.to_string());
    // The instance that keeps the old default does not move.
    assert_eq!(changed(&mut db, SetDefault(4))?, [player(10, "Max_1")]);
    let renamed = [player(3, "Bob"), player(8, "Bob")];
    assert_eq!(changed(&mut db, Rename(2, " Bob ".into()))?, renamed);
    refused(&mut db, Remove(4), i18n::ACCOUNT_IS_DEFAULT);
    let moved = [player(3, "Max_1"), player(8, "Max_1")];
    assert_eq!(changed(&mut db, Remove(2))?, moved);
    refused(&mut db, Create("Steve".into()), i18n::ACCOUNT_EXISTS);
    refused(&mut db, Rename(1, "alex".into()), i18n::ACCOUNT_EXISTS);
    refused(&mut db, Create("a b".into()), i18n::INVALID_NICKNAME);
    for missing in [Remove(2), Rename(2, "Zed".into()), SetDefault(2)] {
        refused(&mut db, missing, i18n::ACCOUNT_MISSING);
    }
    // Names differ by capitals, and IDs are not used again.
    changed(&mut db, Create("STEVE".into()))?;
    changed(&mut db, Remove(5))?;
    changed(&mut db, Create("Zed".into()))?;
    assert_eq!(db.accounts()?.accounts.last(), Some(&(6, "Zed".into())));
    drop(db);
    fs::remove_dir_all(root)?;

    let root = temp()?;
    let mut db = Library::open(&root)?;
    db.change_accounts(&Create("Only".into()))?;
    let (items, roster) = db.change_accounts(&Remove(1))?;
    assert!(items.is_empty() && roster == Roster::default());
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
    db.change_accounts(&AccountChange::Create("Alex".into()))?;
    let mut a = db.create(&draft("A", Some(1), &config), true)?;
    db.create(&draft("B", None, &config), true)?;
    let other = db.list()?.remove(0);
    assert!(db.select(99).is_err());
    drop(db);
    for game in ["1.20.1", "1.21.1"] {
        config.minecraft = game.into();
        // Nothing installs this loader yet.
        config.loader = Some(Loader {
            family: "Fabric".into(),
            build: "0.16.10".into(),
        });
        config.overrides.min_mib = Some(512);
        config.overrides.max_mib = Some(4096);
        config.overrides.jvm_args = Some(vec!["-Da=1".into(), "-Db=2".into()]);
        let edit = Library::open(&root)?.edit(a.target(), &draft("A", Some(1), &config));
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
            .edit(a.target(), &draft("A", Some(1), &config))
            .is_err()
    );
    let mut invalid = Configuration::reference(true);
    invalid.minecraft = "1.20.1".into();
    assert!(
        Library::open(&root)?
            .edit(a.target(), &draft("A", Some(1), &invalid))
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

#[test]
fn defaults_are_kept_without_a_migration() -> Result<()> {
    let root = temp()?;
    let mut library = Library::open(&root)?;
    assert_eq!(library.defaults()?, JvmSettings::default());
    library.change_accounts(&AccountChange::Create("Alex".into()))?;
    let mut own = Configuration::reference(true);
    own.overrides.max_mib = Some(4096);
    own.overrides.jvm_args = Some(vec![]);
    let a = library.create(&draft("A", None, &own), true)?;
    let values = JvmSettings {
        memory: Memory {
            min_mib: Some(1024),
            max_mib: 8192,
        },
        options: vec!["-XX:+UseZGC".into(), r"-Da=C:\my files".into()],
    };
    library.edit_defaults(&values)?;
    let mut wrong = values.clone();
    wrong.memory.min_mib = Some(9000);
    assert!(library.edit_defaults(&wrong).is_err());
    let mut half = own.clone();
    half.overrides.max_mib = None;
    half.overrides.min_mib = Some(512);
    let refused = library.edit(a.target(), &draft("A", None, &half));
    let reason = i18n::MEMORY_NEEDS_MAXIMUM.to_string();
    assert_eq!(refused, Err(Stop::Failed(reason)));
    drop(library);

    let library = Library::open(&root)?;
    assert_eq!(library.defaults()?, values);
    let a = library.list()?.remove(0);
    assert!(a.config == own && a.config.playable());
    let resolved = values.with(&a.config.overrides);
    assert_eq!(
        (resolved.memory.min_mib, resolved.memory.max_mib),
        (None, 4096)
    );
    assert!(resolved.options.is_empty());
    let db = Connection::open(root.join("library.sqlite3"))?;
    let read = |sql: &str| db.query_row(sql, [], |row| row.get::<_, i64>(0));
    assert_eq!(read("PRAGMA user_version")?, 7);
    assert_eq!(fs::read_dir(&root)?.count(), 2);

    // What this version does not know about is kept, and a broken value is not replaced.
    let stored = r#"{"java":"Automatic","min_mib":null,"max_mib":null,"jvm_args":null}"#;
    db.execute("UPDATE settings SET overrides=?1", [stored])?;
    assert_eq!(library.defaults()?, JvmSettings::default());
    library.edit_defaults(&values)?;
    let java = "SELECT overrides LIKE '%Automatic%' FROM settings";
    assert_eq!(read(java)?, 1);
    db.execute(
        "UPDATE settings SET overrides=replace(overrides,'8192','5')",
        [],
    )?;
    drop(library);
    let window = self::library(&root).client("window", Grants::owner());
    let Err(Stop::Failed(reason)) = load(&window) else {
        panic!("broken defaults were accepted");
    };
    assert!(reason.contains(i18n::INVALID_SETTINGS), "{reason}");
    drop((window, db));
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
    let sky = |name, account| draft(name, Some(account), &historical(true));
    let edit = b_only.edit_instance(b.target(), sky("Cloud", 2)).unwrap();
    let b = edit.reply.wait().unwrap();
    assert_eq!((b.name.as_str(), b.player.as_str()), ("Cloud", "Steve"));
    let refused = b_only.edit_instance(seen[0].target(), sky("X", 2)).err();
    assert_eq!(refused, Some(Refusal::Denied));
    db.execute(
        "UPDATE instances SET config=?1 WHERE id=4",
        [serde_json::to_string(&historical(false))?],
    )?;

    let old = window
        .edit_instance(seen[1].target(), sky("Old", 1))
        .unwrap();
    assert_eq!(old.reply.wait(), Err(Stop::Stale));
    let shown = window.library().unwrap();
    assert_eq!((shown[0].id, shown[1].name.as_str()), (4, "Cloud"));

    // The account of A looks the same as one that does not exist, also through the default.
    let theirs = b_only.accounts().unwrap();
    let names: Vec<_> = theirs.list.iter().map(|a| a.name.as_str()).collect();
    assert_eq!((names, &theirs.list[0].own), (vec!["Steve"], &vec![17]));
    for account in [Some(1), Some(9), None] {
        let hidden = draft("Sky", account, &historical(true));
        let hidden = b_only.edit_instance(b.target(), hidden).unwrap();
        let missing = Stop::Failed(launcher_core::i18n::ACCOUNT_MISSING.into());
        assert_eq!(hidden.reply.wait(), Err(missing));
    }

    let new = || draft("New", Some(1), &historical(false));
    let first = window.create_instance("form-1", new()).unwrap();
    let second = window.create_instance("form-1", new()).unwrap();
    let id = first.reply.wait().unwrap();
    assert_eq!(second.reply.wait(), Ok(id));
    assert_eq!(window.library().unwrap(), load(&window).unwrap());
    let rows: i64 = db.query_row("SELECT count(*) FROM instances", [], |r| r.get(0))?;
    assert_eq!(rows, 3);
    drop((db, window, b_only, coordinator));
    let items = Library::open(&root)?.list()?;
    assert_eq!((items[0].id, items[1].name.as_str()), (id, "Cloud"));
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
    assert!(
        matches!(failed, Err(Stop::Library(Lost::Busy, reason)) if reason.contains("using the library"))
    );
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
