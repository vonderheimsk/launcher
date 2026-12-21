pub mod catalog;
mod download;
mod endpoints;
mod pack;
mod vanilla;
pub use vanilla::play;

use anyhow::{Context, Result, ensure};
use launcher_core::Instance;
use rusqlite::{Connection, params};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
};

pub struct Library {
    root: PathBuf,
    db: Connection,
    _lock: File,
}

impl Library {
    pub fn open(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;
        let lock = File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(root.join("launcher.lock"))?;
        lock.try_lock()
            .context("The library is in use. Close the other launcher window.")?;
        let db = Connection::open(root.join("library.sqlite3"))?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        ensure!(
            version <= 2,
            "A newer version of the launcher created this library."
        );
        if version == 0 {
            db.execute_batch("BEGIN;
                CREATE TABLE instances(id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE, player TEXT NOT NULL);
                CREATE TABLE selection(slot INTEGER PRIMARY KEY CHECK(slot=1), instance INTEGER NOT NULL REFERENCES instances(id));
                PRAGMA user_version=1;
                COMMIT;")?;
        }
        if version < 2 {
            db.execute_batch("BEGIN;
                ALTER TABLE instances ADD COLUMN waystones INTEGER NOT NULL DEFAULT 0 CHECK(waystones IN (0,1));
                PRAGMA user_version=2;
                COMMIT;")?;
        }
        Ok(Self {
            root: root.into(),
            db,
            _lock: lock,
        })
    }

    pub fn list(&self) -> Result<Vec<Instance>> {
        let mut query=self.db.prepare("SELECT id,name,player,waystones FROM instances ORDER BY id=(SELECT instance FROM selection) DESC,id DESC")?;
        let rows = query.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, bool>(3)?,
            ))
        })?;
        rows.map(|row| {
            let (id, name, player, waystones) = row?;
            let mut item = Instance::validated(id, &name, &player).map_err(anyhow::Error::msg)?;
            item.waystones = waystones;
            Ok(item)
        })
        .collect()
    }

    pub fn save(
        &mut self,
        id: Option<i64>,
        name: &str,
        player: &str,
        waystones: bool,
    ) -> Result<()> {
        let item = Instance::validated(id.unwrap_or_default(), name, player)
            .map_err(anyhow::Error::msg)?;
        let tx = self.db.transaction()?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM instances WHERE name=? AND id<>?)",
            params![item.name, item.id],
            |r| r.get(0),
        )?;
        ensure!(!exists, "An instance with this name already exists.");
        let key = if let Some(key) = id {
            ensure!(
                tx.execute(
                    "UPDATE instances SET name=?,player=? WHERE id=?",
                    params![item.name, item.player, key]
                )? == 1,
                "Instance not found."
            );
            key
        } else {
            tx.execute(
                "INSERT INTO instances(name,player,waystones) VALUES (?,?,?)",
                params![item.name, item.player, waystones],
            )?;
            tx.last_insert_rowid()
        };
        select(&tx, key)?;
        tx.commit()?;
        Ok(())
    }

    pub fn select(&self, id: i64) -> Result<()> {
        select(&self.db, id)
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
}

fn select(db: &Connection, id: i64) -> Result<()> {
    db.execute("INSERT OR REPLACE INTO selection VALUES(1,?)", [id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reopen_and_reject_duplicate() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "launcher-test-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        let mut db = Library::open(&dir)?;
        assert!(Library::open(&dir).is_err());
        db.save(None, "World", "Player", false)?;
        db.save(None, "Sky", "Player", true)?;
        db.save(Some(1), "Forest", "Alex", false)?;
        assert!(db.save(Some(1), "sky", "Steve", false).is_err());
        drop(db);
        let items = Library::open(&dir)?.list()?;
        assert_eq!(items.len(), 2);
        assert!(items[1].waystones);
        assert_eq!(items[0], Instance::validated(1, "Forest", "Alex").unwrap());
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
