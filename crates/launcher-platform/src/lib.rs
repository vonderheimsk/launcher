pub mod catalog;
mod download;
mod endpoints;
mod pack;
mod schema;
mod vanilla;
pub mod versions;
pub use vanilla::{check_version, play};

use anyhow::{Context, Result, ensure};
use launcher_core::{Instance, config::Configuration};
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
        let mut db = Connection::open(root.join("library.sqlite3"))?;
        schema::initialize(&mut db, root)?;
        Ok(Self {
            root: root.into(),
            db,
            _lock: lock,
        })
    }

    pub fn list(&self) -> Result<Vec<Instance>> {
        schema::list(&self.db)
    }

    pub fn save(
        &mut self,
        id: Option<i64>,
        name: &str,
        player: &str,
        config: &Configuration,
    ) -> Result<()> {
        let item = Instance::validated(id.unwrap_or_default(), name, player)
            .map_err(anyhow::Error::msg)?;
        config.validate().map_err(anyhow::Error::msg)?;
        let encoded = serde_json::to_string(config)?;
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
                    "UPDATE instances SET name=?,player=?,config=? WHERE id=?",
                    params![item.name, item.player, encoded, key]
                )? == 1,
                "Instance not found."
            );
            key
        } else {
            tx.execute(
                "INSERT INTO instances(name,player,config) VALUES (?,?,?)",
                params![item.name, item.player, encoded],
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
        db.save(None, "World", "Player", &Configuration::reference(false))?;
        db.save(None, "Sky", "Player", &Configuration::reference(true))?;
        db.save(Some(1), "Forest", "Alex", &Configuration::reference(false))?;
        assert!(
            db.save(Some(1), "sky", "Steve", &Configuration::reference(false))
                .is_err()
        );
        drop(db);
        let items = Library::open(&dir)?.list()?;
        assert_eq!(items.len(), 2);
        assert!(items[1].config.preset.is_some());
        assert_eq!(items[0], Instance::validated(1, "Forest", "Alex").unwrap());
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
