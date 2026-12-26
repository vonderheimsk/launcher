use anyhow::Result;
use launcher_core::{
    config::Configuration,
    coordinator::{Client, Coordinator, Grants, ProjectContext, Projects, Providers, SourceResult},
    library::Draft,
    places::Place,
    queue::{Limits, Stop},
};
use launcher_platform::{
    Library, LibraryStore, MinecraftGames, shell::Explorer, versions::MojangVersions,
};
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
    let name = format!("launcher-places-{name}-{}", std::process::id());
    let root = std::env::temp_dir().join(name);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    Data(root)
}

fn draft(name: &str, place: Option<Place>) -> Draft {
    Draft {
        name: name.into(),
        account: None,
        place,
        config: Configuration::reference(false),
    }
}

fn library(root: &Path) -> Result<Library> {
    let mut library = Library::open(root)?;
    if library.accounts()?.accounts.is_empty() {
        let account = launcher_core::accounts::AccountChange::Create("Player".into());
        library.change_accounts(&account)?;
    }
    Ok(library)
}

/// From the oldest to the newest.
fn places(library: &Library) -> Result<Vec<Option<Place>>> {
    let mut items = library.list()?;
    items.sort_by_key(|item| item.id);
    Ok(items.into_iter().map(|item| item.place).collect())
}

fn expected(names: &[String]) -> Vec<Option<Place>> {
    let mut used = vec![];
    for name in names {
        used.push(Place::pick(name, used.iter().copied()));
    }
    used.into_iter().map(Some).collect()
}

#[test]
fn every_older_library_gains_places_and_keeps_a_copy() -> Result<()> {
    for count in [1, 6, 14] {
        for version in [4, 5] {
            let data = data(&format!("migration-{count}-{version}"));
            let names: Vec<_> = (0..count).map(|n| format!("World {n}")).collect();
            let mut library = library(&data.0)?;
            for name in &names {
                library.create(&draft(name, Some(Place::Igloo)), true)?;
            }
            drop(library);
            let db = Connection::open(data.0.join("library.sqlite3"))?;
            db.execute_batch("DROP TABLE preferences; ALTER TABLE instances DROP COLUMN place;")?;
            if version == 4 {
                db.execute_batch("DROP TABLE runs;")?;
            }
            db.pragma_update(None, "user_version", version)?;

            // It stops at the last instance, and nothing changes.
            db.execute_batch(&format!(
                "CREATE TRIGGER stop BEFORE UPDATE ON instances WHEN NEW.id={count}
                    BEGIN SELECT RAISE(ABORT,'stop'); END;"
            ))?;
            assert!(Library::open(&data.0).is_err());
            let read = |db: &Connection| {
                db.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            };
            assert_eq!(read(&db)?, version);
            assert!(db.prepare("SELECT place FROM instances").is_err());
            db.execute_batch("DROP TRIGGER stop;")?;
            let copies = || -> Result<Vec<PathBuf>> {
                let files = fs::read_dir(&data.0)?.flatten().map(|file| file.path());
                let copy = |path: &PathBuf| {
                    let start = format!("library-v{version}-");
                    path.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(&start)
                };
                Ok(files.filter(copy).collect())
            };
            for copy in copies()? {
                fs::remove_file(copy)?;
            }

            for _ in 0..2 {
                assert_eq!(places(&Library::open(&data.0)?)?, expected(&names));
            }
            assert_eq!(read(&db)?, 7);
            let copies = copies()?;
            assert_eq!(copies.len(), 1);
            let copy = Connection::open(&copies[0])?;
            assert_eq!(read(&copy)?, version);
            assert!(copy.prepare("SELECT place FROM instances").is_err());
        }
    }
    Ok(())
}

#[test]
fn a_new_instance_takes_a_place_used_least_and_keeps_it() -> Result<()> {
    let data = data("rule");
    let mut library = library(&data.0)?;
    let first = library.create(&draft("Sky", None), true)?;
    assert_eq!(first.place, Some(Place::pick(" sKY", [])));
    let edited = library.edit(first.target(), &draft("Another name", None));
    assert_eq!(edited.unwrap().place, first.place);
    let names = ["B", "C", "D", "E", "F"];
    for name in names {
        library.create(&draft(name, None), true)?;
    }
    let mut all: Vec<_> = places(&library)?.into_iter().flatten().collect();
    all.sort_by_key(|place| *place as usize);
    assert_eq!(all, Place::ALL);

    // The place of a deleted instance is free again.
    let gone = library.list()?.into_iter().find(|item| item.name == "C");
    let gone = gone.unwrap();
    library.delete(gone.target(), &Explorer).unwrap();
    assert_eq!(library.create(&draft("Any", None), true)?.place, gone.place);
    Ok(())
}

#[test]
fn an_edit_changes_the_place_and_its_revision() -> Result<()> {
    let data = data("edit");
    let mut library = library(&data.0)?;
    let old = library.create(&draft("A", Some(Place::Lake)), true)?;
    assert_eq!(old.place, Some(Place::Lake));
    let new = library.edit(old.target(), &draft("A", Some(Place::Nether)));
    let new = new.unwrap();
    assert_eq!(new.place, Some(Place::Nether));
    let stale = library.edit(old.target(), &draft("A", None));
    assert_eq!(stale, Err(Stop::Stale));
    assert_eq!(library.list()?, [new]);
    Ok(())
}

#[test]
fn a_place_from_a_newer_launcher_is_kept() -> Result<()> {
    let data = data("unknown");
    let mut library = library(&data.0)?;
    library.create(&draft("A", None), true)?;
    let db = Connection::open(data.0.join("library.sqlite3"))?;
    db.execute("UPDATE instances SET place='skyblock'", [])?;
    let item = library.list()?.remove(0);
    assert_eq!(item.place, None);
    let item = library.edit(item.target(), &draft("B", None)).unwrap();
    assert_eq!((item.name.as_str(), item.place), ("B", None));
    let stored = || {
        db.query_row("SELECT place FROM instances", [], |row| {
            row.get::<_, String>(0)
        })
    };
    assert_eq!(stored()?, "skyblock");
    library
        .edit(item.target(), &draft("B", Some(Place::Desert)))
        .unwrap();
    assert_eq!(stored()?, "desert");
    Ok(())
}

struct Nothing;

impl Providers for Nothing {
    fn search(
        &self,
        _: launcher_core::catalog::Source,
        _: &launcher_core::catalog::Query,
    ) -> SourceResult {
        unreachable!()
    }
}

impl Projects for Nothing {
    fn search_context(&self, _: i64) -> Option<ProjectContext> {
        unreachable!()
    }
}

#[test]
fn clients_that_create_at_once_get_different_places() {
    let data = data("clients");
    drop(library(&data.0).unwrap());
    let coordinator = Coordinator::new(
        Nothing,
        MojangVersions {
            root: data.0.clone(),
        },
        Nothing,
        LibraryStore::new(Ok(data.0.clone())),
        MinecraftGames {
            root: data.0.clone(),
        },
        Limits {
            running: 4,
            waiting: 16,
            passes: 4,
            play: 3,
        },
        Box::new(|job| drop(std::thread::spawn(job))),
    );
    let clients: Vec<Client> = (0..6)
        .map(|n| coordinator.client(&format!("client-{n}"), Grants::owner()))
        .collect();
    clients[0].load_library().unwrap().reply.wait().unwrap();
    std::thread::scope(|scope| {
        for (n, client) in clients.iter().enumerate() {
            scope.spawn(move || {
                let made = client.create_instance("a", draft(&format!("W{n}"), None));
                made.unwrap().reply.wait().unwrap();
            });
        }
    });
    let mut used = clients[0].library().unwrap();
    used.sort_by_key(|item| item.place.map(|place| place as usize));
    let used: Vec<_> = used.into_iter().filter_map(|item| item.place).collect();
    assert_eq!(used, Place::ALL);
}
