use anyhow::{Context, Result, ensure};
use launcher_core::i18n;
use launcher_core::{Instance, config::Configuration};
use rusqlite::{Connection, Row};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const CREATE: &str = "
    CREATE TABLE instances(
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE COLLATE NOCASE,
        player TEXT NOT NULL,
        config TEXT NOT NULL
    );
    CREATE TABLE selection(slot INTEGER PRIMARY KEY CHECK(slot=1), instance INTEGER NOT NULL REFERENCES instances(id));";

pub(super) fn initialize(db: &mut Connection, root: &Path) -> Result<()> {
    db.execute_batch("PRAGMA foreign_keys=ON;")?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    match version {
        3 => return Ok(()),
        0 => ensure!(
            !db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema)", [], |r| r
                .get::<_, bool>(0))?,
            i18n::UNKNOWN_LIBRARY
        ),
        1 | 2 => {
            let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
            let backup = root.join(format!("library-v{version}-{stamp}.sqlite3"));
            let partial = backup.with_extension("partial");
            db.execute(
                "VACUUM INTO ?1",
                [partial.to_str().context(i18n::INVALID_BACKUP_PATH)?],
            )
            .context(i18n::BACKUP_FAILED)?;
            std::fs::File::options()
                .write(true)
                .open(&partial)?
                .sync_all()?;
            std::fs::rename(&partial, backup).context(i18n::BACKUP_FINALIZE_FAILED)?;
        }
        _ => anyhow::bail!(i18n::unsupported_schema(version)),
    }
    let tx = db.transaction()?;
    if version == 0 {
        tx.execute_batch(CREATE)?;
    } else {
        tx.execute_batch("ALTER TABLE instances ADD COLUMN config TEXT NOT NULL DEFAULT '';")?;
        let vanilla = serde_json::to_string(&Configuration::reference(false))?;
        if version == 1 {
            tx.execute("UPDATE instances SET config=?1", [vanilla])?;
        } else {
            let pack = serde_json::to_string(&Configuration::reference(true))?;
            tx.execute(
                "UPDATE instances SET config=CASE waystones WHEN 0 THEN ?1 WHEN 1 THEN ?2 END",
                [vanilla, pack],
            )?;
            tx.execute_batch("ALTER TABLE instances DROP COLUMN waystones;")?;
        }
    }
    list(&tx).context(i18n::VALIDATION_FAILED)?;
    tx.pragma_update(None, "user_version", 3)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn list(db: &Connection) -> Result<Vec<Instance>> {
    let invalid: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM selection s LEFT JOIN instances i ON s.instance=i.id WHERE i.id IS NULL OR s.slot<>1)",
        [], |r| r.get(0))?;
    ensure!(!invalid, i18n::INVALID_SELECTION);
    let mut query = db.prepare(
        "SELECT id,name,player,config FROM instances ORDER BY id=(SELECT instance FROM selection) DESC,id DESC",
    )?;
    let mut rows = query.query([])?;
    let mut items = Vec::new();
    while let Some(row) = rows.next()? {
        items.push(instance(row)?);
    }
    Ok(items)
}

pub(super) fn get(db: &Connection, id: i64) -> Result<Option<Instance>> {
    let mut query = db.prepare("SELECT id,name,player,config FROM instances WHERE id=?")?;
    let mut rows = query.query([id])?;
    rows.next()?.map(instance).transpose()
}

fn instance(row: &Row) -> Result<Instance> {
    let id: i64 = row.get(0)?;
    ensure!(id > 0, i18n::INVALID_ID);
    let name: String = row.get(1)?;
    let player: String = row.get(2)?;
    let mut item = Instance::validated(id, &name, &player).map_err(anyhow::Error::msg)?;
    ensure!(
        item.name == name && item.player == player,
        i18n::invalid_whitespace(id)
    );
    item.config = serde_json::from_str(&row.get::<_, String>(3)?)
        .with_context(|| i18n::invalid_config(id))?;
    item.config.validate().map_err(anyhow::Error::msg)?;
    Ok(item)
}
