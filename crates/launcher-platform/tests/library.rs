use anyhow::Result;
use launcher_core::{
    accounts::AccountChange,
    config::Configuration,
    library::{Draft, Layout, Lost, Store},
    queue::Stop,
};
use launcher_platform::{Library, LibraryStore, shell::Shell};
use rusqlite::Connection;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

struct Data(PathBuf);

impl Drop for Data {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn data(name: &str) -> Data {
    let name = format!("launcher-library-{name}-{}", std::process::id());
    let root = std::env::temp_dir().join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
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
            config: Configuration::reference(false),
        };
        library.create(&draft, true)?;
    }
    Ok(library)
}

fn file(root: &Path) -> PathBuf {
    root.join("library.sqlite3")
}

/// The reason, with the file untouched.
fn lost(root: &Path) -> (Lost, String) {
    let before = fs::read(file(root)).ok();
    let store = LibraryStore::new(Ok(root.into()));
    let Err(Stop::Library(why, text)) = store.load(None) else {
        panic!("{}", root.display());
    };
    assert!(before == fs::read(file(root)).ok(), "{text}");
    (why, text)
}

#[test]
fn a_library_that_does_not_open_says_why_and_stays_as_it_was() -> Result<()> {
    let data = data("lost");
    let root = &data.0;
    let library = filled(root)?;
    assert_eq!(lost(root).0, Lost::Busy);
    drop(library);
    let whole = fs::read(file(root))?;

    let db = Connection::open(file(root))?;
    for (sql, why) in [
        ("PRAGMA user_version=8", Lost::Newer),
        ("PRAGMA user_version=-1", Lost::Damaged),
        ("PRAGMA user_version=0", Lost::Damaged),
        (
            "PRAGMA user_version=7; UPDATE instances SET config='{'",
            Lost::Damaged,
        ),
    ] {
        db.execute_batch(sql)?;
        assert_eq!(lost(root).0, why, "{sql}");
    }
    drop(db);

    fs::write(
        file(root),
        "a text that is not a library, long enough to be read",
    )?;
    assert_eq!(lost(root).0, Lost::Damaged);
    let mut broken = whole.clone();
    broken[100..].fill(0xaa);
    fs::write(file(root), broken)?;
    assert_eq!(lost(root).0, Lost::Damaged);

    // Cut to nothing, with an instance still here.
    fs::create_dir_all(root.join("instances/1"))?;
    fs::write(file(root), "")?;
    assert_eq!(lost(root).0, Lost::Damaged);
    fs::write(file(root), whole)?;
    let store = LibraryStore::new(Ok(root.clone()));
    assert_eq!(store.load(None).unwrap().len(), 2);
    Ok(())
}

#[test]
fn a_folder_that_windows_refuses_is_not_called_damaged() -> Result<()> {
    let data = data("refused");
    let root = data.0.join("file");
    fs::write(&root, "")?;
    let (why, text) = lost(&root);
    assert_eq!(why, Lost::Other);
    assert!(!text.is_empty());
    // A folder in the place of the file.
    let root = data.0.join("folder");
    fs::create_dir_all(file(&root))?;
    assert_eq!(lost(&root).0, Lost::Other);
    let store = LibraryStore::new(Err("no path".into()));
    let stop = Stop::Library(Lost::Other, "no path".into());
    assert_eq!(store.load(None), Err(stop));
    Ok(())
}

#[test]
fn the_view_is_kept_and_a_newer_one_stays_stored() -> Result<()> {
    let data = data("view");
    let library = filled(&data.0)?;
    assert_eq!(library.layout()?, Layout::Grid);
    library.keep_layout(Layout::List)?;
    drop(library);
    let library = Library::open(&data.0)?;
    assert_eq!(library.layout()?, Layout::List);
    let db = Connection::open(file(&data.0))?;
    db.execute("UPDATE preferences SET value='map'", [])?;
    assert_eq!(library.layout()?, Layout::Grid);
    let stored = |db: &Connection| {
        db.query_row("SELECT value FROM preferences", [], |row| {
            row.get::<_, String>(0)
        })
    };
    assert_eq!(stored(&db)?, "map");
    library.keep_layout(Layout::Grid)?;
    assert_eq!(stored(&db)?, "grid");
    Ok(())
}

#[test]
fn libraries_of_version_6_gain_the_preferences_and_keep_a_copy() -> Result<()> {
    let data = data("migration");
    let before = filled(&data.0)?.list()?;
    let db = Connection::open(file(&data.0))?;
    let version = |db: &Connection| db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0));
    // A failure in the middle changes nothing.
    db.execute_batch(
        "DROP TABLE preferences; CREATE TABLE preferences(x); PRAGMA user_version=6;",
    )?;
    assert!(Library::open(&data.0).is_err());
    assert_eq!(version(&db)?, 6);
    db.execute_batch("DROP TABLE preferences;")?;
    let copies = || -> Result<Vec<PathBuf>> {
        let files = fs::read_dir(&data.0)?.flatten().map(|file| file.path());
        let copy = |path: &PathBuf| path.to_string_lossy().contains("library-v6-");
        Ok(files.filter(copy).collect())
    };
    for copy in copies()? {
        fs::remove_file(copy)?;
    }
    for _ in 0..2 {
        let library = Library::open(&data.0)?;
        assert_eq!(
            (library.list()?, library.layout()?),
            (before.clone(), Layout::Grid)
        );
    }
    assert_eq!(version(&db)?, 7);
    let copies = copies()?;
    assert_eq!(copies.len(), 1);
    let copy = Connection::open(&copies[0])?;
    assert_eq!(version(&copy)?, 6);
    assert!(copy.prepare("SELECT 1 FROM preferences").is_err());
    Ok(())
}

#[derive(Clone, Default)]
struct Watched(Arc<Mutex<Vec<PathBuf>>>);

impl Shell for Watched {
    fn open(&self, folder: &Path) -> Result<()> {
        self.0.lock().unwrap().push(folder.into());
        Ok(())
    }
    fn recycle(&self, _: &Path) -> Result<()> {
        unreachable!()
    }
}

#[test]
fn the_folder_opens_without_the_library() -> Result<()> {
    let data = data("folder");
    let shell = Watched::default();
    fs::write(
        file(&data.0),
        "not a library, but a file that has to stay here",
    )?;
    let store = LibraryStore::with_shell(Ok(data.0.clone()), shell.clone());
    assert!(store.load(None).is_err());
    assert_eq!(store.open_library_folder(), Ok(()));
    assert_eq!(*shell.0.lock().unwrap(), std::slice::from_ref(&data.0));
    let gone = LibraryStore::with_shell(Ok(data.0.join("gone")), shell.clone());
    assert!(gone.open_library_folder().is_err());
    assert!(!data.0.join("gone").exists());
    Ok(())
}
