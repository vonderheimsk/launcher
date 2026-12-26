pub mod art;
pub mod catalog;
pub mod clock;
mod download;
mod endpoints;
mod folders;
mod java;
pub mod memory;
pub mod motion;
mod pack;
mod schema;
pub mod shell;
pub mod signal;
mod vanilla;
pub mod versions;
pub mod window;
pub use vanilla::MinecraftGames;

use anyhow::{Context, Error, Result, ensure};
use launcher_core::{
    Instance,
    accounts::{AccountChange, Roster},
    i18n,
    jvm::JvmSettings,
    library::{Contents, Draft, Layout, Lost, Store, Target},
    nickname,
    places::Place,
    queue::Stop,
    runs::Run,
};
use rusqlite::{Connection, ErrorCode, params};
use shell::{Explorer, Shell};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant},
};

pub struct Library {
    root: PathBuf,
    db: Connection,
    _lock: File,
}

impl Library {
    pub fn open(root: &Path) -> Result<Self> {
        Self::open_within(root, Duration::ZERO)
    }

    /// Waits for a launcher that is exiting to release the library.
    pub fn open_within(root: &Path, wait: Duration) -> Result<Self> {
        let until = Instant::now() + wait;
        fs::create_dir_all(root)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("launcher.lock"))?;
        while let Err(err) = lock.try_lock() {
            if Instant::now() >= until {
                return Err(err).context(Lost::Busy);
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let file = root.join("library.sqlite3");
        // One cut to nothing would look new, and hide the instances that are still here.
        let cut = fs::metadata(&file).is_ok_and(|file| file.len() == 0);
        if cut && folders::any(root) {
            return Err(Error::msg(i18n::UNKNOWN_LIBRARY).context(Lost::Damaged));
        }
        let mut db = Connection::open(file)?;
        schema::initialize(&mut db, root)?;
        folders::settle_all(root, &mut db);
        Ok(Self {
            root: root.into(),
            db,
            _lock: lock,
        })
    }

    pub fn list(&self) -> Result<Vec<Instance>> {
        schema::list(&self.db)
    }

    pub fn create(&mut self, draft: &Draft, selected: bool) -> Result<Instance> {
        let tx = self.db.transaction()?;
        let player = schema::player(&tx, draft.account)?;
        let mut item = draft.validated(0, &player).map_err(anyhow::Error::msg)?;
        unique(&tx, &item)?;
        item.id = folders::next_id(&tx)?;
        let place = match draft.place {
            Some(place) => place,
            None => Place::pick(&item.name, schema::places(&tx)?),
        };
        item.place = Some(place);
        tx.execute(
            "INSERT INTO instances(id,name,account,config,place) VALUES (?,?,?,?,?)",
            params![
                item.id,
                item.name,
                item.account,
                serde_json::to_string(&item.config)?,
                place.id()
            ],
        )?;
        if selected {
            select(&tx, item.id)?;
        }
        tx.commit()?;
        Ok(item)
    }

    pub fn edit(&mut self, target: Target, draft: &Draft) -> Result<Instance, Stop> {
        let tx = self.db.transaction().map_err(stop)?;
        let old = current(&tx, target)?;
        let player = schema::player(&tx, draft.account).map_err(stop)?;
        let mut item = draft
            .validated(target.instance, &player)
            .map_err(|e| Stop::Failed(e.into()))?;
        item.place = draft.place.or(old.place);
        let write =
            || -> Result<()> {
                unique(&tx, &item)?;
                let config = serde_json::to_string(&item.config)?;
                tx.execute(
                "UPDATE instances SET name=?,account=?,config=?,place=COALESCE(?,place) WHERE id=?",
                params![item.name, item.account, config, draft.place.map(Place::id), item.id],
            )?;
                Ok(())
            };
        write().map_err(stop)?;
        tx.commit().map_err(stop)?;
        Ok(item)
    }

    pub fn resolve(&mut self, target: Target, selected: bool) -> Result<Instance, Stop> {
        self.settle(target.instance)?;
        let tx = self.db.transaction().map_err(stop)?;
        let item = current(&tx, target)?;
        if selected {
            select(&tx, item.id).map_err(stop)?;
        }
        tx.commit().map_err(stop)?;
        Ok(item)
    }

    fn settle(&mut self, id: i64) -> Result<(), Stop> {
        folders::settle(&self.root, &mut self.db, id).map_err(stop)
    }

    /// Sends its folder to the Recycle Bin. The newest instance left takes its selection.
    pub fn delete(&mut self, target: Target, shell: &dyn Shell) -> Result<(), Stop> {
        self.settle(target.instance)?;
        let item = current(&self.db, target)?;
        folders::delete(&self.root, &mut self.db, &item, shell).map_err(stop)
    }

    pub fn contents(&mut self, id: i64) -> Result<Contents, Stop> {
        self.settle(id)?;
        folders::contents(&self.root, id).map_err(stop)
    }

    /// Creates the folder when the instance was never played.
    pub fn open_folder(&mut self, id: i64, shell: &dyn Shell) -> Result<(), Stop> {
        self.settle(id)?;
        let item = schema::get(&self.db, id).map_err(stop)?;
        let item = item.ok_or_else(|| Stop::Failed(i18n::INSTANCE_MISSING.into()))?;
        let dir = folders::of(&self.root, item.id);
        fs::create_dir_all(&dir).map_err(stop)?;
        shell.open(&dir).map_err(stop)
    }

    pub fn select(&self, id: i64) -> Result<()> {
        select(&self.db, id)
    }

    pub fn accounts(&self) -> Result<Roster> {
        schema::accounts(&self.db)
    }

    pub fn defaults(&self) -> Result<JvmSettings> {
        schema::defaults(&self.db)
    }

    pub fn edit_defaults(&self, values: &JvmSettings) -> Result<()> {
        schema::edit_defaults(&self.db, values)
    }

    pub fn layout(&self) -> Result<Layout> {
        schema::layout(&self.db)
    }

    pub fn keep_layout(&self, layout: Layout) -> Result<()> {
        schema::keep_layout(&self.db, layout)
    }

    pub fn runs(&self) -> Result<Vec<Run>> {
        schema::runs(&self.db)
    }

    pub fn save_run(&self, run: &Run) -> Result<i64> {
        schema::save_run(&self.db, run)
    }

    /// Returns everything as it is after the change.
    pub fn change_accounts(&mut self, change: &AccountChange) -> Result<(Vec<Instance>, Roster)> {
        let tx = self.db.transaction()?;
        match change {
            AccountChange::Create(name) => {
                let name = free_nickname(&tx, name, None)?;
                tx.execute("INSERT INTO accounts(name) VALUES (?)", [name])?;
                tx.execute(
                    "UPDATE settings SET account=COALESCE(account,?)",
                    [tx.last_insert_rowid()],
                )?;
            }
            AccountChange::Rename(id, name) => {
                let name = free_nickname(&tx, name, Some(*id))?;
                let changed =
                    tx.execute("UPDATE accounts SET name=? WHERE id=?", params![name, id])?;
                ensure!(changed == 1, i18n::ACCOUNT_MISSING);
            }
            AccountChange::Remove(id) => {
                let accounts = schema::accounts(&tx)?.view(&schema::list(&tx)?);
                let account = accounts.get(*id).context(i18n::ACCOUNT_MISSING)?;
                ensure!(accounts.removable(account), i18n::ACCOUNT_IS_DEFAULT);
                tx.execute("UPDATE instances SET account=NULL WHERE account=?", [id])?;
                tx.execute("UPDATE settings SET account=NULL WHERE account=?", [id])?;
                tx.execute("DELETE FROM accounts WHERE id=?", [id])?;
            }
            AccountChange::SetDefault(id) => {
                let changed = tx.execute(
                    "UPDATE settings SET account=?1 WHERE EXISTS(SELECT 1 FROM accounts WHERE id=?1)",
                    [id],
                )?;
                ensure!(changed == 1, i18n::ACCOUNT_MISSING);
            }
        }
        let after = (schema::list(&tx)?, schema::accounts(&tx)?);
        tx.commit()?;
        Ok(after)
    }
}

fn free_nickname(db: &Connection, name: &str, except: Option<i64>) -> Result<String> {
    let name = nickname(name).map_err(anyhow::Error::msg)?;
    let taken: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM accounts WHERE name=? AND id IS NOT ?)",
        params![name, except],
        |r| r.get(0),
    )?;
    ensure!(!taken, i18n::ACCOUNT_EXISTS);
    Ok(name)
}

fn unique(db: &Connection, item: &Instance) -> Result<()> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM instances WHERE name=? AND id<>?)",
        params![item.name, item.id],
        |r| r.get(0),
    )?;
    ensure!(!exists, i18n::DUPLICATE_NAME);
    Ok(())
}

fn current(db: &Connection, target: Target) -> Result<Instance, Stop> {
    let item = schema::get(db, target.instance)
        .map_err(stop)?
        .ok_or_else(|| Stop::Failed(i18n::INSTANCE_MISSING.into()))?;
    if item.revision() != target.revision {
        return Err(Stop::Stale);
    }
    Ok(item)
}

fn select(db: &Connection, id: i64) -> Result<()> {
    let changed = db.execute(
        "INSERT OR REPLACE INTO selection SELECT 1,id FROM instances WHERE id=?",
        [id],
    )?;
    ensure!(changed == 1, i18n::INSTANCE_MISSING);
    Ok(())
}

fn text(error: anyhow::Error) -> String {
    format!("{error:#}")
}

fn stop(error: impl Into<anyhow::Error>) -> Stop {
    Stop::Failed(text(error.into()))
}

/// Why the library did not open. `unread` is for a file that opened with contents that make no
/// sense.
fn lost(error: Error, unread: bool) -> Stop {
    use ErrorCode::{DatabaseCorrupt, NotADatabase, Unknown};
    let known = error.downcast_ref::<Lost>().copied();
    let cause = |cause: &(dyn std::error::Error + 'static)| {
        if cause.is::<std::io::Error>() {
            return Some(Lost::Other);
        }
        match cause.downcast_ref()? {
            rusqlite::Error::SqliteFailure(error, _) => match error.code {
                DatabaseCorrupt | NotADatabase | Unknown => Some(Lost::Damaged),
                _ => Some(Lost::Other),
            },
            _ => Some(Lost::Damaged),
        }
    };
    let why = match known {
        Some(Lost::Busy | Lost::Newer) => known,
        _ => error.chain().find_map(cause).or(known),
    };
    let other = if unread { Lost::Damaged } else { Lost::Other };
    Stop::Library(why.unwrap_or(other), text(error))
}

/// Opens the library on the first load and keeps it locked.
pub struct LibraryStore {
    root: Result<PathBuf, String>,
    shell: Box<dyn Shell>,
    library: Mutex<Option<Library>>,
}

impl LibraryStore {
    pub fn new(root: Result<PathBuf, String>) -> Self {
        Self::with_shell(root, Explorer)
    }

    pub fn with_shell(root: Result<PathBuf, String>, shell: impl Shell + 'static) -> Self {
        Self {
            root,
            shell: Box::new(shell),
            library: Mutex::default(),
        }
    }

    fn with<T, E: From<String>>(
        &self,
        run: impl FnOnce(&mut Library) -> Result<T, E>,
    ) -> Result<T, E> {
        let mut library = self.library.lock().unwrap();
        let library = library
            .as_mut()
            .ok_or_else(|| i18n::LIBRARY_CLOSED.to_string())?;
        run(library)
    }
}

impl Store for LibraryStore {
    fn load(&self, only: Option<&[i64]>) -> Result<Vec<Instance>, Stop> {
        let mut library = self.library.lock().unwrap();
        if library.is_none() {
            let root = self.root.as_ref();
            let root = root.map_err(|why| Stop::Library(Lost::Other, why.clone()))?;
            *library = Some(
                Library::open_within(root, Duration::from_secs(1))
                    .map_err(|error| lost(error, false))?,
            );
        }
        let library = library.as_ref().unwrap();
        match only {
            None => library.list(),
            Some(ids) => ids
                .iter()
                .filter_map(|&id| schema::get(&library.db, id).transpose())
                .collect(),
        }
        .map_err(|error| lost(error, true))
    }

    fn create(&self, draft: &Draft, select: bool) -> Result<Instance, String> {
        self.with(|library| library.create(draft, select).map_err(text))
    }

    fn edit(&self, target: Target, draft: &Draft) -> Result<Instance, Stop> {
        self.with(|library| library.edit(target, draft))
    }

    fn resolve(&self, target: Target, select: bool) -> Result<Instance, Stop> {
        self.with(|library| library.resolve(target, select))
    }

    fn delete(&self, target: Target) -> Result<(), Stop> {
        self.with(|library| library.delete(target, &*self.shell))
    }

    fn contents(&self, instance: i64) -> Result<Contents, Stop> {
        self.with(|library| library.contents(instance))
    }

    fn open_folder(&self, instance: i64) -> Result<(), Stop> {
        self.with(|library| library.open_folder(instance, &*self.shell))
    }

    fn open_library_folder(&self) -> Result<(), String> {
        let root = self.root.as_ref().map_err(Clone::clone)?;
        if !root.is_dir() {
            return Err(i18n::LIBRARY_FOLDER_MISSING.into());
        }
        self.shell.open(root).map_err(text)
    }

    fn layout(&self) -> Result<Layout, String> {
        self.with(|library| library.layout().map_err(text))
    }

    fn keep_layout(&self, layout: Layout) -> Result<(), String> {
        self.with(|library| library.keep_layout(layout).map_err(text))
    }

    fn select(&self, instance: i64) -> Result<(), String> {
        self.with(|library| library.select(instance).map_err(text))
    }

    fn accounts(&self) -> Result<Roster, String> {
        self.with(|library| library.accounts().map_err(text))
    }

    fn change_accounts(&self, change: &AccountChange) -> Result<(Vec<Instance>, Roster), String> {
        self.with(|library| library.change_accounts(change).map_err(text))
    }

    fn defaults(&self) -> Result<JvmSettings, String> {
        self.with(|library| library.defaults().map_err(text))
    }

    fn edit_defaults(&self, values: &JvmSettings) -> Result<(), String> {
        self.with(|library| library.edit_defaults(values).map_err(text))
    }

    fn runs(&self) -> Result<Vec<Run>, String> {
        self.with(|library| library.runs().map_err(text))
    }

    fn save_run(&self, run: &Run) -> Result<i64, String> {
        self.with(|library| library.save_run(run).map_err(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use launcher_core::config::Configuration;

    #[test]
    fn reopen_and_reject_duplicate() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "launcher-test-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        let draft = |name: &str, account, pack| Draft {
            name: name.into(),
            account,
            place: None,
            config: Configuration::reference(pack),
        };
        let mut db = Library::open(&dir)?;
        assert!(Library::open(&dir).is_err());
        let none = db.create(&draft("World", None, false), true).unwrap_err();
        assert_eq!(none.to_string(), i18n::NO_ACCOUNT);
        for name in ["Player", "Alex"] {
            db.change_accounts(&AccountChange::Create(name.into()))?;
        }
        let world = db.create(&draft("World", None, false), true)?;
        assert_eq!(world.player, "Player");
        db.create(&draft("Sky", None, true), true)?;
        let forest = db.edit(world.target(), &draft(" Forest ", Some(2), false));
        let forest = forest.unwrap();
        let taken = db.edit(forest.target(), &draft("sky", None, false));
        assert_eq!(taken, Err(Stop::Failed(i18n::DUPLICATE_NAME.into())));
        drop(db);
        let items = Library::open(&dir)?.list()?;
        assert_eq!(items.len(), 2);
        assert!(items[0].config.preset.is_some());
        let mut expected = Instance::validated(1, "Forest", "Alex").unwrap();
        expected.account = Some(2);
        expected.place = world.place;
        assert_eq!(items[1], expected);
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
