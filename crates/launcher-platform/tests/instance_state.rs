use anyhow::Result;
use launcher_core::config::{Configuration, Java};
use launcher_platform::{Library, play};
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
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
                assert_eq!(
                    item.config,
                    Configuration::reference(version == 2 && id == 17)
                );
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
    assert!(Library::open(&root)?.list()?[1].config.preset.is_some());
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
    db.save(None, "A", "Alex", &config)?;
    db.save(None, "B", "Steve", &config)?;
    let other = db.list()?.remove(0);
    assert!(db.select(99).is_err());
    drop(db);
    for game in ["1.20.1", "1.21.1"] {
        config.minecraft = game.into();
        config.overrides.java = Some(Java::Automatic);
        config.overrides.min_mib = Some(512);
        config.overrides.max_mib = Some(4096);
        config.overrides.jvm_args = Some(vec!["-Da=1".into(), "-Db=2".into()]);
        Library::open(&root)?.save(Some(1), "A", "Alex", &config)?;
        let items = Library::open(&root)?.list()?;
        assert_eq!(items[0].config, config);
        assert_eq!(items[1], other);
        assert!(
            play(&root, &items[0], &AtomicBool::new(false), |_| {})
                .unwrap_err()
                .to_string()
                .contains("not supported")
        );
        assert!(!root.join("instances").exists());
        assert_eq!(fs::read(root.join("store/test.jar"))?, b"original");
    }
    config.overrides.min_mib = Some(5000);
    assert!(
        Library::open(&root)?
            .save(Some(1), "A", "Alex", &config)
            .is_err()
    );
    let mut invalid = Configuration::reference(true);
    invalid.minecraft = "1.20.1".into();
    assert!(
        Library::open(&root)?
            .save(Some(1), "A", "Alex", &invalid)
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
