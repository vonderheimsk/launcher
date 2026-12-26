use anyhow::{Result, bail};
use launcher_core::{
    Instance,
    accounts::AccountChange,
    config::Configuration,
    i18n,
    library::{Contents, Draft},
    queue::Stop,
};
use launcher_platform::{
    Library,
    shell::{Explorer, Shell},
};
use std::{
    collections::BTreeMap,
    fs,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::Mutex,
};

/// A Recycle Bin beside the library.
#[derive(Clone, Copy, PartialEq)]
enum Bin {
    Takes,
    Refuses,
    /// The launcher ends before or after the folder is taken.
    DiesBefore,
    DiesAfter,
}

/// Refuses, and keeps a file inside open.
#[derive(Default)]
struct Blocks(Mutex<Vec<fs::File>>);

impl Shell for Blocks {
    fn open(&self, _: &Path) -> Result<()> {
        bail!("unused")
    }
    fn recycle(&self, folder: &Path) -> Result<()> {
        let file = fs::File::open(folder.join("options.txt"))?;
        self.0.lock().unwrap().push(file);
        bail!("refused")
    }
}

fn bin(folder: &Path) -> PathBuf {
    let root = folder.parent().unwrap().parent().unwrap();
    root.join("bin").join(folder.file_name().unwrap())
}

impl Shell for Bin {
    fn open(&self, folder: &Path) -> Result<()> {
        assert!(folder.is_dir());
        Ok(())
    }
    fn recycle(&self, folder: &Path) -> Result<()> {
        match self {
            Bin::Refuses => bail!("refused"),
            Bin::DiesBefore => panic!("before"),
            Bin::Takes | Bin::DiesAfter => {}
        }
        fs::create_dir_all(bin(folder).parent().unwrap())?;
        fs::rename(folder, bin(folder))?;
        assert!(*self != Bin::DiesAfter, "after");
        Ok(())
    }
}

struct Data(PathBuf);

impl Drop for Data {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Data {
    /// A, B and C, each with a world. B is the active one.
    fn new(name: &str) -> Result<(Self, Library)> {
        let root = std::env::temp_dir().join(format!("launcher-del-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut library = Library::open(&root)?;
        library.change_accounts(&AccountChange::Create("Player".into()))?;
        let data = Self(root);
        for name in ["A", "B", "C"] {
            let id = create(&mut library, name)?.id;
            for file in ["options.txt", "saves/World/level.dat", "saves/loose.txt"] {
                let path = data.folder(id).join(file);
                fs::create_dir_all(path.parent().unwrap())?;
                fs::write(path, format!("{name} {file}"))?;
            }
        }
        fs::create_dir_all(data.0.join("store"))?;
        fs::write(data.0.join("store/shared.jar"), "shared")?;
        library.select(2)?;
        Ok((data, library))
    }

    fn folder(&self, id: i64) -> PathBuf {
        self.0.join("instances").join(id.to_string())
    }

    /// Every file outside the database, with its contents.
    fn files(&self) -> Result<BTreeMap<PathBuf, String>> {
        fn walk(dir: &Path, files: &mut BTreeMap<PathBuf, String>) -> Result<()> {
            for entry in fs::read_dir(dir)? {
                let path = entry?.path();
                if path.is_dir() {
                    walk(&path, files)?;
                } else {
                    files.insert(path.clone(), fs::read_to_string(path)?);
                }
            }
            Ok(())
        }
        let mut files = BTreeMap::new();
        for dir in ["instances", "store"] {
            walk(&self.0.join(dir), &mut files)?;
        }
        Ok(files)
    }
}

fn create(library: &mut Library, name: &str) -> Result<Instance> {
    let draft = Draft {
        name: name.into(),
        account: None,
        place: None,
        config: Configuration::reference(false),
    };
    library.create(&draft, false)
}

fn ids(library: &Library) -> Vec<i64> {
    library.list().unwrap().iter().map(|item| item.id).collect()
}

fn delete(library: &mut Library, id: i64, shell: &dyn Shell) -> Result<(), Stop> {
    let items = library.list().unwrap();
    let item = items.iter().find(|item| item.id == id).unwrap();
    library.delete(item.target(), shell)
}

fn reason(stop: Result<(), Stop>) -> String {
    stop.unwrap_err().message()
}

#[test]
fn only_the_chosen_instance_goes() -> Result<()> {
    let (data, mut library) = Data::new("one")?;
    let world = Contents {
        folder: true,
        worlds: 1,
    };
    assert_eq!(library.contents(2), Ok(world));
    let mut before = data.files()?;
    let old = library.list()?[0].target();
    delete(&mut library, 2, &Bin::Takes).unwrap();
    before.retain(|path, _| !path.starts_with(data.folder(2)));
    assert_eq!(data.files()?, before);
    assert!(data.0.join("bin/B (2)/saves/World/level.dat").is_file());
    // The active one went, so the newest takes its place.
    assert_eq!(ids(&library), [3, 1]);
    assert_eq!(
        reason(library.delete(old, &Bin::Takes)),
        i18n::INSTANCE_MISSING
    );

    // Another one goes, and the active one stays.
    library.select(1)?;
    delete(&mut library, 3, &Bin::Takes).unwrap();
    assert_eq!(ids(&library), [1]);
    drop(library);

    // The numbers never return, also after a restart and with an empty library.
    let mut library = Library::open(&data.0)?;
    let fourth = create(&mut library, "B")?;
    assert_eq!(fourth.id, 4);
    let nothing = Contents {
        folder: false,
        worlds: 0,
    };
    assert_eq!(library.contents(4), Ok(nothing));
    delete(&mut library, 4, &Bin::Refuses).unwrap();
    delete(&mut library, 1, &Bin::Takes).unwrap();
    assert!(ids(&library).is_empty());
    assert_eq!(create(&mut library, "B")?.id, 5);
    library.open_folder(5, &Bin::Takes).unwrap();
    assert!(data.folder(5).is_dir());
    assert!(library.open_folder(1, &Bin::Takes).is_err() && !data.folder(1).exists());
    Ok(())
}

#[test]
fn a_refused_deletion_changes_nothing() -> Result<()> {
    let (data, mut library) = Data::new("refused")?;
    let before = data.files()?;
    assert_eq!(reason(delete(&mut library, 2, &Bin::Refuses)), "refused");
    assert_eq!(
        (data.files()?, ids(&library)),
        (before.clone(), vec![2, 3, 1])
    );

    let open = fs::File::open(data.folder(2).join("saves/World/level.dat"))?;
    let used = reason(delete(&mut library, 2, &Bin::Takes));
    assert!(used.starts_with(i18n::FOLDER_IN_USE), "{used}");
    assert_eq!((data.files()?, ids(&library)), (before, vec![2, 3, 1]));
    drop(open);
    delete(&mut library, 2, &Bin::Takes).unwrap();
    assert_eq!(ids(&library), [3, 1]);
    Ok(())
}

#[test]
fn an_interruption_leaves_it_whole_or_deleted() -> Result<()> {
    for (when, whole) in [(Bin::DiesBefore, true), (Bin::DiesAfter, false)] {
        let (data, mut library) = Data::new(if whole { "before" } else { "after" })?;
        let mut before = data.files()?;
        let died = catch_unwind(AssertUnwindSafe(|| delete(&mut library, 2, &when)));
        assert!(died.is_err() && !data.folder(2).exists());
        drop(library);
        let library = Library::open(&data.0)?;
        if !whole {
            before.retain(|path, _| !path.starts_with(data.folder(2)));
        }
        let left = if whole { vec![2, 3, 1] } else { vec![3, 1] };
        assert_eq!((data.files()?, ids(&library)), (before, left));
    }

    // Between the note and the new name, with the note whole or cut short.
    let (data, library) = Data::new("note")?;
    let before = data.files()?;
    let note = data.folder(2).with_extension("deleting");
    drop(library);
    for text in ["B (2)", "B", "", "..\\A (2)"] {
        fs::write(&note, text)?;
        let library = Library::open(&data.0)?;
        assert_eq!(
            (data.files()?, ids(&library)),
            (before.clone(), vec![2, 3, 1])
        );
    }
    // Between the library and the note. The user already restored the folder.
    let mut library = Library::open(&data.0)?;
    delete(&mut library, 2, &Bin::Takes).unwrap();
    drop(library);
    fs::rename(data.0.join("bin/B (2)"), data.0.join("instances/B (2)"))?;
    fs::write(&note, "B (2)")?;
    let library = Library::open(&data.0)?;
    assert!(!note.exists() && data.0.join("instances/B (2)/options.txt").is_file());
    assert_eq!(ids(&library), [3, 1]);
    Ok(())
}

#[test]
fn a_failed_library_finishes_on_the_next_start() -> Result<()> {
    let (data, mut library) = Data::new("failed")?;
    let db = rusqlite::Connection::open(data.0.join("library.sqlite3"))?;
    db.execute_batch(
        "CREATE TRIGGER inject BEFORE DELETE ON instances BEGIN SELECT RAISE(ABORT,'no'); END;",
    )?;
    let failed = reason(delete(&mut library, 2, &Bin::Takes));
    assert!(failed.starts_with(i18n::DELETE_UNFINISHED), "{failed}");
    assert_eq!(ids(&library), [2, 3, 1]);
    drop(library);
    db.execute_batch("DROP TRIGGER inject;")?;
    drop(db);
    let library = Library::open(&data.0)?;
    assert_eq!(ids(&library), [3, 1]);
    assert!(data.0.join("bin/B (2)").is_dir() && !data.folder(2).exists());
    Ok(())
}

/// The name could not be restored at once, so it is before the next use.
#[test]
fn a_folder_that_was_blocked_returns_before_the_next_play() -> Result<()> {
    let (data, mut library) = Data::new("blocked")?;
    let target = library.list()?[0].target();
    let before = data.files()?;
    let blocks = Blocks::default();
    let stuck = reason(delete(&mut library, 2, &blocks));
    assert!(stuck.starts_with(i18n::FOLDER_IN_USE), "{stuck}");
    assert!(library.resolve(target, false).is_err());
    assert_eq!(ids(&library), [2, 3, 1]);
    assert!(data.0.join("instances/B (2)").exists() && !data.folder(2).exists());
    drop(blocks);
    library.resolve(target, false).unwrap();
    assert_eq!(data.files()?, before);
    Ok(())
}

#[test]
fn the_folder_gets_a_name_that_windows_accepts() -> Result<()> {
    let (data, mut library) = Data::new("names")?;
    for (name, folder) in [
        ("a/b\\c:d*e?", "a_b_c_d_e_ (4)"),
        ("Base 1.21.1", "Base 1.21.1 (5)"),
        ("con.x", "_con.x (6)"),
        ("COM1", "_COM1 (7)"),
        ("..", ".. (8)"),
        ("Coração ⛏", "Coração ⛏ (9)"),
    ] {
        let id = create(&mut library, name)?.id;
        fs::create_dir_all(data.folder(id))?;
        delete(&mut library, id, &Bin::Takes).unwrap();
        assert!(data.0.join("bin").join(folder).is_dir(), "{name}");
    }
    Ok(())
}

/// Leaves one folder in the Recycle Bin.
#[test]
#[ignore = "Uses the Recycle Bin of this PC"]
fn the_real_recycle_bin_takes_it_or_nothing_is_deleted() -> Result<()> {
    let (data, mut library) = Data::new("real")?;
    let before = data.files()?;
    let huge = data.folder(2).join("huge.bin");
    fs::write(&huge, "")?;
    for args in [vec!["sparse", "setflag"], vec!["file", "seteof"]] {
        let mut run = std::process::Command::new("fsutil");
        run.args(&args).arg(&huge);
        if args[0] == "file" {
            run.arg("8000000000000");
        }
        assert!(run.status()?.success());
    }
    let large = reason(delete(&mut library, 2, &Explorer));
    assert!(large.starts_with(i18n::NOT_RECYCLED), "{large}");
    assert_eq!(huge.metadata()?.len(), 8_000_000_000_000);
    fs::remove_file(&huge)?;
    assert_eq!((data.files()?, ids(&library)), (before, vec![2, 3, 1]));
    delete(&mut library, 2, &Explorer).unwrap();
    assert!(!data.folder(2).exists() && ids(&library) == [3, 1]);
    assert!(!data.0.join("instances/B (2)").exists());
    Ok(())
}
