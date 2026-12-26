use anyhow::{Context, Error, Result, ensure};
use launcher_core::i18n;
use launcher_core::{
    Instance,
    accounts::Roster,
    config::{Configuration, Overrides},
    jvm::JvmSettings,
    library::{Layout, Lost},
    nickname,
    places::Place,
    runs::{End, Run},
};
use rusqlite::{Connection, OptionalExtension, Row, params};
use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

/// `settings.overrides` has the defaults of every instance, in the same format as theirs.
const ACCOUNTS: &str = "
    CREATE TABLE accounts(id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL UNIQUE);
    CREATE TABLE settings(
        slot INTEGER PRIMARY KEY CHECK(slot=1),
        account INTEGER REFERENCES accounts(id),
        overrides TEXT NOT NULL
    );";

const CREATE: &str = "
    CREATE TABLE instances(
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE COLLATE NOCASE,
        account INTEGER REFERENCES accounts(id),
        config TEXT NOT NULL,
        place TEXT NOT NULL
    );
    CREATE TABLE selection(slot INTEGER PRIMARY KEY CHECK(slot=1), instance INTEGER NOT NULL REFERENCES instances(id));";

/// `ended` is the date of the last save until there is a `code`. Zero is a normal end.
const RUNS: &str = "
    CREATE TABLE runs(
        id INTEGER PRIMARY KEY,
        instance INTEGER NOT NULL REFERENCES instances(id),
        started INTEGER NOT NULL,
        ended INTEGER NOT NULL,
        seconds INTEGER NOT NULL CHECK(seconds>=0),
        code INTEGER
    );";

/// Small choices of the window, by name.
const PREFERENCES: &str = "CREATE TABLE preferences(name TEXT PRIMARY KEY, value TEXT NOT NULL);";
const LAYOUT: &str = "library.layout";

pub(super) fn initialize(db: &mut Connection, root: &Path) -> Result<()> {
    db.execute_batch("PRAGMA foreign_keys=ON;")?;
    let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0))?;
    match version {
        7 => return Ok(()),
        0 => {
            let empty = "SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema)";
            let empty: bool = db.query_row(empty, [], |row| row.get(0))?;
            ensure!(
                empty,
                Error::msg(i18n::UNKNOWN_LIBRARY).context(Lost::Damaged)
            );
        }
        1..=6 => {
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
        8.. => {
            let reason = Error::msg(i18n::unsupported_schema(version));
            return Err(reason.context(Lost::Newer));
        }
        ..0 => {
            let reason = Error::msg(i18n::unsupported_schema(version));
            return Err(reason.context(Lost::Damaged));
        }
    }
    let tx = db.transaction()?;
    if version == 0 {
        tx.execute_batch(ACCOUNTS)?;
        tx.execute_batch(CREATE)?;
    } else if version < 3 {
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
    let overrides = serde_json::to_string(&Overrides::default())?;
    match version {
        0 => drop(tx.execute("INSERT INTO settings VALUES(1,NULL,?1)", [overrides])?),
        1..=3 => convert_players(&tx, &overrides)?,
        _ => {}
    }
    if version < 5 {
        tx.execute_batch(RUNS)?;
    }
    if (1..6).contains(&version) {
        give_places(&tx)?;
    }
    tx.execute_batch(PREFERENCES)?;
    list(&tx).context(i18n::VALIDATION_FAILED)?;
    tx.pragma_update(None, "user_version", 7)?;
    tx.commit()?;
    Ok(())
}

/// From the oldest to the newest, by the rule of a new instance.
fn give_places(db: &Connection) -> Result<()> {
    db.execute_batch("ALTER TABLE instances ADD COLUMN place TEXT NOT NULL DEFAULT '';")?;
    let names = {
        let mut query = db.prepare("SELECT id,name FROM instances ORDER BY id")?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        rows.collect::<Result<Vec<(i64, String)>, _>>()?
    };
    for (id, name) in names {
        let place = Place::pick(&name, places(db)?);
        db.execute(
            "UPDATE instances SET place=? WHERE id=?",
            params![place.id(), id],
        )?;
    }
    Ok(())
}

/// The known places in use, one for each instance.
pub(super) fn places(db: &Connection) -> Result<Vec<Place>> {
    let mut query = db.prepare("SELECT place FROM instances")?;
    let rows = query.query_map([], |row| row.get::<_, String>(0))?;
    let rows: Vec<_> = rows.collect::<Result<_, _>>()?;
    Ok(rows.iter().filter_map(|id| Place::from_id(id)).collect())
}

/// Each nickname becomes an account, and every instance keeps its own.
fn convert_players(db: &Connection, overrides: &str) -> Result<()> {
    let read = |sql: &str| -> Result<Vec<(i64, String)>> {
        let mut query = db.prepare(sql)?;
        let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    };
    let before = read("SELECT id,player FROM instances ORDER BY id")?;
    db.execute_batch(ACCOUNTS)?;
    db.execute_batch(
        "INSERT INTO accounts(name) SELECT player FROM instances GROUP BY player ORDER BY min(id);
        ALTER TABLE instances ADD COLUMN account INTEGER REFERENCES accounts(id);
        UPDATE instances SET account=(SELECT id FROM accounts WHERE name=player);
        ALTER TABLE instances DROP COLUMN player;",
    )?;
    db.execute(
        "INSERT INTO settings SELECT 1,(
            SELECT account FROM instances
            ORDER BY id=(SELECT instance FROM selection) DESC,id DESC LIMIT 1
        ),?1",
        [overrides],
    )?;
    let after = read(
        "SELECT i.id,a.name FROM instances i JOIN accounts a ON a.id=i.account ORDER BY i.id",
    )?;
    ensure!(before == after, i18n::MIGRATION_CHANGED_PLAYER);
    Ok(())
}

pub(super) fn accounts(db: &Connection) -> Result<Roster> {
    let mut query = db.prepare("SELECT id,name FROM accounts ORDER BY id")?;
    let rows = query.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    let accounts: Vec<(i64, String)> = rows.collect::<Result<_, _>>()?;
    for (id, name) in &accounts {
        let valid = nickname(name).is_ok_and(|valid| valid == *name);
        ensure!(valid, i18n::invalid_account(id));
    }
    let default = db.query_row("SELECT account FROM settings", [], |row| row.get(0))?;
    Ok(Roster { accounts, default })
}

fn overrides(db: &Connection) -> Result<Overrides> {
    let text: String = db.query_row("SELECT overrides FROM settings", [], |row| row.get(0))?;
    serde_json::from_str(&text).context(i18n::INVALID_SETTINGS)
}

/// A group that was never set has the values built into the launcher.
pub(super) fn defaults(db: &Connection) -> Result<JvmSettings> {
    let stored = overrides(db)?;
    stored
        .validate()
        .map_err(anyhow::Error::msg)
        .context(i18n::INVALID_SETTINGS)?;
    Ok(JvmSettings::default().with(&stored))
}

pub(super) fn edit_defaults(db: &Connection, values: &JvmSettings) -> Result<()> {
    values.validate().map_err(anyhow::Error::msg)?;
    let mut stored = overrides(db)?;
    stored.set_memory(Some(values.memory));
    stored.jvm_args = Some(values.options.clone());
    let text = serde_json::to_string(&stored)?;
    db.execute("UPDATE settings SET overrides=?", [text])?;
    Ok(())
}

/// The grid for one that this build does not know, which stays stored.
pub(super) fn layout(db: &Connection) -> Result<Layout> {
    let query = "SELECT value FROM preferences WHERE name=?";
    let stored: Option<String> = db.query_row(query, [LAYOUT], |row| row.get(0)).optional()?;
    Ok(stored
        .and_then(|id| Layout::from_id(&id))
        .unwrap_or_default())
}

pub(super) fn keep_layout(db: &Connection, layout: Layout) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO preferences VALUES(?,?)",
        [LAYOUT, layout.id()],
    )?;
    Ok(())
}

/// The nickname behind a choice. `None` follows the default.
pub(super) fn player(db: &Connection, account: Option<i64>) -> Result<String> {
    let mut query = db.prepare(
        "SELECT name FROM accounts WHERE id=COALESCE(?1,(SELECT account FROM settings))",
    )?;
    let name = query.query_map(params![account], |row| row.get(0))?.next();
    let missing = match account {
        Some(_) => i18n::ACCOUNT_MISSING,
        None => i18n::NO_ACCOUNT,
    };
    name.context(missing)?.map_err(Into::into)
}

const INSTANCE: &str = "SELECT i.id,i.name,a.name,i.account,i.config,i.place FROM instances i
    LEFT JOIN accounts a ON a.id=COALESCE(i.account,(SELECT account FROM settings))";

pub(super) fn list(db: &Connection) -> Result<Vec<Instance>> {
    let invalid: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM selection s LEFT JOIN instances i ON s.instance=i.id WHERE i.id IS NULL OR s.slot<>1)",
        [], |r| r.get(0))?;
    ensure!(!invalid, i18n::INVALID_SELECTION);
    let mut query = db.prepare(&format!(
        "{INSTANCE} ORDER BY i.id=(SELECT instance FROM selection) DESC,i.id DESC"
    ))?;
    let mut rows = query.query([])?;
    let mut items = Vec::new();
    while let Some(row) = rows.next()? {
        items.push(instance(row)?);
    }
    Ok(items)
}

pub(super) fn get(db: &Connection, id: i64) -> Result<Option<Instance>> {
    let mut query = db.prepare(&format!("{INSTANCE} WHERE i.id=?"))?;
    let mut rows = query.query([id])?;
    rows.next()?.map(instance).transpose()
}

pub(super) fn runs(db: &Connection) -> Result<Vec<Run>> {
    let mut query =
        db.prepare("SELECT id,instance,started,ended,seconds,code FROM runs ORDER BY id")?;
    let rows = query.query_map([], |row| {
        Ok(Run {
            id: row.get(0)?,
            instance: row.get(1)?,
            started: row.get(2)?,
            ended: row.get(3)?,
            seconds: row.get(4)?,
            end: Some(match row.get(5)? {
                None => End::Unknown,
                Some(0) => End::Closed,
                Some(code) => End::Error(code),
            }),
        })
    })?;
    rows.collect::<Result<_, _>>().context(i18n::INVALID_RUNS)
}

pub(super) fn save_run(db: &Connection, run: &Run) -> Result<i64> {
    let code = match run.end {
        Some(End::Closed) => Some(0),
        Some(End::Error(code)) => Some(code),
        Some(End::Unknown) | None => None,
    };
    if run.id == 0 {
        db.execute(
            "INSERT INTO runs(instance,started,ended,seconds,code) VALUES (?,?,?,?,?)",
            params![run.instance, run.started, run.ended, run.seconds, code],
        )?;
        return Ok(db.last_insert_rowid());
    }
    let changed = db.execute(
        "UPDATE runs SET ended=?,seconds=?,code=? WHERE id=?",
        params![run.ended, run.seconds, code, run.id],
    )?;
    ensure!(changed == 1, i18n::INVALID_RUNS);
    Ok(run.id)
}

fn instance(row: &Row) -> Result<Instance> {
    let id: i64 = row.get(0)?;
    ensure!(id > 0, i18n::INVALID_ID);
    let name: String = row.get(1)?;
    let player: Option<String> = row.get(2)?;
    let player = player.with_context(|| i18n::no_account_for(id))?;
    let mut item = Instance::validated(id, &name, &player).map_err(anyhow::Error::msg)?;
    ensure!(
        item.name == name && item.player == player,
        i18n::invalid_whitespace(id)
    );
    item.account = row.get(3)?;
    item.config = serde_json::from_str(&row.get::<_, String>(4)?)
        .with_context(|| i18n::invalid_config(id))?;
    item.config.validate().map_err(anyhow::Error::msg)?;
    item.place = Place::from_id(&row.get::<_, String>(5)?);
    Ok(item)
}
